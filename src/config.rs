//! Interpretation of INI values. The values themselves are read by the C shim
//! (`INI_STR`) and passed down as C strings, which sidesteps the per-version
//! signature differences of `zend_ini_string`.

use crate::profiler::Settings;
use std::ffi::{c_char, CStr};

/// # Safety
/// `p` must be null or a valid NUL-terminated string.
pub unsafe fn cstr(p: *const c_char) -> Option<String> {
    if p.is_null() {
        None
    } else {
        Some(CStr::from_ptr(p).to_string_lossy().into_owned())
    }
}

pub fn parse_bool(v: Option<&str>) -> bool {
    matches!(
        v.map(|s| s.trim().to_ascii_lowercase()).as_deref(),
        Some("1" | "on" | "true" | "yes")
    )
}

/// Name of the cookie and of the query parameter that carry the secret.
pub const TRIGGER_KEY: &str = "PHP_PROFILER";

/// Which request signals may start profiling. All of them except `always`
/// need a non-empty secret (`php_profiler.trigger_value`).
#[derive(Debug, PartialEq, Eq, Default)]
pub struct Trigger {
    /// Profile every request.
    pub always: bool,
    /// Env var `PHP_PROFILER_TRIGGER` equals the secret (CLI, workers).
    pub env: bool,
    /// Cookie `PHP_PROFILER` equals the secret.
    pub cookie: bool,
    /// Query parameter `PHP_PROFILER` equals the secret.
    pub query: bool,
    pub secret: String,
}

/// `mode` is a comma-separated list of `always`, `env`, `cookie` and `query`.
/// Unknown or missing modes fall back to `always` (the historic default).
pub fn parse_trigger(mode: Option<&str>, value: Option<&str>) -> Trigger {
    let mut t = Trigger {
        secret: value.unwrap_or("").to_owned(),
        ..Trigger::default()
    };
    let mut any = false;
    for m in mode.unwrap_or("").split(',') {
        match m.trim().to_ascii_lowercase().as_str() {
            "env" => t.env = true,
            "cookie" => t.cookie = true,
            "query" => t.query = true,
            "always" => t.always = true,
            _ => continue,
        }
        any = true;
    }
    if !any {
        t.always = true;
    }
    t
}

/// Raw request data available at RINIT. All fields are optional.
#[derive(Default, Clone, Copy)]
pub struct RequestInput<'a> {
    pub env: Option<&'a str>,
    /// Raw `Cookie:` header value.
    pub cookie: Option<&'a str>,
    /// Raw query string, without the leading `?`.
    pub query: Option<&'a str>,
}

impl Trigger {
    pub fn fires(&self, input: &RequestInput) -> bool {
        self.always || self.fires_explicit(input)
    }

    /// True when the request carries the secret (env, cookie or query). Such
    /// requests are never sampled out.
    pub fn fires_explicit(&self, input: &RequestInput) -> bool {
        // An empty secret must never match: it would profile everything.
        if self.secret.is_empty() {
            return false;
        }
        let s = self.secret.as_bytes();
        (self.env && input.env.is_some_and(|v| ct_eq(v.as_bytes(), s)))
            || (self.cookie && input.cookie.is_some_and(|c| pair_matches(c, ';', s)))
            || (self.query && input.query.is_some_and(|q| pair_matches(q, '&', s)))
    }
}

/// Constant-time comparison, so a remote caller cannot learn the secret
/// byte by byte from response timing.
fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

fn percent_decode(s: &str) -> Vec<u8> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = |c: u8| (c as char).to_digit(16).map(|d| d as u8);
        if b[i] == b'%' && i + 2 < b.len() {
            if let (Some(h), Some(l)) = (hex(b[i + 1]), hex(b[i + 2])) {
                out.push(h * 16 + l);
                i += 3;
                continue;
            }
        }
        out.push(if b[i] == b'+' { b' ' } else { b[i] });
        i += 1;
    }
    out
}

/// Looks for `PHP_PROFILER=<secret>` among `sep`-separated `k=v` pairs.
fn pair_matches(raw: &str, sep: char, secret: &[u8]) -> bool {
    raw.split(sep).any(|pair| {
        let pair = pair.trim();
        match pair.split_once('=') {
            Some((k, v)) => k == TRIGGER_KEY && ct_eq(&percent_decode(v), secret),
            None => false,
        }
    })
}

pub fn with_limits(
    mut base: Settings,
    sample_rate: Option<&str>,
    min_wall_ms: Option<&str>,
    max_paths: Option<&str>,
    max_files: Option<&str>,
) -> Settings {
    if let Some(r) = sample_rate.and_then(|v| v.trim().parse::<f64>().ok()) {
        // Out-of-range or NaN values mean "profile everything": never silently drop data.
        base.sample_permille = if (0.0..=1.0).contains(&r) {
            (r * 1000.0).round() as u32
        } else {
            1000
        };
    }
    if let Some(ms) = min_wall_ms.and_then(|v| v.trim().parse::<f64>().ok()) {
        if ms > 0.0 {
            base.min_wall_ns = (ms * 1_000_000.0) as u64;
        }
    }
    if let Some(n) = max_paths.and_then(|v| v.trim().parse::<usize>().ok()) {
        if n > 0 {
            base.max_paths = n;
        }
    }
    base.max_files = max_files
        .and_then(|v| v.trim().parse::<usize>().ok())
        .unwrap_or(0);
    base
}

/// Applies `php_profiler.timeline` (`on`/`1`), `timeline_min_us` and `timeline_max_calls`.
pub fn with_timeline(
    mut base: Settings,
    on: Option<&str>,
    min_us: Option<&str>,
    max_calls: Option<&str>,
) -> Settings {
    base.timeline = matches!(
        on.map(|v| v.trim().to_ascii_lowercase()).as_deref(),
        Some("1" | "on" | "true" | "yes")
    );
    if let Some(n) = min_us.and_then(|v| v.trim().parse::<u64>().ok()) {
        base.timeline_min_ns = n.saturating_mul(1_000);
    }
    if let Some(n) = max_calls.and_then(|v| v.trim().parse::<usize>().ok()) {
        if n > 0 {
            base.timeline_max_calls = n.min(100_000);
        }
    }
    base
}

/// Whether a request is kept at `permille` thousandths, given a random number.
pub fn sampled(permille: u32, random: u64) -> bool {
    permille >= 1000 || (random % 1000) < u64::from(permille)
}

/// Applies the streaming and HTTP-context INI values on top of `base`.
/// `env_udp` is the `PHP_PROFILER_UDP=host:port` alias, used when the INI is empty.
pub fn with_stream(
    mut base: Settings,
    stream: Option<&str>,
    stream_max: Option<&str>,
    http_headers: Option<&str>,
    http_query: Option<&str>,
    env_udp: Option<&str>,
) -> Settings {
    base.stream = stream
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or(env_udp.map(str::trim).filter(|s| !s.is_empty()))
        .and_then(crate::stream::Target::parse);
    base.stream_max = stream_max
        .and_then(|v| v.trim().parse::<usize>().ok())
        .unwrap_or(0);
    base.http_headers = crate::http::parse_header_allowlist(http_headers);
    base.http_query = crate::http::QueryMode::parse(http_query);
    base
}

/// Builds the per-request settings from raw INI strings. Invalid values fall
/// back to safe defaults (literals redacted, threshold 5).
pub fn parse_settings(
    output_dir: Option<&str>,
    sql: Option<&str>,
    sql_literals: Option<&str>,
    repeat_threshold: Option<&str>,
    io: Option<&str>,
) -> Settings {
    let d = Settings::default();
    Settings {
        output_dir: match output_dir.map(str::trim) {
            Some(p) if !p.is_empty() => p.to_owned(),
            _ => d.output_dir,
        },
        sql_enabled: sql.map_or(d.sql_enabled, |v| parse_bool(Some(v))),
        keep_literals: matches!(
            sql_literals
                .map(|s| s.trim().to_ascii_lowercase())
                .as_deref(),
            Some("keep")
        ),
        repeat_threshold: repeat_threshold
            .and_then(|v| v.trim().parse::<u32>().ok())
            .unwrap_or(d.repeat_threshold),
        io_enabled: io.map_or(d.io_enabled, |v| parse_bool(Some(v))),
        ..Settings::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timeline_is_off_unless_asked_and_values_are_bounded() {
        let d = Settings::default();
        assert!(!with_timeline(d.clone(), None, None, None).timeline);
        assert!(!with_timeline(d.clone(), Some("off"), None, None).timeline);
        let t = with_timeline(d.clone(), Some(" ON "), Some("50"), Some("999999"));
        assert!(t.timeline);
        assert_eq!((t.timeline_min_ns, t.timeline_max_calls), (50_000, 100_000));
        let bad = with_timeline(d, Some("1"), Some("x"), Some("0"));
        assert_eq!(
            (bad.timeline_min_ns, bad.timeline_max_calls),
            (200_000, 2_000)
        );
    }

    #[test]
    fn bool_parsing() {
        for t in ["1", "On", "TRUE", " yes "] {
            assert!(parse_bool(Some(t)), "{t}");
        }
        for f in ["0", "off", "", "no", "2"] {
            assert!(!parse_bool(Some(f)), "{f}");
        }
        assert!(!parse_bool(None));
    }

    #[test]
    fn trigger_modes() {
        assert!(parse_trigger(None, None).always);
        assert!(parse_trigger(Some("bogus"), Some("x")).always);
        assert!(parse_trigger(Some("always"), Some("x")).always);
        let t = parse_trigger(Some("ENV"), Some("s3cret"));
        assert!(!t.always && t.env && !t.cookie && !t.query);
        let env = |v| RequestInput {
            env: v,
            ..Default::default()
        };
        assert!(t.fires(&env(Some("s3cret"))));
        assert!(!t.fires(&env(Some("other"))));
        assert!(!t.fires(&env(None)));
        // an empty secret never fires
        let t = parse_trigger(Some("env,cookie,query"), Some(""));
        assert!(!t.fires(&env(Some(""))));
    }

    #[test]
    fn cookie_and_query_triggers() {
        let t = parse_trigger(Some("cookie, query"), Some("s3 cret"));
        assert!(t.cookie && t.query && !t.env && !t.always);
        let c = |v| RequestInput {
            cookie: Some(v),
            ..Default::default()
        };
        let q = |v| RequestInput {
            query: Some(v),
            ..Default::default()
        };
        assert!(t.fires(&c("a=1; PHP_PROFILER=s3%20cret; b=2")));
        assert!(t.fires(&c("PHP_PROFILER=s3+cret")));
        assert!(!t.fires(&c("PHP_PROFILER=s3cret")));
        assert!(!t.fires(&c("XPHP_PROFILER=s3 cret")));
        assert!(!t.fires(&c("PHP_PROFILER=")));
        assert!(t.fires(&q("x=1&PHP_PROFILER=s3%20cret&y=2")));
        assert!(!t.fires(&q("x=PHP_PROFILER=s3 cret")));
        assert!(!t.fires(&q("PHP_PROFILER=s3 cre")));
        // cookie secrets are not accepted in the query when only cookie is enabled
        let only_cookie = parse_trigger(Some("cookie"), Some("k"));
        assert!(!only_cookie.fires(&q("PHP_PROFILER=k")));
        assert!(only_cookie.fires(&c("PHP_PROFILER=k")));
        // truncated escapes do not panic
        assert!(!t.fires(&c("PHP_PROFILER=%")));
        assert!(!t.fires(&c("PHP_PROFILER=%2")));
    }

    #[test]
    fn empty_secret_never_fires() {
        let t = parse_trigger(Some("env"), Some(""));
        let env = |v| RequestInput {
            env: v,
            ..Default::default()
        };
        assert!(!t.fires(&env(Some(""))));
        assert!(!t.fires(&env(None)));
    }

    #[test]
    fn settings_defaults_are_safe() {
        let s = parse_settings(None, None, None, None, None);
        assert_eq!(s, Settings::default());
        assert!(!s.keep_literals && s.sql_enabled);
        // Anything other than an explicit "keep" redacts.
        assert!(!parse_settings(None, None, Some("full"), None, None).keep_literals);
        assert!(!parse_settings(None, None, Some(""), None, None).keep_literals);
        assert!(parse_settings(None, None, Some(" KEEP "), None, None).keep_literals);
    }

    #[test]
    fn settings_parsing() {
        let s = parse_settings(
            Some(" /var/prof "),
            Some("0"),
            None,
            Some("12"),
            Some("off"),
        );
        assert_eq!(s.output_dir, "/var/prof");
        assert!(!s.sql_enabled);
        assert_eq!(s.repeat_threshold, 12);
        assert!(!s.io_enabled);
        assert_eq!(
            parse_settings(Some(""), None, None, Some("abc"), None).repeat_threshold,
            5
        );
        assert_eq!(
            parse_settings(Some(""), None, None, None, None).output_dir,
            "/tmp"
        );
    }

    #[test]
    fn stream_settings_and_env_alias() {
        let d = Settings::default();
        assert!(with_stream(d.clone(), None, None, None, None, None)
            .stream
            .is_none());
        let s = with_stream(
            d.clone(),
            None,
            Some("2000"),
            Some("X-Request-Id, Cookie"),
            Some("keys"),
            Some("vector:9000"),
        );
        assert_eq!(
            s.stream,
            Some(crate::stream::Target::Udp("vector:9000".into()))
        );
        assert_eq!(s.stream_max, 2000);
        assert_eq!(s.http_headers, vec!["x-request-id".to_string()]);
        assert_eq!(s.http_query, crate::http::QueryMode::Keys);
        // The INI wins over the environment alias.
        let s = with_stream(d, Some("file"), None, None, None, Some("vector:9000"));
        assert_eq!(s.stream, Some(crate::stream::Target::File));
    }

    #[test]
    fn limits_parse_and_fall_back_safely() {
        let d = Settings::default();
        let s = with_limits(d.clone(), Some("0.25"), Some("1.5"), Some("100"), Some("7"));
        assert_eq!(
            (s.sample_permille, s.min_wall_ns, s.max_paths),
            (250, 1_500_000, 100)
        );
        for bad in ["2", "-1", "x", "NaN"] {
            assert_eq!(
                with_limits(d.clone(), Some(bad), None, None, None).sample_permille,
                1000,
                "{bad}"
            );
        }
        assert_eq!(
            with_limits(d.clone(), None, Some("-3"), Some("0"), Some("x")).max_paths,
            d.max_paths
        );
    }

    #[test]
    fn sampling_is_exact_at_the_edges_and_proportional_in_between() {
        assert!((0..1000).all(|r| sampled(1000, r)));
        assert!((0..1000).all(|r| !sampled(0, r)));
        assert_eq!((0..1000u64).filter(|&r| sampled(250, r)).count(), 250);
    }

    #[test]
    fn explicit_trigger_is_separate_from_always() {
        let t = parse_trigger(Some("always,query"), Some("s"));
        let none = RequestInput::default();
        let hit = RequestInput {
            query: Some("PHP_PROFILER=s"),
            ..Default::default()
        };
        assert!(t.fires(&none) && !t.fires_explicit(&none));
        assert!(t.fires_explicit(&hit));
    }
}

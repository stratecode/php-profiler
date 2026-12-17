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

#[derive(Debug, PartialEq, Eq)]
pub enum Trigger {
    /// Profile every request.
    Always,
    /// Profile only if env var `PHP_PROFILER_TRIGGER` equals the configured value.
    Env(String),
}

pub fn parse_trigger(mode: Option<&str>, value: Option<&str>) -> Trigger {
    match mode.map(|s| s.trim().to_ascii_lowercase()).as_deref() {
        Some("env") => Trigger::Env(value.unwrap_or("").to_owned()),
        _ => Trigger::Always,
    }
}

impl Trigger {
    pub fn fires(&self, env_value: Option<&str>) -> bool {
        match self {
            Trigger::Always => true,
            // An empty secret must never match: it would profile everything.
            Trigger::Env(secret) => !secret.is_empty() && env_value == Some(secret.as_str()),
        }
    }
}

/// Builds the per-request settings from raw INI strings. Invalid values fall
/// back to safe defaults (literals redacted, threshold 5).
pub fn parse_settings(
    output_dir: Option<&str>,
    sql: Option<&str>,
    sql_literals: Option<&str>,
    repeat_threshold: Option<&str>,
    io: Option<&str>,
    speedscope: Option<&str>,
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
        speedscope: speedscope.map_or(d.speedscope, |v| parse_bool(Some(v))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert_eq!(parse_trigger(None, None), Trigger::Always);
        assert_eq!(parse_trigger(Some("always"), Some("x")), Trigger::Always);
        let t = parse_trigger(Some("ENV"), Some("s3cret"));
        assert!(t.fires(Some("s3cret")));
        assert!(!t.fires(Some("other")));
        assert!(!t.fires(None));
    }

    #[test]
    fn empty_secret_never_fires() {
        let t = parse_trigger(Some("env"), Some(""));
        assert!(!t.fires(Some("")));
        assert!(!t.fires(None));
    }

    #[test]
    fn settings_defaults_are_safe() {
        let s = parse_settings(None, None, None, None, None, None);
        assert_eq!(s, Settings::default());
        assert!(!s.keep_literals && s.sql_enabled);
        // Anything other than an explicit "keep" redacts.
        assert!(!parse_settings(None, None, Some("full"), None, None, None).keep_literals);
        assert!(!parse_settings(None, None, Some(""), None, None, None).keep_literals);
        assert!(parse_settings(None, None, Some(" KEEP "), None, None, None).keep_literals);
    }

    #[test]
    fn settings_parsing() {
        let s = parse_settings(
            Some(" /var/prof "),
            Some("0"),
            None,
            Some("12"),
            Some("off"),
            Some("on"),
        );
        assert_eq!(s.output_dir, "/var/prof");
        assert!(!s.sql_enabled);
        assert_eq!(s.repeat_threshold, 12);
        assert!(!s.io_enabled);
        assert!(s.speedscope);
        assert_eq!(
            parse_settings(Some(""), None, None, Some("abc"), None, None).repeat_threshold,
            5
        );
        assert_eq!(
            parse_settings(Some(""), None, None, None, None, None).output_dir,
            "/tmp"
        );
    }
}

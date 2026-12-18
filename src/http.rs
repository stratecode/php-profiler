//! HTTP request context attached to the `request` message, so traces can be
//! grouped by route, status or a request id and failures correlated.
//!
//! Defaults are privacy-safe (AGENTS.md section 6): method, path without the
//! query string, status, size and `Host` only. The query string, and any header
//! beyond that, is opt-in, and credentials never leave the process.

use crate::export::json::escape;

/// How much of the query string is sent (`php_profiler.http_query`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum QueryMode {
    /// Nothing (default).
    #[default]
    Off,
    /// Parameter names only.
    Keys,
    /// The raw query string. May contain personal data.
    Full,
}

impl QueryMode {
    pub fn parse(s: Option<&str>) -> QueryMode {
        match s.map(|v| v.trim().to_ascii_lowercase()).as_deref() {
            Some("keys") => QueryMode::Keys,
            Some("full") => QueryMode::Full,
            _ => QueryMode::Off,
        }
    }
}

/// Headers that are never sent, even when listed in `php_profiler.http_headers`.
const DENIED_HEADERS: &[&str] = &[
    "authorization",
    "proxy-authorization",
    "cookie",
    "set-cookie",
    "x-api-key",
    "x-auth-token",
    "x-csrf-token",
    "x-xsrf-token",
];

/// Longest header value sent, in bytes.
const MAX_HEADER_VALUE: usize = 256;

/// Parses `php_profiler.http_headers` (comma-separated header names) into the
/// lowercase allowlist, dropping credentials.
pub fn parse_header_allowlist(s: Option<&str>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for h in s.unwrap_or("").split(',') {
        let h = h.trim().to_ascii_lowercase();
        let valid = !h.is_empty() && h.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
        if valid && !DENIED_HEADERS.contains(&h.as_str()) && !out.contains(&h) {
            out.push(h);
        }
    }
    out
}

/// `$_SERVER` key of a request header: `x-request-id` -> `HTTP_X_REQUEST_ID`.
pub fn server_key(header: &str) -> String {
    let mut k = String::from("HTTP_");
    k.extend(header.chars().map(|c| {
        if c == '-' {
            '_'
        } else {
            c.to_ascii_uppercase()
        }
    }));
    k
}

/// What the SAPI reports about the request, before redaction.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct RawHttp {
    pub method: String,
    /// Request URI as received, query string included.
    pub uri: String,
    pub query: String,
    pub status: u32,
    pub content_length: Option<u64>,
    pub host: Option<String>,
    /// `(lowercase header name, value)` for the allowlisted headers that are present.
    pub headers: Vec<(String, String)>,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct HttpInfo {
    pub method: String,
    pub path: String,
    /// Route template (`/orders/{id}`) when the application exposes one.
    pub route: Option<String>,
    pub query: Option<String>,
    pub query_keys: Option<Vec<String>>,
    pub status: u32,
    pub content_length: Option<u64>,
    pub host: Option<String>,
    pub headers: Vec<(String, String)>,
}

/// The trigger secret travels in this parameter and must never be exported.
const TRIGGER_PARAM: &str = crate::config::TRIGGER_KEY;

fn truncate(s: &str, max: usize) -> String {
    if s.len() <= max {
        return s.to_owned();
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    s[..end].to_owned()
}

fn without_trigger(query: &str) -> Vec<&str> {
    query
        .split('&')
        .filter(|p| !p.is_empty())
        .filter(|p| p.split('=').next() != Some(TRIGGER_PARAM))
        .collect()
}

/// Path of a request target: no query string or fragment, and no scheme and
/// authority when the client sent the absolute form (`GET http://h/p HTTP/1.1`).
fn request_path(uri: &str) -> String {
    let t = uri.split(['?', '#']).next().unwrap_or("");
    let t = match t.split_once("://") {
        Some((scheme, rest)) if !scheme.contains('/') => rest.find('/').map_or("/", |i| &rest[i..]),
        _ => t,
    };
    t.to_owned()
}

impl HttpInfo {
    pub fn from_raw(raw: RawHttp, mode: QueryMode) -> HttpInfo {
        let path = request_path(&raw.uri);
        let pairs = without_trigger(&raw.query);
        let (query, query_keys) = match mode {
            QueryMode::Off => (None, None),
            QueryMode::Full => (Some(truncate(&pairs.join("&"), 2048)), None),
            QueryMode::Keys => (
                None,
                Some(
                    pairs
                        .iter()
                        .map(|p| truncate(p.split('=').next().unwrap_or(""), 64))
                        .collect(),
                ),
            ),
        };
        HttpInfo {
            method: truncate(&raw.method, 16),
            path: truncate(&path, 1024),
            route: None,
            query,
            query_keys,
            status: raw.status,
            content_length: raw.content_length,
            host: raw.host.map(|h| truncate(&h, 255)),
            headers: raw
                .headers
                .into_iter()
                .map(|(k, v)| (k, truncate(&v, MAX_HEADER_VALUE)))
                .collect(),
        }
    }

    /// The `"http"` object of a `request` message.
    pub fn to_json(&self) -> String {
        let mut s = format!(
            "{{\"method\":\"{}\",\"path\":\"{}\",\"status\":{}",
            escape(&self.method),
            escape(&self.path),
            self.status
        );
        s.push_str(&match &self.route {
            Some(r) => format!(",\"route\":\"{}\"", escape(r)),
            None => ",\"route\":null".to_owned(),
        });
        if let Some(n) = self.content_length {
            s.push_str(&format!(",\"content_length\":{n}"));
        }
        if let Some(h) = &self.host {
            s.push_str(&format!(",\"host\":\"{}\"", escape(h)));
        }
        if let Some(q) = &self.query {
            s.push_str(&format!(",\"query\":\"{}\"", escape(q)));
        }
        if let Some(keys) = &self.query_keys {
            let list: Vec<String> = keys.iter().map(|k| format!("\"{}\"", escape(k))).collect();
            s.push_str(&format!(",\"query_keys\":[{}]", list.join(",")));
        }
        if !self.headers.is_empty() {
            let list: Vec<String> = self
                .headers
                .iter()
                .map(|(k, v)| format!("\"{}\":\"{}\"", escape(k), escape(v)))
                .collect();
            s.push_str(&format!(",\"headers\":{{{}}}", list.join(",")));
        }
        s.push('}');
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn raw() -> RawHttp {
        RawHttp {
            method: "POST".into(),
            uri: "/api/orders/42?token=abc&PHP_PROFILER=s3cret&page=2".into(),
            query: "token=abc&PHP_PROFILER=s3cret&page=2".into(),
            status: 500,
            content_length: Some(120),
            host: Some("shop.test".into()),
            headers: vec![("x-request-id".into(), "r-1".into())],
        }
    }

    #[test]
    fn default_sends_no_query_and_no_secret() {
        let h = HttpInfo::from_raw(raw(), QueryMode::Off);
        assert_eq!(h.path, "/api/orders/42");
        let j = h.to_json();
        assert!(!j.contains("token") && !j.contains("s3cret") && !j.contains("page"));
        assert!(j.starts_with("{\"method\":\"POST\",\"path\":\"/api/orders/42\",\"status\":500"));
        assert!(j.contains("\"content_length\":120") && j.contains("\"host\":\"shop.test\""));
        assert!(j.contains("\"headers\":{\"x-request-id\":\"r-1\"}"));
    }

    #[test]
    fn keys_mode_sends_names_only_and_never_the_trigger() {
        let j = HttpInfo::from_raw(raw(), QueryMode::Keys).to_json();
        assert!(j.contains("\"query_keys\":[\"token\",\"page\"]"));
        assert!(!j.contains("abc") && !j.contains("s3cret") && !j.contains("PHP_PROFILER"));
    }

    #[test]
    fn full_mode_keeps_values_but_drops_the_trigger() {
        let j = HttpInfo::from_raw(raw(), QueryMode::Full).to_json();
        assert!(j.contains("\"query\":\"token=abc&page=2\""));
        assert!(!j.contains("s3cret"));
    }

    #[test]
    fn allowlist_drops_credentials_and_junk() {
        let a = parse_header_allowlist(Some(
            " X-Request-Id, Authorization, cookie ,user-agent,x-request-id, bad header,, X_Api_Key",
        ));
        assert_eq!(a, vec!["x-request-id", "user-agent"]);
        assert_eq!(server_key("x-request-id"), "HTTP_X_REQUEST_ID");
        assert!(parse_header_allowlist(None).is_empty());
    }

    #[test]
    fn values_are_escaped_and_bounded() {
        let mut r = raw();
        r.uri = "/a\"b".into();
        r.headers = vec![("user-agent".into(), "é".repeat(300))];
        let h = HttpInfo::from_raw(r, QueryMode::Off);
        assert!(h.to_json().contains("\"path\":\"/a\\\"b\""));
        assert!(h.headers[0].1.len() <= MAX_HEADER_VALUE);
        assert!(h.headers[0].1.is_char_boundary(h.headers[0].1.len()));
        assert_eq!(QueryMode::parse(Some(" KEYS ")), QueryMode::Keys);
        assert_eq!(QueryMode::parse(Some("other")), QueryMode::Off);
    }

    #[test]
    fn path_handles_absolute_form_and_fragments() {
        assert_eq!(request_path("/a/b?x=1"), "/a/b");
        assert_eq!(request_path("http://shop.test:8080/a/b?x=1"), "/a/b");
        assert_eq!(request_path("https://shop.test"), "/");
        assert_eq!(request_path("/redirect?u=http://evil/x"), "/redirect");
        assert_eq!(request_path("/a#frag"), "/a");
        assert_eq!(request_path(""), "");
    }

    #[test]
    fn route_is_null_unless_set() {
        let mut h = HttpInfo::from_raw(raw(), QueryMode::Off);
        assert!(h.to_json().contains("\"route\":null"));
        h.route = Some("/api/orders/{id}".into());
        assert!(h.to_json().contains("\"route\":\"/api/orders/{id}\""));
    }
}

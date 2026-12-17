//! Interpretation of INI values. The values themselves are read by the C shim
//! (`INI_STR`) and passed down as C strings, which sidesteps the per-version
//! signature differences of `zend_ini_string`.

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
}

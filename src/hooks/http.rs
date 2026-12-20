//! Reads the HTTP request from the SAPI at RSHUTDOWN, for the `http` block of the
//! streamed `request` message. Only runs when streaming is enabled.

use crate::config::cstr;
use crate::http::{server_key, RawHttp};
use std::ffi::{c_char, c_long, CString};

extern "C" {
    /// Implemented in the C shim: value of `$_SERVER[key]` when it is a string, else NULL.
    /// The pointer is valid until the end of the request and NUL-terminated.
    fn php_profiler_server_var(key: *const c_char) -> *const c_char;
}

fn server_var(key: &str) -> Option<String> {
    let k = CString::new(key).ok()?;
    // SAFETY: `k` is a valid NUL-terminated string; the result is NULL or points
    // into a zend_string that outlives this call (request still active).
    unsafe { cstr(php_profiler_server_var(k.as_ptr())) }
}

/// Builds the raw HTTP context, or `None` when this is not an HTTP request (CLI).
///
/// # Safety
/// Pointers must be null or valid NUL-terminated strings (they come from
/// `SG(request_info)`).
pub unsafe fn capture(
    method: *const c_char,
    uri: *const c_char,
    query: *const c_char,
    status: c_long,
    content_length: c_long,
    allowlist: &[String],
) -> Option<RawHttp> {
    let method = cstr(method).filter(|m| !m.is_empty())?;
    Some(RawHttp {
        method,
        // `SG(request_info).request_uri` is SCRIPT_NAME/PATH_INFO under PHP-FPM
        // (`/index.php` behind a front controller), not what the client asked
        // for. The web server's REQUEST_URI is the real target; the SAPI value
        // is only the fallback (CLI server, or no such variable).
        uri: server_var("REQUEST_URI")
            .filter(|u| !u.is_empty())
            .or_else(|| cstr(uri))
            .unwrap_or_default(),
        query: cstr(query).unwrap_or_default(),
        // The engine reports 0 until a status is set explicitly: that means 200.
        status: if status > 0 { status as u32 } else { 200 },
        content_length: (content_length > 0).then_some(content_length as u64),
        host: server_var("HTTP_HOST"),
        headers: allowlist
            .iter()
            .filter_map(|h| server_var(&server_key(h)).map(|v| (h.clone(), v)))
            .collect(),
    })
}

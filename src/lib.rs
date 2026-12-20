//! php_profiler: a PHP profiling extension written in Rust.
//!
//! The PHP module entry lives in a thin C shim (`ext/php_profiler.c`) because the
//! Zend module ABI is defined through C macros that differ between PHP
//! versions. Every lifecycle hook forwards to the `extern "C"` functions below,
//! where all real logic lives.

pub mod clock;
pub mod collector;
pub mod config;
pub mod export;
pub mod ffi;
pub mod hash;
pub mod hooks;
pub mod http;
pub mod io;
pub mod profiler;
pub mod route;
pub mod sql;
pub mod stream;
pub mod worker;

use std::ffi::{c_char, c_int, c_long};
use std::sync::atomic::{AtomicBool, Ordering};

/// Extension version, single source of truth: `Cargo.toml`.
static VERSION: &str = concat!(env!("CARGO_PKG_VERSION"), "\0");

/// `SUCCESS` in the Zend Engine (`zend_result`/`ZEND_RESULT_CODE`).
const SUCCESS: c_int = 0;

/// Whether `php_profiler.enable` was on at startup (hooks installed).
static INSTALLED: AtomicBool = AtomicBool::new(false);

/// Returns the extension version as a NUL-terminated C string.
#[no_mangle]
pub extern "C" fn php_profiler_rs_version() -> *const c_char {
    VERSION.as_ptr().cast()
}

/// MINIT: called once per process when the module is loaded.
///
/// `enable` is the value of `php_profiler.enable`. When it is off no hook is
/// installed, so a disabled profiler costs nothing.
///
/// # Safety
/// `enable` must be null or a valid NUL-terminated string.
#[no_mangle]
pub unsafe extern "C" fn php_profiler_rs_minit(
    _type: c_int,
    _module_number: c_int,
    enable: *const c_char,
) -> c_int {
    if config::parse_bool(config::cstr(enable).as_deref()) {
        clock::init();
        hooks::install();
        INSTALLED.store(true, Ordering::Relaxed);
    }
    SUCCESS
}

/// MSHUTDOWN: called once per process when the module is unloaded.
#[no_mangle]
pub extern "C" fn php_profiler_rs_mshutdown(_type: c_int, _module_number: c_int) -> c_int {
    SUCCESS
}

/// RINIT: called at the start of every request.
///
/// # Safety
/// All pointers must be null or valid NUL-terminated strings.
#[no_mangle]
pub unsafe extern "C" fn php_profiler_rs_rinit(
    _type: c_int,
    _module_number: c_int,
    trigger_mode: *const c_char,
    trigger_value: *const c_char,
    output_dir: *const c_char,
    sql: *const c_char,
    sql_literals: *const c_char,
    sql_repeat_threshold: *const c_char,
    io: *const c_char,
    cookie: *const c_char,
    query: *const c_char,
    stream: *const c_char,
    stream_max: *const c_char,
    http_headers: *const c_char,
    http_query: *const c_char,
    sample_rate: *const c_char,
    min_wall_ms: *const c_char,
    max_paths: *const c_char,
    max_files: *const c_char,
    timeline: *const c_char,
    timeline_min_us: *const c_char,
    timeline_max_calls: *const c_char,
) -> c_int {
    if INSTALLED.load(Ordering::Relaxed) {
        let trigger = config::parse_trigger(
            config::cstr(trigger_mode).as_deref(),
            config::cstr(trigger_value).as_deref(),
        );
        let env = std::env::var("PHP_PROFILER_TRIGGER").ok();
        let cookie = config::cstr(cookie);
        let query = config::cstr(query);
        let input = config::RequestInput {
            env: env.as_deref(),
            cookie: cookie.as_deref(),
            query: query.as_deref(),
        };
        let go = trigger.fires_explicit(&input)
            || (trigger.always && sample_request(config::cstr(sample_rate).as_deref()));
        if go {
            let udp = std::env::var("PHP_PROFILER_UDP").ok();
            let base = config::parse_settings(
                config::cstr(output_dir).as_deref(),
                config::cstr(sql).as_deref(),
                config::cstr(sql_literals).as_deref(),
                config::cstr(sql_repeat_threshold).as_deref(),
                config::cstr(io).as_deref(),
            );
            let settings = config::with_stream(
                base,
                config::cstr(stream).as_deref(),
                config::cstr(stream_max).as_deref(),
                config::cstr(http_headers).as_deref(),
                config::cstr(http_query).as_deref(),
                udp.as_deref(),
            );
            let settings = config::with_limits(
                settings,
                config::cstr(sample_rate).as_deref(),
                config::cstr(min_wall_ms).as_deref(),
                config::cstr(max_paths).as_deref(),
                config::cstr(max_files).as_deref(),
            );
            let settings = config::with_timeline(
                settings,
                config::cstr(timeline).as_deref(),
                config::cstr(timeline_min_us).as_deref(),
                config::cstr(timeline_max_calls).as_deref(),
            );
            profiler::start_request(settings, hooks::snapshot());
        }
    }
    SUCCESS
}

/// Logs a profiler problem once per process, so a full disk does not flood the logs.
fn warn_once(msg: &str) {
    static WARNED: AtomicBool = AtomicBool::new(false);
    if !WARNED.swap(true, Ordering::Relaxed) {
        eprintln!("php_profiler: {msg} (further errors are not repeated)");
    }
}

/// Decides whether an `always`-triggered request is profiled (`php_profiler.sample_rate`).
fn sample_request(rate: Option<&str>) -> bool {
    let permille =
        config::with_limits(profiler::Settings::default(), rate, None, None, None).sample_permille;
    if permille >= 1000 {
        return true;
    }
    thread_local! {
        static RNG: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    }
    RNG.with(|c| {
        let mut x = c.get();
        if x == 0 {
            // Seeded once per thread from the clock and the pid; xorshift64 after that.
            x = stream::now_ms() as u64 ^ (u64::from(std::process::id()) << 32) | 1;
        }
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        c.set(x);
        config::sampled(permille, x)
    })
}

/// RSHUTDOWN: called at the end of every request. Writes the profile.
///
/// # Safety
/// All pointers must be null or valid NUL-terminated strings.
#[no_mangle]
pub unsafe extern "C" fn php_profiler_rs_rshutdown(
    _type: c_int,
    _module_number: c_int,
    method: *const c_char,
    uri: *const c_char,
    query: *const c_char,
    status: c_long,
    content_length: c_long,
    memory_limit: i64,
    err_type: c_int,
    err_msg: *const c_char,
    err_file: *const c_char,
    err_line: c_int,
) -> c_int {
    if profiler::is_active() {
        let fatal = config::cstr(err_msg).map(|message| stream::ErrInfo {
            kind: stream::error_kind(err_type),
            message,
            file: config::cstr(err_file),
            line: err_line,
        });
        let ctx = profiler::EndContext {
            memory_limit,
            fatal,
        };
        let http = profiler::stream_http_allowlist().and_then(|allow| {
            hooks::http::capture(method, uri, query, status, content_length, &allow)
        });
        match profiler::end_request(hooks::snapshot(), http, ctx) {
            Ok(_) => {}
            Err(e) => warn_once(&e),
        }
    }
    SUCCESS
}

/// `php_profiler_set_route(string $template)`: the application tells which route
/// template served the request (`/orders/{id}`).
///
/// # Safety
/// `route` must be null or a valid NUL-terminated string.
#[no_mangle]
pub unsafe extern "C" fn php_profiler_rs_set_route(route: *const c_char) {
    if let Some(r) = config::cstr(route) {
        profiler::set_route(&r);
    }
}

/// MINFO: renders the `phpinfo()` section.
///
/// # Safety
/// Must only be called by the Zend Engine while rendering `phpinfo()`.
#[no_mangle]
pub unsafe extern "C" fn php_profiler_rs_minfo(_module: *mut ffi::zend_module_entry) {
    let state = if INSTALLED.load(Ordering::Relaxed) {
        c"profiling enabled"
    } else {
        c"loaded, profiling disabled (php_profiler.enable=0)"
    };
    ffi::php_info_print_table_start();
    ffi::php_info_print_table_row(2, c"php_profiler support".as_ptr(), c"enabled".as_ptr());
    ffi::php_info_print_table_row(2, c"Version".as_ptr(), php_profiler_rs_version());
    ffi::php_info_print_table_row(2, c"State".as_ptr(), state.as_ptr());
    ffi::php_info_print_table_end();
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::CStr;

    #[test]
    fn version_is_nul_terminated_and_matches_cargo() {
        let v = unsafe { CStr::from_ptr(php_profiler_rs_version()) };
        assert_eq!(v.to_str().unwrap(), env!("CARGO_PKG_VERSION"));
    }
}

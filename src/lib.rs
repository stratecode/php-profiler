//! php_profiler: a PHP profiling extension written in Rust.
//!
//! The PHP module entry lives in a thin C shim (`ext/php_profiler.c`) because the
//! Zend module ABI is defined through C macros that differ between PHP
//! versions. Every lifecycle hook forwards to the `extern "C"` functions below,
//! where all real logic lives.

pub mod ffi;

use std::ffi::{c_char, c_int};

/// Extension version, single source of truth: `Cargo.toml`.
static VERSION: &str = concat!(env!("CARGO_PKG_VERSION"), "\0");

/// `SUCCESS` in the Zend Engine (`zend_result`/`ZEND_RESULT_CODE`).
const SUCCESS: c_int = 0;

/// Returns the extension version as a NUL-terminated C string.
#[no_mangle]
pub extern "C" fn php_profiler_rs_version() -> *const c_char {
    VERSION.as_ptr().cast()
}

/// MINIT: called once per process when the module is loaded.
#[no_mangle]
pub extern "C" fn php_profiler_rs_minit(_type: c_int, _module_number: c_int) -> c_int {
    SUCCESS
}

/// MSHUTDOWN: called once per process when the module is unloaded.
#[no_mangle]
pub extern "C" fn php_profiler_rs_mshutdown(_type: c_int, _module_number: c_int) -> c_int {
    SUCCESS
}

/// RINIT: called at the start of every request.
#[no_mangle]
pub extern "C" fn php_profiler_rs_rinit(_type: c_int, _module_number: c_int) -> c_int {
    SUCCESS
}

/// RSHUTDOWN: called at the end of every request.
#[no_mangle]
pub extern "C" fn php_profiler_rs_rshutdown(_type: c_int, _module_number: c_int) -> c_int {
    SUCCESS
}

/// MINFO: renders the `phpinfo()` section.
///
/// # Safety
/// Must only be called by the Zend Engine while rendering `phpinfo()`.
#[no_mangle]
pub unsafe extern "C" fn php_profiler_rs_minfo(_module: *mut ffi::zend_module_entry) {
    ffi::php_info_print_table_start();
    ffi::php_info_print_table_row(2, c"php_profiler support".as_ptr(), c"enabled".as_ptr());
    ffi::php_info_print_table_row(2, c"Version".as_ptr(), php_profiler_rs_version());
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

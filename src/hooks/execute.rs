//! `zend_execute_ex` / `zend_execute_internal` overrides.
//!
//! - `zend_execute_ex` is overridden only on PHP 7.x (8.0+ uses the Observer API).
//! - `zend_execute_internal` is overridden where the Observer API does not
//!   report internal functions (7.4, 8.0, 8.1).

use super::{on_enter, on_leave};
use crate::ffi::*;
use std::ptr::{addr_of, addr_of_mut};

#[cfg(php7)]
static mut PREV_EXECUTE_EX: Option<unsafe extern "C" fn(*mut zend_execute_data)> = None;

#[cfg(not(php_observer_internal))]
static mut PREV_EXECUTE_INTERNAL: Option<unsafe extern "C" fn(*mut zend_execute_data, *mut zval)> =
    None;

#[cfg(php7)]
unsafe extern "C" fn execute_ex_hook(ex: *mut zend_execute_data) {
    on_enter(ex);
    // SAFETY: set in `install` before the hook is published.
    match *addr_of!(PREV_EXECUTE_EX) {
        Some(prev) => prev(ex),
        None => execute_ex(ex),
    }
    on_leave(ex, std::ptr::null());
}

#[cfg(not(php_observer_internal))]
unsafe extern "C" fn execute_internal_hook(ex: *mut zend_execute_data, rv: *mut zval) {
    on_enter(ex);
    match *addr_of!(PREV_EXECUTE_INTERNAL) {
        Some(prev) => prev(ex, rv),
        None => execute_internal(ex, rv),
    }
    on_leave(ex, rv);
}

pub fn install() {
    // SAFETY: MINIT runs single-threaded before any request is served.
    unsafe {
        #[cfg(php7)]
        {
            *addr_of_mut!(PREV_EXECUTE_EX) = *addr_of!(zend_execute_ex);
            *addr_of_mut!(zend_execute_ex) = Some(execute_ex_hook);
        }
        #[cfg(not(php_observer_internal))]
        {
            *addr_of_mut!(PREV_EXECUTE_INTERNAL) = *addr_of!(zend_execute_internal);
            *addr_of_mut!(zend_execute_internal) = Some(execute_internal_hook);
        }
    }
}

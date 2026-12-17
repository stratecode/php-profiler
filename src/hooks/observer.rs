//! Zend Observer API hooks (PHP 8.0+).

use super::{on_enter, on_leave};
use crate::ffi::*;

unsafe extern "C" fn begin(ex: *mut zend_execute_data) {
    on_enter(ex);
}

unsafe extern "C" fn end(ex: *mut zend_execute_data, retval: *mut zval) {
    on_leave(ex, retval);
}

unsafe extern "C" fn init(_ex: *mut zend_execute_data) -> zend_observer_fcall_handlers {
    // The init result is cached per function for the lifetime of the process,
    // so always return handlers and let them check whether the request is active.
    zend_observer_fcall_handlers {
        begin: Some(begin),
        end: Some(end),
    }
}

pub fn install() {
    // SAFETY: must run during MINIT, which is where this is called from.
    unsafe { zend_observer_fcall_register(Some(init)) };
}

/// Fiber switches (PHP 8.1+): every fiber gets its own shadow call stack.
#[cfg(php_has_fibers)]
unsafe extern "C" fn fiber_switch(from: *mut zend_fiber_context, to: *mut zend_fiber_context) {
    let now = crate::clock::now_ns();
    crate::profiler::with_request(|r| {
        r.collector.switch_fiber(from as usize, to as usize, now);
    });
}

#[cfg(php_has_fibers)]
pub fn install_fibers() {
    // SAFETY: must run during MINIT, which is where this is called from.
    unsafe { zend_observer_fiber_switch_register(Some(fiber_switch)) };
}

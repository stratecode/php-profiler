//! Instrumentation of PHP function calls.
//!
//! - PHP 8.0+: Zend Observer API (user functions; internal functions from 8.2).
//! - PHP 7.4: `zend_execute_ex` override (user) and `zend_execute_internal` override (internal).
//! - PHP 8.0/8.1: additionally `zend_execute_internal` for internal functions.
//!
//! See docs/adr/0003-hook-strategy.md.

#[cfg(any(php7, not(php_observer_internal)))]
mod execute;
#[cfg(php_observer_api)]
mod observer;

use crate::ffi::*;
use crate::{clock, profiler};

const INTERNAL_FILE: &str = "";

/// Installs the hooks. Called once, from MINIT.
pub fn install() {
    #[cfg(php_observer_api)]
    observer::install();
    #[cfg(any(php7, not(php_observer_internal)))]
    execute::install();
}

unsafe fn zstr(s: *const zend_string) -> Option<String> {
    if s.is_null() {
        return None;
    }
    // SAFETY: zend_string stores `len` bytes starting at `val`.
    let bytes = std::slice::from_raw_parts((*s).val.as_ptr().cast::<u8>(), (*s).len);
    Some(String::from_utf8_lossy(bytes).into_owned())
}

#[inline]
fn is_user_code(ty: u8) -> bool {
    // ZEND_USER_CODE(type): internal functions have bit 0 set.
    ty & 1 == 0
}

#[inline]
fn memory_now() -> i64 {
    // SAFETY: plain engine query. `Default::default()` is `0`/`false` depending
    // on whether this PHP version declares the parameter as int or bool.
    unsafe { zend_memory_usage(Default::default()) as i64 }
}

/// Memory usage for use at request shutdown.
pub fn memory_for_shutdown() -> i64 {
    memory_now()
}

/// Called when a PHP function starts executing.
///
/// # Safety
/// `ex` must be a valid `zend_execute_data` for the function being entered.
pub unsafe fn on_enter(ex: *mut zend_execute_data) {
    if !profiler::is_active() || ex.is_null() {
        return;
    }
    let func = (*ex).func;
    if func.is_null() {
        return;
    }

    let ty = (*func).type_;
    let fname = zstr((*func).common.function_name);
    let (file, decl_line) = if is_user_code(ty) {
        (
            zstr((*func).op_array.filename).unwrap_or_default(),
            (*func).op_array.line_start,
        )
    } else {
        (INTERNAL_FILE.to_owned(), 0)
    };

    // Line in the caller that made this call.
    let prev = (*ex).prev_execute_data;
    let call_line = if !prev.is_null()
        && !(*prev).func.is_null()
        && is_user_code((*(*prev).func).type_)
        && !(*prev).opline.is_null()
    {
        (*(*prev).opline).lineno
    } else {
        0
    };

    let scope = (*func).common.scope;
    let mem = memory_now();
    let now = clock::now_ns();

    profiler::with_request(|req| {
        let name = match (fname, scope.is_null()) {
            (Some(f), false) => match zstr((*scope).name) {
                Some(c) => format!("{c}::{f}"),
                None => f,
            },
            (Some(f), true) => f,
            // No function name: the top-level script, or an include/require/eval.
            (None, _) if req.collector.depth() == 0 => "{main}".to_owned(),
            // The Observer API does not report includes, so for consistency
            // across PHP versions they are not recorded on 7.4 either: their
            // cost is attributed to the including function. Tracked in the
            // roadmap (phase 3, `zend_include_or_eval`).
            (None, _) => return,
        };
        let id = req.collector.intern(&name, &file, decl_line);
        req.collector.enter(ex as usize, id, call_line, now, mem);
    });
}

/// Called when a PHP function finishes (normally or by exception).
///
/// # Safety
/// `ex` must be the same pointer passed to the matching `on_enter`.
pub unsafe fn on_leave(ex: *mut zend_execute_data) {
    if !profiler::is_active() {
        return;
    }
    let mem = memory_now();
    let now = clock::now_ns();
    profiler::with_request(|req| req.collector.leave(ex as usize, now, mem));
}

//! `gc_collect_cycles` override: measures the time spent in the cycle
//! collector, both when PHP triggers it automatically and when userland calls
//! `gc_collect_cycles()`. Run and collected counts come from
//! `zend_gc_get_status` deltas instead (see `hooks::gc_status`).

use crate::ffi::*;
use crate::{clock, profiler};
use std::ffi::c_int;
use std::ptr::{addr_of, addr_of_mut};

static mut PREV_GC_COLLECT_CYCLES: Option<unsafe extern "C" fn() -> c_int> = None;

unsafe extern "C" fn gc_collect_cycles_hook() -> c_int {
    // SAFETY: set in `install` before the hook is published.
    let Some(prev) = *addr_of!(PREV_GC_COLLECT_CYCLES) else {
        return 0;
    };
    if !profiler::is_active() {
        return prev();
    }
    let t0 = clock::now_ns();
    let collected = prev();
    let dt = clock::now_ns().saturating_sub(t0);
    profiler::with_request(|req| req.gc_ns = req.gc_ns.saturating_add(dt));
    collected
}

pub fn install() {
    // SAFETY: MINIT runs single-threaded before any request is served.
    unsafe {
        *addr_of_mut!(PREV_GC_COLLECT_CYCLES) = *addr_of!(gc_collect_cycles);
        *addr_of_mut!(gc_collect_cycles) = Some(gc_collect_cycles_hook);
    }
}

//! `zend_compile_file` override: records the compilation of included files as
//! `compile: PATH` frames under the including function.
//!
//! The Observer API does not report includes (ADR 0005), so this is the only
//! portable way to make them visible. Only the compile/load step is measured:
//! the top-level code of the included file runs inside the includer's frame.
//! With opcache, a cache hit skips `zend_compile_file` when opcache's handler
//! is installed after ours, so only misses are seen in that case. See ADR 0007.

use super::{memory_now, zstr};
use crate::ffi::*;
use crate::{clock, profiler};
use std::ffi::c_int;
use std::ptr::{addr_of, addr_of_mut};
use std::sync::atomic::{AtomicUsize, Ordering};

type CompileFile = unsafe extern "C" fn(*mut zend_file_handle, c_int) -> *mut zend_op_array;

static mut PREV_COMPILE_FILE: Option<CompileFile> = None;

/// Tokens for synthetic frames count down from the top of the address space,
/// where no `zend_execute_data` pointer can live.
static NEXT_TOKEN: AtomicUsize = AtomicUsize::new(usize::MAX);

unsafe extern "C" fn compile_file_hook(fh: *mut zend_file_handle, ty: c_int) -> *mut zend_op_array {
    // SAFETY: set in `install` before the hook is published.
    let Some(prev) = *addr_of!(PREV_COMPILE_FILE) else {
        return std::ptr::null_mut();
    };
    if !profiler::is_active() {
        return prev(fh, ty);
    }
    let mem0 = memory_now();
    let t0 = clock::now_ns();
    let op = prev(fh, ty);
    if op.is_null() {
        return op;
    }
    let t1 = clock::now_ns();
    let mem1 = memory_now();
    // SAFETY: a successful compile returns a valid op_array.
    let file = zstr((*op).filename).unwrap_or_default();
    profiler::with_request(|req| {
        // Depth 0 is the main script itself, compiled before `{main}` starts.
        if req.collector.depth() == 0 {
            return;
        }
        let token = NEXT_TOKEN.fetch_sub(1, Ordering::Relaxed);
        let id = req.collector.intern(&format!("compile: {file}"), &file, 0);
        req.collector.enter(token, id, 0, t0, mem0);
        req.collector.leave(token, t1, mem1);
    });
    op
}

pub fn install() {
    // SAFETY: MINIT runs single-threaded before any request is served.
    unsafe {
        *addr_of_mut!(PREV_COMPILE_FILE) = *addr_of!(zend_compile_file);
        *addr_of_mut!(zend_compile_file) = Some(compile_file_hook);
    }
}

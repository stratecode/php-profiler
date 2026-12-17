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
mod pdo;

use crate::collector::MemSample;
use crate::ffi::*;
use crate::profiler::PendingSql;
use crate::sql::{self, SqlKind};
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
pub fn memory_now() -> MemSample {
    // SAFETY: plain engine queries. `Default::default()` is `0`/`false` depending
    // on whether this PHP version declares the parameter as int or bool.
    unsafe {
        MemSample::new(
            zend_memory_usage(Default::default()) as i64,
            zend_memory_peak_usage(Default::default()) as i64,
        )
    }
}

/// `true` for whichever type this PHP version uses for `real_usage` (bool or int).
trait Truthy {
    fn truthy() -> Self;
}
impl Truthy for bool {
    fn truthy() -> Self {
        true
    }
}
impl Truthy for i32 {
    fn truthy() -> Self {
        1
    }
}

/// Heap size reserved from the OS (`real_usage = true`): (current, peak).
pub fn memory_real() -> (i64, i64) {
    // SAFETY: plain engine queries.
    unsafe {
        (
            zend_memory_usage(Truthy::truthy()) as i64,
            zend_memory_peak_usage(Truthy::truthy()) as i64,
        )
    }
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

    // Name known up front for everything except main/include frames.
    let early_name = match (&fname, scope.is_null()) {
        (Some(f), false) => Some(match zstr((*scope).name) {
            Some(c) => format!("{c}::{f}"),
            None => f.clone(),
        }),
        (Some(f), true) => Some(f.clone()),
        (None, _) => None,
    };

    // SQL data is read from the frame before taking the request borrow.
    let sql_kind = early_name.as_deref().and_then(sql::classify);
    let sql_text = match sql_kind {
        Some(SqlKind::Query | SqlKind::Exec | SqlKind::Prepare) => pdo::first_string_arg(ex),
        _ => None,
    };
    let stmt_handle = match sql_kind {
        Some(SqlKind::Execute) => pdo::this_handle(ex),
        _ => None,
    };

    profiler::with_request(|req| {
        let name = match early_name {
            Some(n) => n,
            // No function name: the top-level script, or an include/require/eval.
            None if req.collector.depth() == 0 => "{main}".to_owned(),
            // The Observer API does not report includes, so for consistency
            // across PHP versions they are not recorded on 7.4 either: their
            // cost is attributed to the including function. Tracked in the
            // roadmap (phase 3, `zend_include_or_eval`).
            None => return,
        };

        // Resolve the SQL of this call (if it is one) before entering the frame.
        let sql_call = match sql_kind {
            Some(kind) if req.settings.sql_enabled => {
                let text = match kind {
                    SqlKind::Execute => stmt_handle.and_then(|h| req.statements.get(&h).cloned()),
                    _ => sql_text.map(|t| sql::normalize(&t, req.settings.keep_literals)),
                };
                let caller = req
                    .collector
                    .current_func()
                    .map(|id| req.collector.func(id).key.name.clone())
                    .unwrap_or_default();
                Some((
                    kind,
                    text.unwrap_or_else(|| "<unknown statement>".to_owned()),
                    caller,
                ))
            }
            _ => None,
        };

        let id = req.collector.intern(&name, &file, decl_line);
        req.collector.enter(ex as usize, id, call_line, now, mem);

        if let Some((kind, text, caller)) = sql_call {
            // A child frame spanning the whole call makes the SQL show up as
            // its own node and keeps the PDO method's exclusive cost near zero.
            let sql_id = req
                .collector
                .intern(&sql::node_label(kind, &text), "sql", 0);
            req.collector.enter(ex as usize + 1, sql_id, 0, now, mem);
            req.pending.push(PendingSql {
                token: ex as usize,
                kind,
                sql: text,
                caller,
                call_line,
                start_ns: now,
            });
        }
    });
}

/// Called when a PHP function finishes (normally or by exception).
///
/// `retval` is the call's return value when the hook has it, else null.
///
/// # Safety
/// `ex` must be the same pointer passed to the matching `on_enter`.
pub unsafe fn on_leave(ex: *mut zend_execute_data, retval: *const zval) {
    if !profiler::is_active() {
        return;
    }
    let mem = memory_now();
    let now = clock::now_ns();
    profiler::with_request(|req| {
        let pending = match req.pending.last() {
            Some(p) if p.token == ex as usize => req.pending.pop(),
            _ => None,
        };
        if let Some(p) = pending {
            let ret = pdo::inspect_return(retval);
            if ret.ok {
                if let (SqlKind::Query | SqlKind::Prepare, Some(h)) = (p.kind, ret.object) {
                    req.statements.insert(h, p.sql.clone());
                }
            }
            req.sql.record(sql::SqlEvent {
                kind: p.kind,
                sql: p.sql,
                duration_ns: now.saturating_sub(p.start_ns),
                rows: if p.kind == SqlKind::Exec {
                    ret.int
                } else {
                    None
                },
                ok: ret.ok,
                caller: p.caller,
                call_line: p.call_line,
            });
        }
        req.collector.leave(ex as usize, now, mem);
    });
}

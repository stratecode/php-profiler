//! Instrumentation of PHP function calls.
//!
//! - PHP 8.0+: Zend Observer API (user functions; internal functions from 8.2).
//! - PHP 7.4: `zend_execute_ex` override (user) and `zend_execute_internal` override (internal).
//! - PHP 8.0/8.1: additionally `zend_execute_internal` for internal functions.
//!
//! See docs/adr/0003-hook-strategy.md.

mod args;
mod compile;
#[cfg(any(php7, not(php_observer_internal)))]
mod execute;
mod gc;
pub mod http;
#[cfg(php_observer_api)]
mod observer;

use crate::collector::MemSample;
use crate::ffi::*;
use crate::io::{self, Bytes};
use crate::profiler::{CachedFunc, FuncCheck, GcStatus, PendingIo, PendingSql, Snapshot};
use crate::route::{self, RouteSource};
use crate::sql::{self, SqlKind};
use crate::worker;
use crate::{clock, profiler};

const INTERNAL_FILE: &str = "";

/// Installs the hooks. Called once, from MINIT.
pub fn install() {
    #[cfg(php_observer_api)]
    observer::install();
    #[cfg(php_has_fibers)]
    observer::install_fibers();
    #[cfg(any(php7, not(php_observer_internal)))]
    execute::install();
    compile::install();
    gc::install();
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

/// Engine counters of the cycle collector. Fields common to PHP 7.4 and 8.x.
pub fn gc_status() -> GcStatus {
    let mut st = zend_gc_status::default();
    // SAFETY: `st` is a valid out-parameter.
    unsafe { zend_gc_get_status(&mut st) };
    GcStatus {
        runs: u64::from(st.runs),
        collected: u64::from(st.collected),
    }
}

/// Measurements for the start or the end of a request.
pub fn snapshot() -> Snapshot {
    let (real_usage, real_peak) = memory_real();
    Snapshot {
        mem: memory_now(),
        real_usage,
        real_peak,
        gc: gc_status(),
        rss: worker::read_rss(),
    }
}

/// Records the route template a framework function holds, unless the app set one.
unsafe fn route_hint(ex: *mut zend_execute_data, src: RouteSource) {
    if let Some(raw) = args::this_string_prop(ex, src.property()) {
        profiler::set_detected_route(&src.template(&raw));
    }
}

/// Names and classification of a function seen for the first time in a request.
struct Fresh {
    /// `None` for the top-level script and include/eval frames.
    name: Option<String>,
    file: String,
    decl_line: u32,
}

/// Called when a PHP function starts executing.
///
/// Per function, the name, file and SQL/I/O classification are computed once
/// per request and cached by `zend_function` address. The cache entry is
/// validated against the function's name, scope, file and line, because the
/// engine may reuse the address of a freed closure for another function.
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
    let user = is_user_code(ty);
    let scope = (*func).common.scope;
    let check = FuncCheck {
        name: (*func).common.function_name as usize,
        scope: scope as usize,
        file: if user {
            (*func).op_array.filename as usize
        } else {
            0
        },
        line: if user { (*func).op_array.line_start } else { 0 },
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

    let mem = memory_now();
    let now = clock::now_ns();

    let cached = if check.name != 0 {
        profiler::with_request(|req| {
            req.func_cache
                .get(&(func as usize))
                .copied()
                .filter(|c| c.check == check)
        })
        .flatten()
    } else {
        None
    };

    let (sql_kind, io_op, route_src, curl_role, fresh) = match cached {
        Some(c) => (c.sql, c.io, c.route, c.curl, None),
        None => {
            let fname = zstr((*func).common.function_name);
            let (file, decl_line) = if user {
                (
                    zstr((*func).op_array.filename).unwrap_or_default(),
                    (*func).op_array.line_start,
                )
            } else {
                (INTERNAL_FILE.to_owned(), 0)
            };
            // Name known up front for everything except main/include frames.
            let name = match (&fname, scope.is_null()) {
                (Some(f), false) => Some(match zstr((*scope).name) {
                    Some(c) => format!("{c}::{f}"),
                    None => f.clone(),
                }),
                (Some(f), true) => Some(f.clone()),
                (None, _) => None,
            };
            let sql_kind = name.as_deref().and_then(sql::classify);
            // File and stream functions are internal; a user function can never
            // share the exact global name of one.
            let io_op = if user {
                None
            } else {
                name.as_deref().and_then(io::classify)
            };
            let route_src = if user {
                name.as_deref().and_then(route::classify)
            } else {
                None
            };
            let curl_role = if user {
                None
            } else {
                name.as_deref().and_then(io::curl_role)
            };
            (
                sql_kind,
                io_op,
                route_src,
                curl_role,
                Some(Fresh {
                    name,
                    file,
                    decl_line,
                }),
            )
        }
    };

    // Call arguments are read from the frame before taking the request borrow.
    let sql_text = match sql_kind {
        Some(SqlKind::Query | SqlKind::Exec | SqlKind::Prepare) => args::first_string_arg(ex),
        _ => None,
    };
    let stmt_handle = match sql_kind {
        Some(SqlKind::Execute) => args::this_handle(ex),
        _ => None,
    };
    if let Some(src) = route_src {
        route_hint(ex, src);
    }
    let io_path = match io_op {
        Some(op) if op.path_arg => args::first_string_arg(ex),
        _ => None,
    };

    // cURL: remember the URL a handle will fetch, and the handle `curl_exec` runs.
    let mut curl_set: Option<(u32, String)> = None;
    let mut curl_init_url: Option<Option<String>> = None;
    match curl_role {
        Some(io::CurlRole::Init) => curl_init_url = Some(args::first_string_arg(ex)),
        Some(io::CurlRole::SetOpt) => {
            if args::long_arg(ex, 1) == Some(io::CURLOPT_URL) {
                curl_set = args::handle_arg(ex, 0).zip(args::string_arg(ex, 2));
            }
        }
        Some(io::CurlRole::SetOptArray) => {
            curl_set = args::handle_arg(ex, 0).zip(args::array_string_at(ex, 1, io::CURLOPT_URL));
        }
        None => {}
    }
    let exec_handle = match io_op {
        Some(op) if !op.path_arg => args::handle_arg(ex, 0),
        _ => None,
    };

    profiler::with_request(|req| {
        if let Some((h, url)) = curl_set {
            if req.curl_urls.len() >= 1024 {
                req.curl_urls.clear();
            }
            req.curl_urls.insert(h, url);
        }
        if let Some(url) = curl_init_url {
            req.pending_curl.push((ex as usize, url));
        }
        let id = match (cached, fresh) {
            (Some(c), _) => c.id,
            (None, Some(f)) => {
                let cacheable = f.name.is_some();
                let name = match f.name {
                    Some(n) => n,
                    // No function name: the top-level script, or an include/require/eval.
                    None if req.collector.depth() == 0 => "{main}".to_owned(),
                    // Include frames are not recorded (ADR 0005); their compilation
                    // is, through the compile_file hook.
                    None => return,
                };
                let id = req.collector.intern(&name, &f.file, f.decl_line);
                if cacheable && check.name != 0 {
                    req.func_cache.insert(
                        func as usize,
                        CachedFunc {
                            check,
                            id,
                            sql: sql_kind,
                            io: io_op,
                            route: route_src,
                            curl: curl_role,
                        },
                    );
                }
                id
            }
            (None, None) => return,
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

        let io_call = match io_op {
            Some(op) if req.settings.io_enabled => {
                Some((req.collector.func(id).key.name.clone(), op))
            }
            _ => None,
        };
        let io_path = match (&io_call, exec_handle) {
            (Some((f, _)), Some(h)) if f == "curl_exec" => req.curl_urls.get(&h).cloned(),
            _ => io_path,
        };

        req.collector.enter(ex as usize, id, call_line, now, mem);

        if let Some((function, op)) = io_call {
            req.pending_io.push(PendingIo {
                token: ex as usize,
                function,
                kind: op.kind,
                path: io_path,
                bytes: op.bytes,
                start_ns: now,
            });
        }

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
            let ret = args::inspect_return(retval);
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
        if matches!(req.pending_curl.last(), Some((t, _)) if *t == ex as usize) {
            if let Some((_, url)) = req.pending_curl.pop() {
                if let Some(h) = args::inspect_return(retval).object {
                    match url {
                        Some(u) => {
                            req.curl_urls.insert(h, u);
                        }
                        // A reused handle id must not keep the previous URL.
                        None => {
                            req.curl_urls.remove(&h);
                        }
                    }
                }
            }
        }
        let pending_io = match req.pending_io.last() {
            Some(p) if p.token == ex as usize => req.pending_io.pop(),
            _ => None,
        };
        if let Some(p) = pending_io {
            let ret = args::inspect_return(retval);
            let bytes = match p.bytes {
                Bytes::None => 0,
                Bytes::StringLen => ret.str_len.unwrap_or(0),
                Bytes::Int => u64::try_from(ret.int.unwrap_or(0)).unwrap_or(0),
            };
            req.io.record(
                &p.function,
                p.kind,
                p.path.as_deref(),
                now.saturating_sub(p.start_ns),
                bytes,
                ret.ok,
            );
        }
        req.collector.leave(ex as usize, now, mem);
    });
}

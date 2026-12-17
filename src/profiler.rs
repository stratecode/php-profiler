//! Per-request profiler state. NTS: one request at a time per process, but the
//! state is thread-local so a future ZTS build only needs per-thread RINIT/RSHUTDOWN.

use crate::clock;
use crate::collector::{Collector, MemSample};
use crate::export::{cachegrind, json};
use crate::sql::{SqlCollector, SqlKind};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// Per-request settings, built from the INI values at RINIT.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    pub output_dir: String,
    pub sql_enabled: bool,
    pub keep_literals: bool,
    pub repeat_threshold: u32,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            output_dir: "/tmp".into(),
            sql_enabled: true,
            keep_literals: false,
            repeat_threshold: 5,
        }
    }
}

/// A PDO call that has started and not yet finished.
pub struct PendingSql {
    pub token: usize,
    pub kind: SqlKind,
    pub sql: String,
    pub caller: String,
    pub call_line: u32,
    pub start_ns: u64,
}

pub struct Request {
    pub collector: Collector,
    pub sql: SqlCollector,
    pub pending: Vec<PendingSql>,
    /// `PDOStatement` object handle -> normalised SQL, so `execute()` knows its query.
    pub statements: HashMap<u32, String>,
    pub settings: Settings,
}

thread_local! {
    static ACTIVE: Cell<bool> = const { Cell::new(false) };
    static REQUEST: RefCell<Option<Request>> = const { RefCell::new(None) };
}

static SEQ: AtomicU64 = AtomicU64::new(0);

#[inline]
pub fn is_active() -> bool {
    ACTIVE.with(Cell::get)
}

/// Runs `f` on the active request. Never called re-entrantly: callers must not
/// invoke PHP (or the previous execute handler) from inside `f`.
#[inline]
pub fn with_request<R>(f: impl FnOnce(&mut Request) -> R) -> Option<R> {
    REQUEST.with(|r| r.borrow_mut().as_mut().map(f))
}

pub fn start_request(settings: Settings) {
    clock::init();
    REQUEST.with(|r| {
        *r.borrow_mut() = Some(Request {
            collector: Collector::new(),
            sql: SqlCollector::new(),
            pending: Vec::new(),
            statements: HashMap::new(),
            settings,
        })
    });
    ACTIVE.with(|a| a.set(true));
}

/// Files written for one request.
#[derive(Debug, PartialEq, Eq)]
pub struct Written {
    pub cachegrind: PathBuf,
    pub sql: Option<PathBuf>,
}

/// Stops collecting, closes open frames and writes the profile.
pub fn end_request(mem_now: MemSample) -> Result<Option<Written>, String> {
    ACTIVE.with(|a| a.set(false));
    let Some(mut req) = REQUEST.with(|r| r.borrow_mut().take()) else {
        return Ok(None);
    };
    req.collector.finish(clock::now_ns(), mem_now);
    if req.collector.is_empty() {
        return Ok(None);
    }
    let cmd = req
        .collector
        .functions()
        .find(|(_, info, _)| info.key.name == "{main}")
        .map(|(_, info, _)| info.key.file.clone())
        .unwrap_or_default();
    let version = env!("CARGO_PKG_VERSION");

    let dir = PathBuf::from(&req.settings.output_dir);
    std::fs::create_dir_all(&dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    let stem = stem(&cmd);

    let cg_path = dir.join(format!("cachegrind.out.{stem}"));
    std::fs::write(&cg_path, cachegrind::render(&req.collector, &cmd, version))
        .map_err(|e| format!("cannot write {}: {e}", cg_path.display()))?;

    let sql_path = if req.sql.is_empty() {
        None
    } else {
        let p = dir.join(format!("sql.{stem}.json"));
        let doc = json::render_sql(&req.sql, &cmd, version, req.settings.repeat_threshold);
        std::fs::write(&p, doc).map_err(|e| format!("cannot write {}: {e}", p.display()))?;
        Some(p)
    };
    Ok(Some(Written {
        cachegrind: cg_path,
        sql: sql_path,
    }))
}

/// `<script>.<pid>.<seq>`, shared by every file of one request.
fn stem(cmd: &str) -> String {
    let base = Path::new(cmd)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("unknown");
    let base: String = base
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    format!("{}.{}.{}", base, std::process::id(), seq)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sql::SqlEvent;

    fn tmp(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("php_profiler_ut_{}_{}", name, std::process::id()))
    }

    fn settings(dir: &Path) -> Settings {
        Settings {
            output_dir: dir.to_str().unwrap().into(),
            ..Settings::default()
        }
    }

    #[test]
    fn stem_is_sanitised_and_unique() {
        let a = stem("/var/www/My App/index.php");
        let b = stem("/var/www/My App/index.php");
        assert!(a.starts_with("index.php."));
        assert_ne!(a, b);
        assert!(stem("/x/we ird$.php").contains("we_ird_.php"));
    }

    #[test]
    fn request_lifecycle_writes_cachegrind_and_sql() {
        let dir = tmp("both");
        start_request(settings(&dir));
        assert!(is_active());
        with_request(|r| {
            let id = r.collector.intern("{main}", "/t/x.php", 0);
            r.collector.enter(1, id, 0, 0, MemSample::default());
            r.sql.record(SqlEvent {
                kind: SqlKind::Query,
                sql: "SELECT ?".into(),
                duration_ns: 3,
                rows: None,
                ok: true,
                caller: "{main}".into(),
                call_line: 2,
            });
        });
        let w = end_request(MemSample::default())
            .unwrap()
            .expect("files written");
        assert!(!is_active());
        let body = std::fs::read_to_string(&w.cachegrind).unwrap();
        assert!(body.contains("fn={main}") && body.contains("cmd: /t/x.php"));
        let sql = std::fs::read_to_string(w.sql.expect("sql file")).unwrap();
        assert!(sql.contains("\"sql\": \"SELECT ?\""));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn no_sql_file_when_no_queries() {
        let dir = tmp("nosql");
        start_request(settings(&dir));
        with_request(|r| {
            let id = r.collector.intern("{main}", "/t/x.php", 0);
            r.collector.enter(1, id, 0, 0, MemSample::default());
        });
        let w = end_request(MemSample::default()).unwrap().unwrap();
        assert!(w.sql.is_none());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn empty_request_writes_nothing() {
        start_request(settings(Path::new("/nonexistent-should-not-be-created/x")));
        assert_eq!(end_request(MemSample::default()).unwrap(), None);
    }
}

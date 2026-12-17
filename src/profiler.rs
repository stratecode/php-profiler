//! Per-request profiler state. NTS: one request at a time per process, but the
//! state is thread-local so a future ZTS build only needs per-thread RINIT/RSHUTDOWN.

use crate::clock;
use crate::collector::{Collector, MemSample};
use crate::export::{cachegrind, json, speedscope};
use crate::io::{IoCollector, IoKind};
use crate::sql::{SqlCollector, SqlKind};
use crate::worker;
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
    pub io_enabled: bool,
    pub speedscope: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            output_dir: "/tmp".into(),
            sql_enabled: true,
            keep_literals: false,
            repeat_threshold: 5,
            io_enabled: true,
            speedscope: false,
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

/// A file/stream function call that has started and not yet finished.
pub struct PendingIo {
    pub token: usize,
    pub function: String,
    pub kind: IoKind,
    pub path: Option<String>,
    pub bytes: crate::io::Bytes,
    pub start_ns: u64,
}

/// What identifies a function besides its address (see `hooks::on_enter`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FuncCheck {
    pub name: usize,
    pub scope: usize,
    pub file: usize,
    pub line: u32,
}

/// Per-request cache entry: everything derived from a `zend_function`.
#[derive(Clone, Copy, Debug)]
pub struct CachedFunc {
    pub check: FuncCheck,
    pub id: crate::collector::FuncId,
    pub sql: Option<SqlKind>,
    pub io: Option<crate::io::IoOp>,
}

/// Hasher for pointer-sized keys: the default SipHash is needlessly slow here.
#[derive(Default)]
pub struct PtrHasher(u64);

impl std::hash::Hasher for PtrHasher {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 = (self.0.rotate_left(5) ^ u64::from(b)).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        }
    }
    fn write_usize(&mut self, n: usize) {
        self.0 = (n as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    }
}

pub type FuncCache = HashMap<usize, CachedFunc, std::hash::BuildHasherDefault<PtrHasher>>;

/// GC counters of the engine (`zend_gc_get_status`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GcStatus {
    pub runs: u64,
    pub collected: u64,
}

/// Engine and process measurements taken at request start and end.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Snapshot {
    pub mem: MemSample,
    /// Heap reserved from the OS (`real_usage`).
    pub real_usage: i64,
    pub real_peak: i64,
    pub gc: GcStatus,
    /// Resident set size of the process (Linux only).
    pub rss: Option<u64>,
}

pub struct Request {
    pub collector: Collector,
    pub sql: SqlCollector,
    pub io: IoCollector,
    pub pending: Vec<PendingSql>,
    pub pending_io: Vec<PendingIo>,
    pub func_cache: FuncCache,
    pub start: Snapshot,
    /// Time spent in `gc_collect_cycles`.
    pub gc_ns: u64,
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

pub fn start_request(settings: Settings, start: Snapshot) {
    clock::init();
    REQUEST.with(|r| {
        *r.borrow_mut() = Some(Request {
            collector: Collector::new(),
            sql: SqlCollector::new(),
            io: IoCollector::new(),
            pending: Vec::new(),
            pending_io: Vec::new(),
            func_cache: FuncCache::default(),
            start,
            gc_ns: 0,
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
    pub io: Option<PathBuf>,
    pub memory: PathBuf,
    pub speedscope: Option<PathBuf>,
}

/// Stops collecting, closes open frames and writes the profile.
pub fn end_request(end: Snapshot) -> Result<Option<Written>, String> {
    ACTIVE.with(|a| a.set(false));
    let Some(mut req) = REQUEST.with(|r| r.borrow_mut().take()) else {
        return Ok(None);
    };
    req.collector.finish(clock::now_ns(), end.mem);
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
    let io_path = if req.io.is_empty() {
        None
    } else {
        let p = dir.join(format!("io.{stem}.json"));
        std::fs::write(&p, json::render_io(&req.io, &cmd, version))
            .map_err(|e| format!("cannot write {}: {e}", p.display()))?;
        Some(p)
    };

    let ss_path = if req.settings.speedscope {
        let p = dir.join(format!("speedscope.{stem}.json"));
        std::fs::write(&p, speedscope::render(&req.collector, &cmd, version))
            .map_err(|e| format!("cannot write {}: {e}", p.display()))?;
        Some(p)
    } else {
        None
    };

    let report = json::MemoryReport {
        start: req.start,
        end,
        gc_ns: req.gc_ns,
        pid: std::process::id(),
        worker: worker::record_request(end.rss),
    };
    let mem_path = dir.join(format!("memory.{stem}.json"));
    std::fs::write(
        &mem_path,
        json::render_memory(&report, &req.collector, &cmd, version),
    )
    .map_err(|e| format!("cannot write {}: {e}", mem_path.display()))?;

    Ok(Some(Written {
        cachegrind: cg_path,
        sql: sql_path,
        io: io_path,
        memory: mem_path,
        speedscope: ss_path,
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
        start_request(settings(&dir), Snapshot::default());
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
        let w = end_request(Snapshot::default())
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
        start_request(settings(&dir), Snapshot::default());
        with_request(|r| {
            let id = r.collector.intern("{main}", "/t/x.php", 0);
            r.collector.enter(1, id, 0, 0, MemSample::default());
        });
        let w = end_request(Snapshot::default()).unwrap().unwrap();
        assert!(w.sql.is_none());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn empty_request_writes_nothing() {
        start_request(
            settings(Path::new("/nonexistent-should-not-be-created/x")),
            Snapshot::default(),
        );
        assert_eq!(end_request(Snapshot::default()).unwrap(), None);
    }
}

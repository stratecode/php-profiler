//! Per-request profiler state. NTS: one request at a time per process, but the
//! state is thread-local so a future ZTS build only needs per-thread RINIT/RSHUTDOWN.

use crate::clock;
use crate::collector::{Collector, MemSample};
use crate::export::{cachegrind, json};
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
    /// Where to stream the request's folded stacks (`php_profiler.stream`).
    pub stream: Option<crate::stream::Target>,
    /// Message size limit; 0 means the transport default.
    pub stream_max: usize,
    pub http_headers: Vec<String>,
    pub http_query: crate::http::QueryMode,
    /// Share of `always`-triggered requests that are profiled, in thousandths (1000 = all).
    pub sample_permille: u32,
    /// Requests faster than this are not written or streamed (0 = keep all).
    pub min_wall_ns: u64,
    /// Most distinct call paths kept per request when streaming.
    pub max_paths: usize,
    /// Keep only the newest N profiles in `output_dir` (0 = keep all).
    pub max_files: usize,
    /// Send the ordered calls of the request (`timeline` message). Needs `stream`.
    pub timeline: bool,
    /// Calls shorter than this are left out of the timeline.
    pub timeline_min_ns: u64,
    /// Most calls sent per request.
    pub timeline_max_calls: usize,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            output_dir: "/tmp".into(),
            sql_enabled: true,
            keep_literals: false,
            repeat_threshold: 5,
            io_enabled: true,
            stream: None,
            stream_max: 0,
            http_headers: Vec::new(),
            http_query: crate::http::QueryMode::Off,
            sample_permille: 1000,
            min_wall_ns: 0,
            max_paths: 200_000,
            max_files: 0,
            timeline: false,
            timeline_min_ns: 200_000,
            timeline_max_calls: 2_000,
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
    pub route: Option<crate::route::RouteSource>,
    pub curl: Option<crate::io::CurlRole>,
}

pub type FuncCache = crate::hash::FastMap<usize, CachedFunc>;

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

/// What the C shim knows at RSHUTDOWN besides the HTTP request.
#[derive(Default)]
pub struct EndContext {
    /// `memory_limit` in bytes, -1 when unlimited.
    pub memory_limit: i64,
    /// Set when the request ended on a fatal error.
    pub fatal: Option<crate::stream::ErrInfo>,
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
    /// cURL handle -> last `CURLOPT_URL`, so `curl_exec` knows its target.
    pub curl_urls: HashMap<u32, String>,
    /// `curl_init` calls in flight (frame token, URL argument): the handle is known on return.
    pub pending_curl: Vec<(usize, Option<String>)>,
    pub settings: Settings,
    /// Route template set by the application through `php_profiler_set_route()`.
    pub route: Option<String>,
    /// True once the application set the route itself; detection then stays out of the way.
    pub route_manual: bool,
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
            // The exact call-path trie costs a lookup per call: only pay it when streaming.
            collector: if settings.stream.is_some() {
                let c = Collector::with_paths(settings.max_paths);
                if settings.timeline {
                    c.with_timeline(settings.timeline_min_ns)
                } else {
                    c
                }
            } else {
                Collector::new()
            },
            sql: SqlCollector::new(),
            io: IoCollector::new(),
            pending: Vec::new(),
            pending_io: Vec::new(),
            func_cache: FuncCache::default(),
            start,
            gc_ns: 0,
            statements: HashMap::new(),
            curl_urls: HashMap::new(),
            pending_curl: Vec::new(),
            settings,
            route: None,
            route_manual: false,
        })
    });
    ACTIVE.with(|a| a.set(true));
}

/// Settings relevant to HTTP capture when this request streams, else `None`.
pub fn stream_http_allowlist() -> Option<Vec<String>> {
    with_request(|r| {
        r.settings
            .stream
            .as_ref()
            .map(|_| r.settings.http_headers.clone())
    })
    .flatten()
}

/// Records the route template (`/orders/{id}`) of the current request.
pub fn set_route(route: &str) {
    with_request(|r| {
        r.route = Some(route.chars().take(256).collect());
        r.route_manual = true;
    });
}

/// Route found by framework detection; ignored when the application set one.
pub fn set_detected_route(route: &str) {
    with_request(|r| {
        if !r.route_manual {
            r.route = Some(route.chars().take(256).collect());
        }
    });
}

/// Requests after which a process sends its symbols again, so that a collector
/// that lost the first datagrams or was restarted catches up.
const SYMBOL_RESEND_EVERY: u64 = 1000;

static SENT_SYMBOLS: std::sync::Mutex<Option<std::collections::HashSet<u64>>> =
    std::sync::Mutex::new(None);

/// Declaration sites of this request's user functions that the process has not
/// sent yet. Functions without a file (internal ones), `{main}` and the
/// synthetic `compile:` / `SQL` frames have none to report.
fn new_symbols(c: &Collector) -> Vec<crate::stream::Symbol> {
    use std::hash::{Hash, Hasher};
    let Ok(mut guard) = SENT_SYMBOLS.lock() else {
        return Vec::new();
    };
    let seen = guard.get_or_insert_with(Default::default);
    if SEQ.load(Ordering::Relaxed) % SYMBOL_RESEND_EVERY == 0 {
        seen.clear();
    }
    let mut out = Vec::new();
    for (_, info, _) in c.functions() {
        let (name, file) = (&info.key.name, &info.key.file);
        if file.is_empty()
            || name == "{main}"
            || name.starts_with("compile: ")
            || name.starts_with("SQL")
        {
            continue;
        }
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (name, file, info.line).hash(&mut h);
        if seen.insert(h.finish()) {
            out.push(crate::stream::Symbol {
                name: name.clone(),
                file: file.clone(),
                line: info.line,
            });
        }
    }
    out
}

/// Files written for one request.
#[derive(Debug, PartialEq, Eq)]
pub struct Written {
    pub cachegrind: PathBuf,
    pub sql: Option<PathBuf>,
    pub io: Option<PathBuf>,
    pub memory: PathBuf,
}

/// Stops collecting, closes open frames and writes the profile.
pub fn end_request(
    end: Snapshot,
    http: Option<crate::http::RawHttp>,
    ctx: EndContext,
) -> Result<Option<Written>, String> {
    ACTIVE.with(|a| a.set(false));
    let Some(mut req) = REQUEST.with(|r| r.borrow_mut().take()) else {
        return Ok(None);
    };
    req.collector.finish(clock::now_ns(), end.mem);
    if req.collector.is_empty() || req.collector.total_self_ns() < req.settings.min_wall_ns {
        return Ok(None);
    }
    let cmd = req
        .collector
        .functions()
        .find(|(_, info, _)| info.key.name == "{main}")
        .map(|(_, info, _)| info.key.file.clone())
        .unwrap_or_default();
    // Stream first: a full or read-only output directory must not lose the stream.
    let dir = PathBuf::from(&req.settings.output_dir);
    let stem = stem(&cmd);
    if req.settings.stream == Some(crate::stream::Target::File) {
        let _ = std::fs::create_dir_all(&dir);
    }
    if let Some(target) = &req.settings.stream {
        let folded = req.collector.folded();
        let wall_ns = folded.iter().map(|(_, ns)| ns).sum();
        let app = Path::new(&cmd)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("unknown");
        let http = http.map(|raw| {
            let mut h = crate::http::HttpInfo::from_raw(raw, req.settings.http_query);
            h.route = req.route.clone();
            h
        });
        let symbols = new_symbols(&req.collector);
        let timeline =
            req.collector
                .timeline(req.settings.timeline_max_calls)
                .map(|(calls, truncated)| crate::stream::Timeline {
                    truncated,
                    calls: calls
                        .into_iter()
                        .map(|c| crate::stream::TlEvent {
                            start_ns: c.start_ns,
                            dur_ns: c.dur_ns,
                            depth: c.depth,
                            name: req.collector.func(c.func).key.name.clone(),
                            line: c.call_line,
                        })
                        .collect(),
                });
        let meta = crate::stream::Meta {
            app,
            host: crate::stream::hostname(),
            pid: std::process::id(),
            req: SEQ.load(Ordering::Relaxed),
            wall_ns,
            http: http.as_ref(),
            mem: Some(crate::stream::MemInfo {
                peak: end.mem.peak,
                peak_real: end.real_peak,
                usage: end.mem.usage,
                limit: ctx.memory_limit,
                rss: end.rss,
            }),
            error: ctx.fatal.as_ref(),
            truncated: req.collector.paths_truncated(),
            sql: Some(&req.sql),
            io: Some(&req.io),
            repeat: req.settings.repeat_threshold,
            symbols: &symbols,
            timeline: timeline.as_ref(),
        };
        let max = match req.settings.stream_max {
            0 => target.default_max(),
            n => n.max(crate::stream::MIN_MAX),
        };
        let msgs = crate::stream::messages(&meta, &folded, max, crate::stream::now_ms());
        crate::stream::send(target, &dir, &stem, &msgs);
    }

    let written = write_files(&req, &dir, &stem, &cmd, end);
    if written.is_ok() && req.settings.max_files > 0 {
        prune(&dir, req.settings.max_files);
    }
    written.map(Some)
}

/// Writes the cachegrind, SQL, I/O and memory files of a request.
fn write_files(
    req: &Request,
    dir: &Path,
    stem: &str,
    cmd: &str,
    end: Snapshot,
) -> Result<Written, String> {
    let version = env!("CARGO_PKG_VERSION");
    std::fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    let cg_path = dir.join(format!("cachegrind.out.{stem}"));
    std::fs::write(&cg_path, cachegrind::render(&req.collector, cmd, version))
        .map_err(|e| format!("cannot write {}: {e}", cg_path.display()))?;

    let sql_path = if req.sql.is_empty() {
        None
    } else {
        let p = dir.join(format!("sql.{stem}.json"));
        let doc = json::render_sql(&req.sql, cmd, version, req.settings.repeat_threshold);
        std::fs::write(&p, doc).map_err(|e| format!("cannot write {}: {e}", p.display()))?;
        Some(p)
    };
    let io_path = if req.io.is_empty() {
        None
    } else {
        let p = dir.join(format!("io.{stem}.json"));
        std::fs::write(&p, json::render_io(&req.io, cmd, version))
            .map_err(|e| format!("cannot write {}: {e}", p.display()))?;
        Some(p)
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
        json::render_memory(&report, &req.collector, cmd, version),
    )
    .map_err(|e| format!("cannot write {}: {e}", mem_path.display()))?;

    Ok(Written {
        cachegrind: cg_path,
        sql: sql_path,
        io: io_path,
        memory: mem_path,
    })
}

/// Keeps the newest `keep` profiles in `dir`, deleting the oldest complete sets
/// (every file that shares the stem of a `cachegrind.out.*` file). Only names this
/// extension generates are touched.
fn prune(dir: &Path, keep: usize) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    let mut sets: Vec<(std::time::SystemTime, String)> = rd
        .filter_map(Result::ok)
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            let stem = name.strip_prefix("cachegrind.out.")?.to_owned();
            let ok = stem
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'));
            let mtime = e.metadata().ok()?.modified().ok()?;
            ok.then_some((mtime, stem))
        })
        .collect();
    if sets.len() <= keep {
        return;
    }
    sets.sort();
    for (_, stem) in &sets[..sets.len() - keep] {
        for f in [
            format!("cachegrind.out.{stem}"),
            format!("sql.{stem}.json"),
            format!("io.{stem}.json"),
            format!("memory.{stem}.json"),
            format!("stacks.{stem}.ndjson"),
        ] {
            // Another worker may have removed it already.
            let _ = std::fs::remove_file(dir.join(f));
        }
    }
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
        let w = end_request(Snapshot::default(), None, EndContext::default())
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
        let w = end_request(Snapshot::default(), None, EndContext::default())
            .unwrap()
            .unwrap();
        assert!(w.sql.is_none());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn empty_request_writes_nothing() {
        start_request(
            settings(Path::new("/nonexistent-should-not-be-created/x")),
            Snapshot::default(),
        );
        assert_eq!(
            end_request(Snapshot::default(), None, EndContext::default()).unwrap(),
            None
        );
    }

    #[test]
    fn prune_keeps_the_newest_sets_and_only_touches_its_own_files() {
        let dir = tmp("prune");
        std::fs::create_dir_all(&dir).unwrap();
        for i in 0..5 {
            let stem = format!("a.php.1.{i}");
            for f in [
                format!("cachegrind.out.{stem}"),
                format!("memory.{stem}.json"),
                format!("stacks.{stem}.ndjson"),
            ] {
                std::fs::write(dir.join(f), "x").unwrap();
            }
            std::thread::sleep(std::time::Duration::from_millis(15));
        }
        std::fs::write(dir.join("keep-me.txt"), "x").unwrap();
        std::fs::write(dir.join("cachegrind.out.weird name"), "x").unwrap();
        prune(&dir, 2);
        let mut left: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        left.sort();
        assert_eq!(
            left,
            vec![
                "cachegrind.out.a.php.1.3",
                "cachegrind.out.a.php.1.4",
                "cachegrind.out.weird name",
                "keep-me.txt",
                "memory.a.php.1.3.json",
                "memory.a.php.1.4.json",
                "stacks.a.php.1.3.ndjson",
                "stacks.a.php.1.4.ndjson",
            ]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}

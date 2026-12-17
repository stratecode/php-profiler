//! Per-request profiler state. NTS: one request at a time per process, but the
//! state is thread-local so a future ZTS build only needs per-thread RINIT/RSHUTDOWN.

use crate::clock;
use crate::collector::Collector;
use crate::export::cachegrind;
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

pub struct Request {
    pub collector: Collector,
}

thread_local! {
    static ACTIVE: Cell<bool> = const { Cell::new(false) };
    static REQUEST: RefCell<Option<Request>> = const { RefCell::new(None) };
    static OUTPUT_DIR: RefCell<PathBuf> = RefCell::new(PathBuf::from("/tmp"));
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

pub fn start_request(output_dir: &str) {
    clock::init();
    if !output_dir.is_empty() {
        OUTPUT_DIR.with(|d| *d.borrow_mut() = PathBuf::from(output_dir));
    }
    REQUEST.with(|r| {
        *r.borrow_mut() = Some(Request {
            collector: Collector::new(),
        })
    });
    ACTIVE.with(|a| a.set(true));
}

/// Stops collecting, closes open frames and writes the profile.
/// Returns the path of the written file, if any.
pub fn end_request(mem_now: i64) -> Result<Option<PathBuf>, String> {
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
    let doc = cachegrind::render(&req.collector, &cmd, env!("CARGO_PKG_VERSION"));

    let dir = OUTPUT_DIR.with(|d| d.borrow().clone());
    std::fs::create_dir_all(&dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    let path = dir.join(file_name(&cmd));
    std::fs::write(&path, doc).map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    Ok(Some(path))
}

fn file_name(cmd: &str) -> String {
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
    format!("cachegrind.out.{}.{}.{}", base, std::process::id(), seq)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_name_is_sanitised_and_unique() {
        let a = file_name("/var/www/My App/index.php");
        let b = file_name("/var/www/My App/index.php");
        assert!(a.starts_with("cachegrind.out.index.php."));
        assert_ne!(a, b);
        assert!(file_name("/x/we ird$.php").contains("we_ird_.php"));
    }

    #[test]
    fn request_lifecycle_writes_a_file() {
        let dir = std::env::temp_dir().join(format!("php_profiler_ut_{}", std::process::id()));
        start_request(dir.to_str().unwrap());
        assert!(is_active());
        with_request(|r| {
            let id = r.collector.intern("{main}", "/t/x.php", 0);
            r.collector.enter(1, id, 0, 0, 0);
        });
        let path = end_request(0).unwrap().expect("file written");
        assert!(!is_active());
        let body = std::fs::read_to_string(&path).unwrap();
        assert!(body.contains("fn={main}"));
        assert!(body.contains("cmd: /t/x.php"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn empty_request_writes_nothing() {
        start_request("/nonexistent-should-not-be-created/x");
        assert_eq!(end_request(0).unwrap(), None);
    }
}

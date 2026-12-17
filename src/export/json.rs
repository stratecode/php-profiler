//! JSON summary of the SQL calls of a request. Hand-written to avoid a
//! dependency for a handful of strings and numbers.

use crate::collector::Collector;
use crate::io::{IoCollector, IoStats, REPORT_PATHS};
use crate::profiler::Snapshot;
use crate::sql::SqlCollector;
use crate::worker::WorkerSummary;
use std::fmt::Write;

pub fn escape(s: &str) -> String {
    let mut o = String::with_capacity(s.len() + 2);
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            '\r' => o.push_str("\\r"),
            '\t' => o.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(o, "\\u{:04x}", c as u32);
            }
            c => o.push(c),
        }
    }
    o
}

pub fn render_sql(c: &SqlCollector, script: &str, version: &str, threshold: u32) -> String {
    let mut o = String::new();
    let _ = write!(
        o,
        "{{\n  \"version\": 1,\n  \"creator\": \"php_profiler {}\",\n  \"script\": \"{}\",\n",
        escape(version),
        escape(script)
    );
    let _ = write!(
        o,
        "  \"totals\": {{\"calls\": {}, \"time_ns\": {}}},\n  \"repeat_threshold\": {},\n  \"queries\": [",
        c.total_calls(),
        c.total_ns(),
        threshold
    );
    for (i, (kind, sql, s)) in c.queries().enumerate() {
        let _ = write!(o, "{}\n    {{", if i == 0 { "" } else { "," });
        let _ = write!(
            o,
            "\"kind\": \"{}\", \"sql\": \"{}\", \"count\": {}, \"errors\": {}, \"total_ns\": {}, \"max_ns\": {}, \"rows\": {}, \"repeated\": {}, \"callers\": [",
            kind.as_str(),
            escape(sql),
            s.count,
            s.errors,
            s.total_ns,
            s.max_ns,
            s.rows.map_or("null".to_owned(), |r| r.to_string()),
            s.repeated(threshold)
        );
        for (j, ((f, line), n)) in s.callers.iter().enumerate() {
            let _ = write!(
                o,
                "{}{{\"function\": \"{}\", \"line\": {}, \"count\": {}}}",
                if j == 0 { "" } else { ", " },
                escape(f),
                line,
                n
            );
        }
        o.push_str("]}");
    }
    o.push_str("\n  ]\n}\n");
    o
}

/// Functions listed in the memory report.
const REPORT_FUNCTIONS: usize = 100;

pub struct MemoryReport {
    pub start: Snapshot,
    pub end: Snapshot,
    pub gc_ns: u64,
    pub pid: u32,
    pub worker: WorkerSummary,
}

fn num(v: f64, decimals: usize) -> String {
    if v.is_finite() {
        format!("{v:.decimals$}")
    } else {
        "0".to_owned()
    }
}

fn opt(v: Option<u64>) -> String {
    v.map_or("null".to_owned(), |n| n.to_string())
}

/// Request-level memory, GC, worker trend and the functions with the highest
/// peak memory growth.
pub fn render_memory(r: &MemoryReport, c: &Collector, script: &str, version: &str) -> String {
    let mut o = String::new();
    let _ = write!(
        o,
        "{{\n  \"version\": 1,\n  \"creator\": \"php_profiler {}\",\n  \"script\": \"{}\",\n",
        escape(version),
        escape(script)
    );
    let _ = writeln!(
        o,
        "  \"memory\": {{\"start_bytes\": {}, \"end_bytes\": {}, \"peak_bytes\": {}, \"growth_bytes\": {}, \"real_start_bytes\": {}, \"real_end_bytes\": {}, \"real_peak_bytes\": {}}},",
        r.start.mem.usage,
        r.end.mem.usage,
        r.end.mem.peak,
        r.end.mem.usage - r.start.mem.usage,
        r.start.real_usage,
        r.end.real_usage,
        r.end.real_peak
    );
    let _ = writeln!(
        o,
        "  \"gc\": {{\"runs\": {}, \"collected\": {}, \"time_ns\": {}}},",
        r.end.gc.runs.saturating_sub(r.start.gc.runs),
        r.end.gc.collected.saturating_sub(r.start.gc.collected),
        r.gc_ns
    );
    let (slope, r2, samples, leak) = match &r.worker.trend {
        Some(t) => (
            num(t.slope_bytes_per_request, 1),
            num(t.r_squared, 3),
            t.samples.to_string(),
            t.suspected_leak.to_string(),
        ),
        None => ("null".into(), "null".into(), "0".into(), "null".into()),
    };
    let _ = writeln!(
        o,
        "  \"worker\": {{\"pid\": {}, \"requests_seen\": {}, \"rss_start_bytes\": {}, \"rss_end_bytes\": {}, \"samples\": {}, \"slope_bytes_per_request\": {}, \"r_squared\": {}, \"suspected_leak\": {}}},",
        r.pid,
        r.worker.requests_seen,
        opt(r.start.rss),
        opt(r.end.rss),
        samples,
        slope,
        r2,
        leak
    );
    let mut fns: Vec<_> = c
        .functions()
        .filter(|(_, _, s)| s.peak_mem > 0)
        .map(|(_, i, s)| (i, s))
        .collect();
    fns.sort_by(|a, b| {
        b.1.peak_mem
            .cmp(&a.1.peak_mem)
            .then(a.0.key.name.cmp(&b.0.key.name))
    });
    fns.truncate(REPORT_FUNCTIONS);
    o.push_str("  \"functions_by_peak\": [");
    for (i, (info, s)) in fns.iter().enumerate() {
        let _ = write!(
            o,
            "{}\n    {{\"function\": \"{}\", \"file\": \"{}\", \"calls\": {}, \"peak_bytes\": {}}}",
            if i == 0 { "" } else { "," },
            escape(&info.key.name),
            escape(&info.key.file),
            s.calls,
            s.peak_mem
        );
    }
    o.push_str("\n  ]\n}\n");
    o
}

fn io_stats(s: &IoStats) -> String {
    format!(
        "\"calls\": {}, \"errors\": {}, \"time_ns\": {}, \"bytes_read\": {}, \"bytes_written\": {}",
        s.calls, s.errors, s.time_ns, s.bytes_read, s.bytes_written
    )
}

/// File and stream I/O of a request, by function and by path.
pub fn render_io(c: &IoCollector, script: &str, version: &str) -> String {
    let mut o = String::new();
    let _ = write!(
        o,
        "{{\n  \"version\": 1,\n  \"creator\": \"php_profiler {}\",\n  \"script\": \"{}\",\n  \"totals\": {{{}}},\n  \"functions\": [",
        escape(version),
        escape(script),
        io_stats(&c.total())
    );
    for (i, (name, s)) in c.functions().enumerate() {
        let _ = write!(
            o,
            "{}\n    {{\"function\": \"{}\", {}}}",
            if i == 0 { "" } else { "," },
            escape(name),
            io_stats(s)
        );
    }
    o.push_str("\n  ],\n  \"paths\": [");
    for (i, (path, s)) in c.top_paths(REPORT_PATHS).into_iter().enumerate() {
        let _ = write!(
            o,
            "{}\n    {{\"path\": \"{}\", {}}}",
            if i == 0 { "" } else { "," },
            escape(path),
            io_stats(s)
        );
    }
    let _ = write!(o, "\n  ],\n  \"paths_dropped\": {}\n}}\n", c.paths_dropped);
    o
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sql::{SqlEvent, SqlKind};

    #[test]
    fn escapes_special_characters() {
        assert_eq!(escape("a\"b\\c\nd\te\u{1}"), "a\\\"b\\\\c\\nd\\te\\u0001");
        assert_eq!(escape("ñ→"), "ñ→");
    }

    #[test]
    fn renders_expected_document() {
        let mut c = SqlCollector::new();
        c.record(SqlEvent {
            kind: SqlKind::Exec,
            sql: "DELETE FROM \"t\"".into(),
            duration_ns: 7,
            rows: Some(2),
            ok: true,
            caller: "Repo::purge".into(),
            call_line: 9,
        });
        let got = render_sql(&c, "/app/a.php", "0.0.0", 5);
        let expected = r#"{
  "version": 1,
  "creator": "php_profiler 0.0.0",
  "script": "/app/a.php",
  "totals": {"calls": 1, "time_ns": 7},
  "repeat_threshold": 5,
  "queries": [
    {"kind": "exec", "sql": "DELETE FROM \"t\"", "count": 1, "errors": 0, "total_ns": 7, "max_ns": 7, "rows": 2, "repeated": false, "callers": [{"function": "Repo::purge", "line": 9, "count": 1}]}
  ]
}
"#;
        assert_eq!(got, expected);
    }

    #[test]
    fn empty_collector_is_valid_json_shape() {
        let c = SqlCollector::new();
        let got = render_sql(&c, "x", "0", 5);
        assert!(got.contains("\"queries\": [\n  ]"));
    }

    #[test]
    fn memory_report_shape() {
        use crate::collector::MemSample;
        let mut c = Collector::new();
        let f = c.intern("work", "/a.php", 3);
        c.enter(1, f, 0, 0, MemSample::new(100, 100));
        c.leave(1, 10, MemSample::new(100, 5100));
        let r = MemoryReport {
            start: Snapshot {
                rss: Some(1000),
                ..Snapshot::default()
            },
            end: Snapshot {
                mem: MemSample::new(150, 5100),
                rss: Some(2000),
                ..Snapshot::default()
            },
            gc_ns: 9,
            pid: 7,
            worker: WorkerSummary {
                requests_seen: 3,
                trend: None,
            },
        };
        let got = render_memory(&r, &c, "/a.php", "0.0.0");
        assert!(got.contains("\"growth_bytes\": 150"), "{got}");
        assert!(got.contains("\"gc\": {\"runs\": 0, \"collected\": 0, \"time_ns\": 9}"));
        assert!(got.contains("\"requests_seen\": 3, \"rss_start_bytes\": 1000, \"rss_end_bytes\": 2000, \"samples\": 0"));
        assert!(got.contains("\"suspected_leak\": null"));
        assert!(got.contains(
            "{\"function\": \"work\", \"file\": \"/a.php\", \"calls\": 1, \"peak_bytes\": 5000}"
        ));
    }

    #[test]
    fn io_report_shape() {
        use crate::io::IoKind;
        let mut c = IoCollector::new();
        c.record("fwrite", IoKind::Write, None, 5, 7, true);
        c.record(
            "file_get_contents",
            IoKind::Read,
            Some("https://u:p@h/x?k=v"),
            9,
            40,
            true,
        );
        let got = render_io(&c, "/a.php", "0.0.0");
        assert!(got.contains("\"totals\": {\"calls\": 2, \"errors\": 0, \"time_ns\": 14, \"bytes_read\": 40, \"bytes_written\": 7}"), "{got}");
        assert!(got.contains("\"path\": \"https://h/x\""));
        assert!(!got.contains("u:p") && !got.contains("k=v"));
        assert!(got.contains("\"paths_dropped\": 0"));
    }
}

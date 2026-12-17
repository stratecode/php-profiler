//! Cachegrind/Callgrind format writer, readable by QCachegrind, KCachegrind
//! and Webgrind.
//!
//! Events: `Time_(ns)` (wall time) and `Memory_(bytes)` (net memory growth).
//! Callgrind costs are unsigned, so negative memory deltas are clamped to 0.

#[cfg(test)]
use crate::collector::MemSample;
use crate::collector::{Collector, Cost};
use std::fmt::Write;

const INTERNAL_FILE: &str = "php:internal";

fn clamp(c: Cost) -> (u64, u64) {
    (c.time_ns, c.mem.max(0) as u64)
}

/// Names go on single lines; make sure they cannot break the format.
fn clean(s: &str) -> String {
    s.replace(['\n', '\r'], " ")
}

fn file_of(f: &str) -> &str {
    if f.is_empty() {
        INTERNAL_FILE
    } else {
        f
    }
}

/// Renders the collected profile. `cmd` is shown as the profiled command.
pub fn render(c: &Collector, cmd: &str, version: &str) -> String {
    let mut out = String::with_capacity(4096);
    let _ = writeln!(out, "version: 1");
    let _ = writeln!(out, "creator: php_profiler {version}");
    let _ = writeln!(out, "cmd: {}", clean(cmd));
    let _ = writeln!(out, "part: 1");
    let _ = writeln!(out);
    let _ = writeln!(out, "positions: line");
    let _ = writeln!(out, "events: Time_(ns) Memory_(bytes)");

    let mut total = (0u64, 0u64);
    for (_, _, stats) in c.functions() {
        let (t, m) = clamp(stats.exclusive);
        total.0 += t;
        total.1 += m;
    }
    let _ = writeln!(out, "summary: {} {}", total.0, total.1);
    let _ = writeln!(out);

    let mut edges = c.edges().peekable();
    for (id, info, stats) in c.functions() {
        let (t, m) = clamp(stats.exclusive);
        let _ = writeln!(out, "fl={}", clean(file_of(&info.key.file)));
        let _ = writeln!(out, "fn={}", clean(&info.key.name));
        let _ = writeln!(out, "{} {} {}", info.line, t, m);

        // Edges are sorted by caller id first, so they can be consumed in step.
        while let Some(&(caller, callee, call_line, edge)) = edges.peek() {
            if caller != id {
                break;
            }
            edges.next();
            let target = c.func(callee);
            let (et, em) = clamp(edge.inclusive);
            let _ = writeln!(out, "cfl={}", clean(file_of(&target.key.file)));
            let _ = writeln!(out, "cfn={}", clean(&target.key.name));
            let _ = writeln!(out, "calls={} {}", edge.calls, target.line);
            let _ = writeln!(out, "{call_line} {et} {em}");
        }
        let _ = writeln!(out);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(u: i64) -> MemSample {
        MemSample::new(u, u)
    }

    #[test]
    fn renders_expected_document() {
        let mut c = Collector::new();
        let main = c.intern("{main}", "/app/a.php", 0);
        let foo = c.intern("foo", "/app/a.php", 3);
        let strlen = c.intern("strlen", "", 0);
        c.enter(1, main, 0, 0, m(1000));
        c.enter(2, foo, 12, 10, m(1000));
        c.enter(3, strlen, 4, 20, m(1000));
        c.leave(3, 25, m(1000));
        c.leave(2, 70, m(1500));
        c.leave(1, 100, m(1500));

        let got = render(&c, "/app/a.php", "0.0.0");
        let expected = "\
version: 1
creator: php_profiler 0.0.0
cmd: /app/a.php
part: 1

positions: line
events: Time_(ns) Memory_(bytes)
summary: 100 500

fl=/app/a.php
fn={main}
0 40 0
cfl=/app/a.php
cfn=foo
calls=1 3
12 60 500

fl=/app/a.php
fn=foo
3 55 500
cfl=php:internal
cfn=strlen
calls=1 0
4 5 0

fl=php:internal
fn=strlen
0 5 0

";
        assert_eq!(got, expected);
    }

    #[test]
    fn negative_memory_is_clamped_and_names_are_sanitised() {
        let mut c = Collector::new();
        let f = c.intern("we\nird", "x.php", 1);
        c.enter(1, f, 0, 0, m(1000));
        c.leave(1, 5, m(400));
        let got = render(&c, "x\ny", "0");
        assert!(got.contains("cmd: x y\n"));
        assert!(got.contains("fn=we ird\n"));
        assert!(got.contains("\n1 5 0\n"));
    }
}

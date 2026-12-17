//! speedscope (https://www.speedscope.app) "sampled" profile.
//!
//! The collector keeps a call *graph* (time per caller -> callee edge), not a
//! timeline, so the exact stack of every sample is not available. The stacks
//! are reconstructed top-down: a function's time is split between its callers
//! in proportion to the inclusive time of each incoming edge (the same
//! propagation gprof2dot uses). The result is exact for functions with a single
//! caller path and an estimate where one function is called from several
//! places. Recursion is flattened: back edges are dropped, and the self time of
//! a recursive function is counted once, in full.

use super::json::escape;
use crate::collector::{Collector, FuncId};
use std::collections::BTreeMap;
use std::fmt::Write;

/// Paths lighter than this fraction of the total are folded into their parent.
const MIN_SHARE: f64 = 1e-5;
const MAX_DEPTH: usize = 200;

struct Graph {
    /// caller -> callee -> inclusive time over all call sites.
    out: BTreeMap<FuncId, BTreeMap<FuncId, u64>>,
    /// Sum of the inclusive time of every edge into a function.
    in_total: BTreeMap<FuncId, u64>,
}

fn graph(c: &Collector, roots: &[FuncId]) -> Graph {
    let mut full: BTreeMap<FuncId, BTreeMap<FuncId, u64>> = BTreeMap::new();
    for (caller, callee, _, e) in c.edges() {
        *full.entry(caller).or_default().entry(callee).or_default() += e.inclusive.time_ns;
    }
    // Drop back edges (recursion, mutual recursion) so the rest is a DAG in
    // which the shares of a function's callers add up to exactly one.
    let mut back: Vec<(FuncId, FuncId)> = Vec::new();
    let mut state: BTreeMap<FuncId, u8> = BTreeMap::new(); // 1 = on stack, 2 = done
    for &r in roots {
        mark_back_edges(r, &full, &mut state, &mut back);
    }
    for (a, b) in back {
        if let Some(m) = full.get_mut(&a) {
            m.remove(&b);
        }
    }
    let mut in_total: BTreeMap<FuncId, u64> = BTreeMap::new();
    for callees in full.values() {
        for (&callee, &ns) in callees {
            *in_total.entry(callee).or_default() += ns;
        }
    }
    Graph {
        out: full,
        in_total,
    }
}

fn mark_back_edges(
    f: FuncId,
    g: &BTreeMap<FuncId, BTreeMap<FuncId, u64>>,
    state: &mut BTreeMap<FuncId, u8>,
    back: &mut Vec<(FuncId, FuncId)>,
) {
    state.insert(f, 1);
    if let Some(children) = g.get(&f) {
        for &child in children.keys() {
            match state.get(&child) {
                Some(1) => back.push((f, child)),
                Some(_) => {}
                None => mark_back_edges(child, g, state, back),
            }
        }
    }
    state.insert(f, 2);
}

struct Walk<'a> {
    c: &'a Collector,
    g: &'a Graph,
    total: f64,
    path: Vec<FuncId>,
    samples: Vec<(Vec<FuncId>, u64)>,
}

impl Walk<'_> {
    /// `phi`: fraction of this function's activity that flows through the current path.
    fn visit(&mut self, f: FuncId, phi: f64) {
        self.path.push(f);
        let own = self.c.stats(f).exclusive.time_ns as f64 * phi;
        if own >= 0.5 {
            self.samples.push((self.path.clone(), own.round() as u64));
        }
        if self.path.len() < MAX_DEPTH {
            if let Some(children) = self.g.out.get(&f) {
                for (&child, &edge_ns) in children {
                    if self.path.contains(&child) {
                        continue;
                    }
                    let denom = self.g.in_total.get(&child).copied().unwrap_or(0);
                    if denom == 0 {
                        continue;
                    }
                    let child_phi = phi * edge_ns as f64 / denom as f64;
                    // Prune by the child's whole subtree: cheap upper bound is its inclusive total.
                    if child_phi * denom as f64 >= self.total * MIN_SHARE {
                        self.visit(child, child_phi);
                    }
                }
            }
        }
        self.path.pop();
    }
}

pub fn render(c: &Collector, name: &str, version: &str) -> String {
    let total: u64 = c.functions().map(|(_, _, s)| s.exclusive.time_ns).sum();
    // Roots: functions nobody calls. If every function is called (pure
    // recursion), start from the first one seen.
    let called: std::collections::BTreeSet<FuncId> = c
        .edges()
        .filter(|&(a, b, _, _)| a != b)
        .map(|(_, b, _, _)| b)
        .collect();
    let mut roots: Vec<FuncId> = c
        .functions()
        .map(|(id, _, _)| id)
        .filter(|id| !called.contains(id))
        .collect();
    if roots.is_empty() {
        roots.extend(c.functions().map(|(id, _, _)| id).take(1));
    }
    let g = graph(c, &roots);
    let mut w = Walk {
        c,
        g: &g,
        total: total as f64,
        path: Vec::new(),
        samples: Vec::new(),
    };
    for &r in &roots {
        w.visit(r, 1.0);
    }

    let mut o = String::new();
    let _ = write!(
        o,
        "{{\n  \"$schema\": \"https://www.speedscope.app/file-format-schema.json\",\n  \"exporter\": \"php_profiler {}\",\n  \"name\": \"{}\",\n  \"activeProfileIndex\": 0,\n  \"shared\": {{\"frames\": [",
        escape(version),
        escape(name)
    );
    for (i, (_, info, _)) in c.functions().enumerate() {
        let _ = write!(
            o,
            "{}\n    {{\"name\": \"{}\"{}}}",
            if i == 0 { "" } else { "," },
            escape(&info.key.name),
            if info.key.file.is_empty() {
                String::new()
            } else {
                format!(
                    ", \"file\": \"{}\", \"line\": {}",
                    escape(&info.key.file),
                    info.line
                )
            }
        );
    }
    let weight_sum: u64 = w.samples.iter().map(|(_, n)| n).sum();
    let _ = write!(
        o,
        "\n  ]}},\n  \"profiles\": [{{\n    \"type\": \"sampled\",\n    \"name\": \"{}\",\n    \"unit\": \"nanoseconds\",\n    \"startValue\": 0,\n    \"endValue\": {},\n    \"samples\": [",
        escape(name),
        weight_sum
    );
    for (i, (stack, _)) in w.samples.iter().enumerate() {
        let ids: Vec<String> = stack.iter().map(ToString::to_string).collect();
        let _ = write!(
            o,
            "{}\n      [{}]",
            if i == 0 { "" } else { "," },
            ids.join(", ")
        );
    }
    o.push_str("\n    ],\n    \"weights\": [");
    let ws: Vec<String> = w.samples.iter().map(|(_, n)| n.to_string()).collect();
    o.push_str(&ws.join(", "));
    o.push_str("]\n  }]\n}\n");
    o
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::collector::MemSample;

    fn m() -> MemSample {
        MemSample::default()
    }

    /// main(0..100) -> a(10..60) -> b(20..40); main also calls b(70..80).
    fn sample() -> Collector {
        let mut c = Collector::new();
        let main = c.intern("{main}", "/x.php", 0);
        let a = c.intern("a", "/x.php", 3);
        let b = c.intern("b", "/x.php", 7);
        c.enter(1, main, 0, 0, m());
        c.enter(2, a, 1, 10, m());
        c.enter(3, b, 2, 20, m());
        c.leave(3, 40, m());
        c.leave(2, 60, m());
        c.enter(4, b, 3, 70, m());
        c.leave(4, 80, m());
        c.leave(1, 100, m());
        c
    }

    fn parse(doc: &str) -> (Vec<String>, Vec<Vec<usize>>, Vec<u64>) {
        // Tiny extraction without a JSON dependency: frames, samples, weights.
        let names = doc
            .split("\"name\": \"")
            .skip(2)
            .map(|s| s.split('"').next().unwrap().to_owned())
            .collect::<Vec<_>>();
        let samples_part = doc.split("\"samples\": [").nth(1).unwrap();
        let (samples_txt, rest) = samples_part.split_once("\"weights\": [").unwrap();
        let stacks = samples_txt
            .split('[')
            .skip(1)
            .map(|s| {
                s.split(']')
                    .next()
                    .unwrap()
                    .split(',')
                    .map(|n| n.trim().parse().unwrap())
                    .collect()
            })
            .collect();
        let weights = rest
            .split(']')
            .next()
            .unwrap()
            .split(',')
            .map(|n| n.trim().parse().unwrap())
            .collect();
        (names, stacks, weights)
    }

    #[test]
    fn total_weight_equals_total_self_time() {
        let c = sample();
        let doc = render(&c, "x.php", "0.0.0");
        let (_, _, weights) = parse(&doc);
        assert_eq!(weights.iter().sum::<u64>(), 100);
        assert!(doc.contains("\"type\": \"sampled\"") && doc.contains("\"unit\": \"nanoseconds\""));
    }

    #[test]
    fn shared_callee_is_split_by_edge_inclusive_time() {
        let c = sample();
        let doc = render(&c, "x.php", "0.0.0");
        let (_, stacks, weights) = parse(&doc);
        // b: self 30 = 20 (via a) + 10 (via main); a's edge carries 20 of 30 inclusive.
        let via_a = stacks.iter().position(|s| s == &vec![0, 1, 2]).unwrap();
        let via_main = stacks.iter().position(|s| s == &vec![0, 2]).unwrap();
        assert_eq!(weights[via_a], 20);
        assert_eq!(weights[via_main], 10);
    }

    #[test]
    fn recursion_terminates_and_keeps_total() {
        let mut c = Collector::new();
        let f = c.intern("f", "/r.php", 1);
        c.enter(1, f, 0, 0, m());
        c.enter(2, f, 1, 10, m());
        c.enter(3, f, 1, 20, m());
        c.leave(3, 30, m());
        c.leave(2, 40, m());
        c.leave(1, 50, m());
        let (_, _, weights) = parse(&render(&c, "r", "0"));
        assert_eq!(weights.iter().sum::<u64>(), 50);
    }

    #[test]
    fn names_are_escaped() {
        let mut c = Collector::new();
        let f = c.intern("we\"ird\\name", "/a.php", 1);
        c.enter(1, f, 0, 0, m());
        c.leave(1, 5, m());
        assert!(render(&c, "n", "0").contains("we\\\"ird\\\\name"));
    }

    #[test]
    fn mutual_recursion_keeps_total() {
        let mut c = Collector::new();
        let main = c.intern("{main}", "/m.php", 0);
        let a = c.intern("a", "/m.php", 1);
        let b = c.intern("b", "/m.php", 2);
        c.enter(1, main, 0, 0, m());
        c.enter(2, a, 1, 10, m());
        c.enter(3, b, 1, 20, m());
        c.enter(4, a, 1, 30, m());
        c.leave(4, 40, m());
        c.leave(3, 50, m());
        c.leave(2, 60, m());
        c.leave(1, 70, m());
        let (_, _, weights) = parse(&render(&c, "m", "0"));
        assert_eq!(weights.iter().sum::<u64>(), 70);
    }
}

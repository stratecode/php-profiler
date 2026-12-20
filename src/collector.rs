//! Call-tree aggregation. Pure Rust: no Zend types, so it is fully unit-testable.
//!
//! Calls are aggregated by call-path edge (caller, callee, call-site line)
//! instead of being stored one by one, which bounds memory regardless of how
//! many calls a request makes.
//!
//! Time is in nanoseconds. Memory is the signed change of PHP's memory usage
//! between function entry and exit (inclusive of callees).

use std::collections::{BTreeMap, HashMap};

pub type FuncId = usize;

/// Identity of a function for aggregation purposes.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct FuncKey {
    pub name: String,
    pub file: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FuncInfo {
    pub key: FuncKey,
    /// Line where the function is declared (0 for internal functions).
    pub line: u32,
}

/// Memory reading at a call boundary.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MemSample {
    /// Current usage in bytes.
    pub usage: i64,
    /// Process-wide high-water mark of usage so far.
    pub peak: i64,
}

impl MemSample {
    pub fn new(usage: i64, peak: i64) -> Self {
        MemSample { usage, peak }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Cost {
    pub time_ns: u64,
    pub mem: i64,
}

impl Cost {
    fn add(&mut self, other: Cost) {
        self.time_ns = self.time_ns.saturating_add(other.time_ns);
        self.mem = self.mem.saturating_add(other.mem);
    }
}

/// Aggregated calls from one caller to one callee at one call-site line.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Edge {
    pub calls: u64,
    /// Inclusive cost of all those calls.
    pub inclusive: Cost,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FuncStats {
    pub calls: u64,
    /// Exclusive cost (own work, without callees).
    pub exclusive: Cost,
    /// Highest memory growth above the usage at entry, over all calls
    /// (callees included). Observed at call boundaries, and exact when the call
    /// raised the process high-water mark. Never negative.
    pub peak_mem: i64,
}

struct Frame {
    /// Opaque token identifying the PHP frame (e.g. the execute_data address),
    /// used to re-synchronise when enter/leave events are unbalanced.
    token: usize,
    func: FuncId,
    call_line: u32,
    start_ns: u64,
    start_mem: i64,
    start_peak: i64,
    /// Highest usage seen while this frame was open.
    max_mem: i64,
    child: Cost,
    /// Node of this call in the call-path trie (`NO_NODE` when paths are not tracked).
    node: u32,
}

/// One distinct call stack (root to this function) with its exact self time.
#[derive(Clone, Copy, Debug)]
struct PathNode {
    parent: u32,
    func: FuncId,
    self_ns: u64,
}

const NO_NODE: u32 = u32::MAX;

/// One finished call kept for the timeline: when it started (relative to the
/// first call of the request), how long it took, how deep it was.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TimelineCall {
    pub start_ns: u64,
    pub dur_ns: u64,
    pub depth: u32,
    pub func: FuncId,
    pub call_line: u32,
}

/// Candidate calls kept while the request runs; past this the timeline is marked truncated.
const TIMELINE_CANDIDATES: usize = 200_000;

#[derive(Default)]
struct TimelineLog {
    min_ns: u64,
    t0: Option<u64>,
    calls: Vec<TimelineCall>,
    overflow: bool,
}

/// Frames kept per streamed stack (innermost first); see [`Collector::folded`].
pub const MAX_STACK_DEPTH: usize = 128;

struct Parked {
    stack: Vec<Frame>,
    since_ns: u64,
    resumer: usize,
}

#[derive(Default)]
pub struct Collector {
    funcs: Vec<FuncInfo>,
    index: HashMap<FuncKey, FuncId>,
    stats: Vec<FuncStats>,
    edges: BTreeMap<(FuncId, FuncId, u32), Edge>,
    stack: Vec<Frame>,
    /// Call stacks of fibers that are not running right now, keyed by context.
    parked: HashMap<usize, Parked>,
    /// Context that owns `stack` (0 until the first switch).
    cur: usize,
    /// Context that resumed `cur`; it gets the run time back when `cur` yields.
    cur_resumer: usize,
    cur_run_start_ns: u64,
    /// Call-path trie: one node per distinct stack. Only filled when `track_paths` is on.
    track_paths: bool,
    nodes: Vec<PathNode>,
    node_index: crate::hash::FastMap<(u32, FuncId), u32>,
    /// Most trie nodes kept; deeper new paths are folded into their parent.
    max_nodes: usize,
    paths_truncated: bool,
    /// Number of `leave` events that did not match any open frame.
    pub unmatched_leaves: u64,
    /// Ordered call log, only when the timeline is enabled.
    timeline: Option<TimelineLog>,
}

impl Collector {
    pub fn new() -> Self {
        Self::default()
    }

    /// Also records exact call paths (see [`Collector::folded`]). Costs one hash
    /// lookup per call, so it is off unless a stream target is configured.
    pub fn with_paths(max_nodes: usize) -> Self {
        Collector {
            track_paths: true,
            max_nodes,
            ..Self::default()
        }
    }

    /// True if the path cap was hit and some paths were folded into their parent.
    /// Keeps every finished call of at least `min_ns` so that the request can be
    /// replayed in order. A parent always lasts at least as long as its children, so
    /// the kept calls form a consistent tree.
    pub fn with_timeline(mut self, min_ns: u64) -> Self {
        self.timeline = Some(TimelineLog {
            min_ns,
            ..TimelineLog::default()
        });
        self
    }

    /// The `max` longest calls in execution order (start time, then depth), and
    /// whether any call was left out because of the cap or the candidate limit.
    /// A long call is never dropped in favour of a shorter one, so a kept call
    /// always has its ancestors.
    pub fn timeline(&self, max: usize) -> Option<(Vec<TimelineCall>, bool)> {
        let log = self.timeline.as_ref()?;
        let mut calls = log.calls.clone();
        let mut cut = log.overflow;
        if calls.len() > max {
            calls.sort_by(|a, b| {
                b.dur_ns
                    .cmp(&a.dur_ns)
                    .then(a.depth.cmp(&b.depth))
                    .then(a.start_ns.cmp(&b.start_ns))
            });
            calls.truncate(max);
            cut = true;
        }
        calls.sort_by(|a, b| a.start_ns.cmp(&b.start_ns).then(a.depth.cmp(&b.depth)));
        Some((calls, cut))
    }

    pub fn paths_truncated(&self) -> bool {
        self.paths_truncated
    }

    /// Sum of the exclusive time of every function (the wall time of the profile).
    pub fn total_self_ns(&self) -> u64 {
        self.stats.iter().map(|s| s.exclusive.time_ns).sum()
    }

    /// Returns the id of the function, registering it if it is new.
    pub fn intern(&mut self, name: &str, file: &str, line: u32) -> FuncId {
        let key = FuncKey {
            name: name.to_owned(),
            file: file.to_owned(),
        };
        if let Some(&id) = self.index.get(&key) {
            return id;
        }
        let id = self.funcs.len();
        self.funcs.push(FuncInfo {
            key: key.clone(),
            line,
        });
        self.stats.push(FuncStats::default());
        self.index.insert(key, id);
        id
    }

    pub fn depth(&self) -> usize {
        self.stack.len()
    }

    /// Function currently executing (top of the shadow stack).
    pub fn current_func(&self) -> Option<FuncId> {
        self.stack.last().map(|f| f.func)
    }

    /// Records the start of a call. `call_line` is the line in the caller
    /// that made the call (0 if unknown).
    pub fn enter(
        &mut self,
        token: usize,
        func: FuncId,
        call_line: u32,
        now_ns: u64,
        mem: MemSample,
    ) {
        if let Some(parent) = self.stack.last_mut() {
            parent.max_mem = parent.max_mem.max(mem.usage);
        }
        let node = if self.track_paths {
            let parent = self.stack.last().map_or(NO_NODE, |f| f.node);
            self.path_node(parent, func)
        } else {
            NO_NODE
        };
        if let Some(t) = self.timeline.as_mut() {
            t.t0.get_or_insert(now_ns);
        }
        self.stack.push(Frame {
            node,
            token,
            func,
            call_line,
            start_ns: now_ns,
            start_mem: mem.usage,
            start_peak: mem.peak,
            max_mem: mem.usage,
            child: Cost::default(),
        });
    }

    fn path_node(&mut self, parent: u32, func: FuncId) -> u32 {
        if let Some(&n) = self.node_index.get(&(parent, func)) {
            return n;
        }
        if self.nodes.len() >= self.max_nodes && parent != NO_NODE {
            self.paths_truncated = true;
            return parent;
        }
        let n = self.nodes.len() as u32;
        self.nodes.push(PathNode {
            parent,
            func,
            self_ns: 0,
        });
        self.node_index.insert((parent, func), n);
        n
    }

    /// Records the end of the call identified by `token`.
    ///
    /// If frames above it are still open (their `leave` was lost, e.g. a
    /// generator that never resumed), they are closed first. If the token is
    /// not on the stack the event is ignored and counted.
    pub fn leave(&mut self, token: usize, now_ns: u64, mem: MemSample) {
        let Some(pos) = self.stack.iter().rposition(|f| f.token == token) else {
            self.unmatched_leaves += 1;
            return;
        };
        while self.stack.len() > pos {
            self.pop(now_ns, mem);
        }
    }

    /// A fiber switch (PHP 8.1+): `from` stops running and `to` continues.
    ///
    /// Every context keeps its own shadow stack, otherwise frames of different
    /// fibers interleave and calls made after a resume are attributed to the
    /// wrong caller. Time a fiber spent suspended is removed from its open
    /// frames, and the time it ran is charged as child time of the frame that
    /// resumed it (`Fiber::start`/`resume`), so nothing is counted twice.
    pub fn switch_fiber(&mut self, from: usize, to: usize, now_ns: u64) {
        if self.cur == 0 {
            self.cur = from;
        }
        let ran = now_ns.saturating_sub(self.cur_run_start_ns);
        let returning = self.cur_resumer == to;
        let stack = std::mem::take(&mut self.stack);
        if !stack.is_empty() {
            self.parked.insert(
                from,
                Parked {
                    stack,
                    since_ns: now_ns,
                    resumer: self.cur_resumer,
                },
            );
        }
        let resumer = match self.parked.remove(&to) {
            Some(p) => {
                self.stack = p.stack;
                if !returning {
                    // A suspended fiber continues: its open frames did not run meanwhile.
                    // (A resumer that gets control back keeps its frames' wall time: the
                    // fiber's run time is charged to its top frame below instead.)
                    let paused = now_ns.saturating_sub(p.since_ns);
                    for f in &mut self.stack {
                        f.start_ns = f.start_ns.saturating_add(paused);
                    }
                }
                p.resumer
            }
            None => 0,
        };
        if returning {
            if let Some(top) = self.stack.last_mut() {
                top.child.time_ns += ran;
            }
            self.cur_resumer = resumer;
        } else {
            // `to` was started or resumed by `from`.
            self.cur_resumer = from;
        }
        self.cur = to;
        self.cur_run_start_ns = now_ns;
    }

    /// Closes every open frame (end of request, `exit()`, fatal error).
    pub fn finish(&mut self, now_ns: u64, mem: MemSample) {
        while !self.stack.is_empty() {
            self.pop(now_ns, mem);
        }
    }

    fn pop(&mut self, now_ns: u64, mem: MemSample) {
        let Some(frame) = self.stack.pop() else {
            return;
        };
        let mut max_mem = frame.max_mem.max(mem.usage);
        if mem.peak > frame.start_peak {
            // The call raised the process high-water mark: that value was reached inside it.
            max_mem = max_mem.max(mem.peak);
        }
        let inclusive = Cost {
            time_ns: now_ns.saturating_sub(frame.start_ns),
            mem: mem.usage.saturating_sub(frame.start_mem),
        };
        let exclusive = Cost {
            time_ns: inclusive.time_ns.saturating_sub(frame.child.time_ns),
            mem: inclusive.mem.saturating_sub(frame.child.mem),
        };

        if let Some(t) = self.timeline.as_mut() {
            if inclusive.time_ns >= t.min_ns {
                if t.calls.len() < TIMELINE_CANDIDATES {
                    t.calls.push(TimelineCall {
                        start_ns: frame
                            .start_ns
                            .saturating_sub(t.t0.unwrap_or(frame.start_ns)),
                        dur_ns: inclusive.time_ns,
                        depth: self.stack.len() as u32,
                        func: frame.func,
                        call_line: frame.call_line,
                    });
                } else {
                    t.overflow = true;
                }
            }
        }
        let stats = &mut self.stats[frame.func];
        stats.calls += 1;
        stats.exclusive.add(exclusive);
        if frame.node != NO_NODE {
            let n = &mut self.nodes[frame.node as usize];
            n.self_ns = n.self_ns.saturating_add(exclusive.time_ns);
        }
        stats.peak_mem = stats.peak_mem.max(max_mem.saturating_sub(frame.start_mem));

        if let Some(parent) = self.stack.last_mut() {
            parent.max_mem = parent.max_mem.max(max_mem);
            parent.child.add(inclusive);
            let edge = self
                .edges
                .entry((parent.func, frame.func, frame.call_line))
                .or_default();
            edge.calls += 1;
            edge.inclusive.add(inclusive);
        }
    }

    pub fn functions(&self) -> impl Iterator<Item = (FuncId, &FuncInfo, &FuncStats)> {
        self.funcs
            .iter()
            .zip(self.stats.iter())
            .enumerate()
            .map(|(id, (info, stats))| (id, info, stats))
    }

    pub fn func(&self, id: FuncId) -> &FuncInfo {
        &self.funcs[id]
    }

    /// Edges in deterministic order: (caller, callee, call line).
    pub fn edges(&self) -> impl Iterator<Item = (FuncId, FuncId, u32, &Edge)> {
        self.edges.iter().map(|(&(a, b, l), e)| (a, b, l, e))
    }

    /// Exact folded stacks (`a;b;c`, root first) with their self time in ns, one
    /// per distinct call path. Empty unless the collector was built with
    /// [`Collector::with_paths`].
    ///
    /// A stack deeper than [`MAX_STACK_DEPTH`] keeps its innermost frames behind a
    /// `...` marker, and the paths that collapse into the same text are summed.
    /// Without the cap a 20,000-deep recursion costs quadratic time and hundreds
    /// of megabytes.
    pub fn folded(&self) -> Vec<(String, u64)> {
        let mut out: Vec<(String, u64)> = Vec::with_capacity(self.nodes.len());
        let mut merged: HashMap<String, usize> = HashMap::new();
        for n in self.nodes.iter().filter(|n| n.self_ns > 0) {
            let mut names: Vec<&str> = Vec::new();
            let mut cur = Some(n);
            let mut cut = false;
            while let Some(x) = cur {
                if names.len() == MAX_STACK_DEPTH {
                    cut = true;
                    break;
                }
                names.push(self.funcs[x.func].key.name.as_str());
                cur = (x.parent != NO_NODE).then(|| &self.nodes[x.parent as usize]);
            }
            if cut {
                names.push("...");
            }
            names.reverse();
            let stack = names.join(";");
            if cut {
                match merged.get(&stack) {
                    Some(&i) => out[i].1 = out[i].1.saturating_add(n.self_ns),
                    None => {
                        merged.insert(stack.clone(), out.len());
                        out.push((stack, n.self_ns));
                    }
                }
            } else {
                out.push((stack, n.self_ns));
            }
        }
        out
    }

    pub fn stats(&self, id: FuncId) -> &FuncStats {
        &self.stats[id]
    }

    pub fn is_empty(&self) -> bool {
        self.funcs.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(usage: i64) -> MemSample {
        MemSample::new(usage, usage)
    }

    fn c() -> Collector {
        Collector::new()
    }

    #[test]
    fn timeline_keeps_long_calls_in_order_with_their_ancestors() {
        let mut c = Collector::new().with_timeline(1_000);
        let a = c.intern("{main}", "m.php", 1);
        let b = c.intern("Svc::slow", "s.php", 5);
        let f = c.intern("Svc::fast", "s.php", 9);
        c.enter(1, a, 0, 0, m(0));
        c.enter(2, f, 3, 100, m(0));
        c.leave(2, 600, m(0)); // 500 ns: below the minimum
        c.enter(3, b, 4, 1_000, m(0));
        c.enter(4, f, 7, 2_000, m(0));
        c.leave(4, 5_000, m(0)); // 3000 ns
        c.leave(3, 9_000, m(0)); // 8000 ns
        c.finish(10_000, m(0));
        let (calls, cut) = c.timeline(100).unwrap();
        assert!(!cut);
        let got: Vec<_> = calls
            .iter()
            .map(|x| (x.start_ns, x.dur_ns, x.depth, x.func))
            .collect();
        assert_eq!(
            got,
            vec![
                (0, 10_000, 0, a),
                (1_000, 8_000, 1, b),
                (2_000, 3_000, 2, f)
            ]
        );
        assert_eq!(calls[2].call_line, 7);
        // The cap drops the shortest first and says so.
        let (top, cut) = c.timeline(2).unwrap();
        assert!(cut);
        assert_eq!(top.iter().map(|x| x.func).collect::<Vec<_>>(), vec![a, b]);
        assert!(Collector::new().timeline(10).is_none());
    }

    #[test]
    fn exclusive_time_excludes_callees() {
        let mut c = c();
        let main = c.intern("{main}", "a.php", 0);
        let foo = c.intern("foo", "a.php", 3);
        let bar = c.intern("bar", "a.php", 7);

        c.enter(1, main, 0, 0, m(1000));
        c.enter(2, foo, 10, 10, m(1000));
        c.enter(3, bar, 4, 20, m(1000));
        c.leave(3, 50, m(1000)); // bar: 30ns
        c.leave(2, 70, m(1000)); // foo: 60ns incl, 30ns excl
        c.leave(1, 100, m(1000)); // main: 100ns incl, 40ns excl

        assert_eq!(c.stats(bar).exclusive.time_ns, 30);
        assert_eq!(c.stats(foo).exclusive.time_ns, 30);
        assert_eq!(c.stats(main).exclusive.time_ns, 40);
        // Sum of exclusive times == total wall time.
        let total: u64 = c.functions().map(|(_, _, s)| s.exclusive.time_ns).sum();
        assert_eq!(total, 100);
    }

    #[test]
    fn fiber_switches_keep_separate_stacks_and_exclude_suspended_time() {
        let mut c = c();
        let (main, start, task, suspend, resume) = (
            c.intern("{main}", "a.php", 0),
            c.intern("Fiber::start", "", 0),
            c.intern("task", "a.php", 2),
            c.intern("Fiber::suspend", "", 0),
            c.intern("Fiber::resume", "", 0),
        );
        let (ctx_main, ctx_a) = (0x10, 0x20);
        c.enter(1, main, 0, 0, m(0));
        c.enter(2, start, 3, 5, m(0));
        c.switch_fiber(ctx_main, ctx_a, 10); // main -> fiber A
        c.enter(3, task, 0, 10, m(0));
        c.enter(4, suspend, 4, 20, m(0));
        c.switch_fiber(ctx_a, ctx_main, 30); // A suspends
        c.leave(2, 40, m(0)); // Fiber::start returns in main
        c.enter(5, resume, 6, 50, m(0));
        c.switch_fiber(ctx_main, ctx_a, 60); // main -> fiber A
        c.leave(4, 70, m(0)); // suspend returns inside A
        c.leave(3, 80, m(0)); // task ends: it is still a child of nothing in main
        c.switch_fiber(ctx_a, ctx_main, 85); // A finishes
        c.leave(5, 90, m(0));
        c.leave(1, 100, m(0));

        assert_eq!(c.unmatched_leaves, 0);
        // task ran 10..30 and 60..80; suspend 20..30 and 60..70.
        assert_eq!(c.stats(suspend).exclusive.time_ns, 20);
        assert_eq!(c.stats(task).exclusive.time_ns, 20);
        // Fiber::start: 5..40 minus the 20ns the fiber ran; resume: 50..90 minus 25.
        assert_eq!(c.stats(start).exclusive.time_ns, 15);
        assert_eq!(c.stats(resume).exclusive.time_ns, 15);
        assert_eq!(c.stats(main).exclusive.time_ns, 25);
        // suspend stays a child of task even though it ended after a resume.
        assert!(c
            .edges()
            .any(|(a, b, _, e)| a == task && b == suspend && e.calls == 1));
        assert!(!c.edges().any(|(a, b, _, _)| a == resume && b == suspend));
    }

    #[test]
    fn folded_stacks_are_exact_per_call_path() {
        // main(0..100) -> a(10..60) -> b(20..40); main -> b(70..80)
        let mut c = Collector::with_paths(usize::MAX);
        let main = c.intern("{main}", "/x.php", 0);
        let a = c.intern("a", "/x.php", 1);
        let b = c.intern("b", "/x.php", 2);
        c.enter(1, main, 0, 0, m(0));
        c.enter(2, a, 1, 10, m(0));
        c.enter(3, b, 2, 20, m(0));
        c.leave(3, 40, m(0));
        c.leave(2, 60, m(0));
        c.enter(4, b, 3, 70, m(0));
        c.leave(4, 80, m(0));
        c.leave(1, 100, m(0));
        let mut f = c.folded();
        f.sort();
        assert_eq!(
            f,
            vec![
                ("{main}".to_owned(), 40),
                ("{main};a".to_owned(), 30),
                ("{main};a;b".to_owned(), 20),
                ("{main};b".to_owned(), 10),
            ]
        );
        // the folded self times add up to the exclusive times of the call graph
        let total: u64 = f.iter().map(|(_, ns)| ns).sum();
        let by_func: u64 = c.functions().map(|(_, _, s)| s.exclusive.time_ns).sum();
        assert_eq!(total, by_func);
        // without path tracking nothing is recorded
        let mut plain = Collector::new();
        let id = plain.intern("x", "/x.php", 1);
        plain.enter(1, id, 0, 0, m(0));
        plain.leave(1, 5, m(0));
        assert!(plain.folded().is_empty());
    }

    #[test]
    fn folded_stacks_follow_fibers() {
        let mut c = Collector::with_paths(usize::MAX);
        let (main, start, task) = (
            c.intern("{main}", "a.php", 0),
            c.intern("Fiber::start", "", 0),
            c.intern("task", "a.php", 2),
        );
        c.enter(1, main, 0, 0, m(0));
        c.enter(2, start, 1, 5, m(0));
        c.switch_fiber(0x10, 0x20, 10);
        c.enter(3, task, 0, 10, m(0));
        c.leave(3, 30, m(0));
        c.switch_fiber(0x20, 0x10, 30);
        c.leave(2, 40, m(0));
        c.leave(1, 100, m(0));
        let f = c.folded();
        // the fiber's frames are a root stack of their own, not a child of main
        assert!(f.iter().any(|(s, ns)| s == "task" && *ns == 20));
        assert!(f.iter().any(|(s, _)| s == "{main};Fiber::start"));
    }

    #[test]
    fn edges_aggregate_by_call_site() {
        let mut c = c();
        let main = c.intern("{main}", "a.php", 0);
        let foo = c.intern("foo", "a.php", 3);
        c.enter(1, main, 0, 0, m(0));
        for (i, line) in [10u32, 10, 11].iter().enumerate() {
            let t = 1 + i * 10;
            c.enter(100 + i, foo, *line, t as u64, m(0));
            c.leave(100 + i, t as u64 + 5, m(0));
        }
        c.leave(1, 100, m(0));

        let edges: Vec<_> = c.edges().map(|(a, b, l, e)| (a, b, l, e.calls)).collect();
        assert_eq!(edges, vec![(main, foo, 10, 2), (main, foo, 11, 1)]);
        assert_eq!(c.stats(foo).calls, 3);
        assert_eq!(c.stats(foo).exclusive.time_ns, 15);
    }

    #[test]
    fn recursion_counts_every_call() {
        let mut c = c();
        let f = c.intern("fact", "a.php", 1);
        c.enter(1, f, 0, 0, m(0));
        c.enter(2, f, 2, 10, m(0));
        c.enter(3, f, 2, 20, m(0));
        c.leave(3, 30, m(0));
        c.leave(2, 40, m(0));
        c.leave(1, 50, m(0));
        assert_eq!(c.stats(f).calls, 3);
        // Exclusive times: 10 + 10 + 10 + ... = total 50 (no double counting).
        assert_eq!(c.stats(f).exclusive.time_ns, 50);
        let e: Vec<_> = c.edges().collect();
        assert_eq!(e.len(), 1);
        assert_eq!(e[0].3.calls, 2);
    }

    #[test]
    fn memory_is_signed_and_exclusive_subtracts_children() {
        let mut c = c();
        let main = c.intern("{main}", "a.php", 0);
        let alloc = c.intern("alloc", "a.php", 1);
        let free = c.intern("free", "a.php", 2);
        c.enter(1, main, 0, 0, m(100));
        c.enter(2, alloc, 1, 0, m(100));
        c.leave(2, 1, m(600)); // +500
        c.enter(3, free, 2, 1, m(600));
        c.leave(3, 2, m(200)); // -400
        c.leave(1, 3, m(300)); // main net +200: self = 200 - 500 + 400 = 100
        assert_eq!(c.stats(alloc).exclusive.mem, 500);
        assert_eq!(c.stats(free).exclusive.mem, -400);
        assert_eq!(c.stats(main).exclusive.mem, 100);
    }

    #[test]
    fn finish_closes_open_frames() {
        let mut c = c();
        let main = c.intern("{main}", "a.php", 0);
        let foo = c.intern("foo", "a.php", 1);
        c.enter(1, main, 0, 0, m(0));
        c.enter(2, foo, 5, 10, m(0));
        c.finish(100, m(0)); // as after exit()
        assert_eq!(c.depth(), 0);
        assert_eq!(c.stats(foo).exclusive.time_ns, 90);
        assert_eq!(c.stats(main).exclusive.time_ns, 10);
    }

    #[test]
    fn leave_resynchronises_when_inner_leave_was_lost() {
        let mut c = c();
        let main = c.intern("{main}", "a.php", 0);
        let gen = c.intern("gen", "a.php", 1);
        c.enter(1, main, 0, 0, m(0));
        c.enter(2, gen, 5, 10, m(0));
        c.leave(1, 100, m(0)); // inner leave never came
        assert_eq!(c.depth(), 0);
        assert_eq!(c.stats(gen).calls, 1);
        assert_eq!(c.stats(main).calls, 1);
    }

    #[test]
    fn unknown_leave_is_ignored() {
        let mut c = c();
        let main = c.intern("{main}", "a.php", 0);
        c.enter(1, main, 0, 0, m(0));
        c.leave(99, 10, m(0));
        assert_eq!(c.depth(), 1);
        assert_eq!(c.unmatched_leaves, 1);
    }

    #[test]
    fn time_going_backwards_does_not_underflow() {
        let mut c = c();
        let f = c.intern("f", "a.php", 1);
        c.enter(1, f, 0, 100, m(0));
        c.leave(1, 50, m(0));
        assert_eq!(c.stats(f).exclusive.time_ns, 0);
    }

    #[test]
    fn same_name_in_different_files_is_distinct() {
        let mut c = c();
        let a = c.intern("run", "a.php", 1);
        let b = c.intern("run", "b.php", 1);
        let a2 = c.intern("run", "a.php", 1);
        assert_ne!(a, b);
        assert_eq!(a, a2);
    }

    #[test]
    fn peak_sees_spikes_inside_callees() {
        let mut c = c();
        let main = c.intern("{main}", "a.php", 0);
        let work = c.intern("work", "a.php", 1);
        let spike = c.intern("range", "", 0);
        c.enter(1, main, 0, 0, m(1000));
        c.enter(2, work, 1, 1, m(1000));
        c.enter(3, spike, 2, 2, m(1000));
        c.leave(3, 3, m(9000)); // callee ends with 8000 more
        c.enter(4, spike, 3, 4, m(9000));
        c.leave(4, 5, m(1500)); // memory released again
        c.leave(2, 6, m(1200));
        c.leave(1, 7, m(1200));
        assert_eq!(c.stats(spike).peak_mem, 8000);
        assert_eq!(c.stats(work).peak_mem, 8000); // spike visible to the caller
        assert_eq!(c.stats(main).peak_mem, 8000);
        assert_eq!(c.stats(work).exclusive.mem, 200 - (8000 + (1500 - 9000)));
    }

    #[test]
    fn peak_uses_raised_high_water_mark() {
        let mut c = c();
        let f = c.intern("f", "a.php", 1);
        // Allocated 5000 and freed it again inside f, which raised the process peak.
        c.enter(1, f, 0, 0, MemSample::new(1000, 1000));
        c.leave(1, 1, MemSample::new(1000, 6000));
        assert_eq!(c.stats(f).peak_mem, 5000);
        // An earlier, higher peak says nothing about this call.
        let g = c.intern("g", "a.php", 2);
        c.enter(2, g, 0, 2, MemSample::new(1000, 6000));
        c.leave(2, 3, MemSample::new(1100, 6000));
        assert_eq!(c.stats(g).peak_mem, 100);
    }

    #[test]
    fn peak_is_never_negative() {
        let mut c = c();
        let f = c.intern("f", "a.php", 1);
        c.enter(1, f, 0, 0, m(5000));
        c.leave(1, 1, m(100)); // freed more than it allocated
        assert_eq!(c.stats(f).peak_mem, 0);
        assert!(c.stats(f).exclusive.mem < 0);
    }

    #[test]
    fn peak_is_max_over_calls() {
        let mut c = c();
        let f = c.intern("f", "a.php", 1);
        for (i, grow) in [100i64, 900, 300].iter().enumerate() {
            c.enter(i + 1, f, 0, 0, m(1000));
            c.leave(i + 1, 1, m(1000 + grow));
        }
        assert_eq!(c.stats(f).peak_mem, 900);
    }
}

#[cfg(test)]
mod cap_tests {
    use super::*;

    #[test]
    fn path_cap_folds_new_paths_into_the_parent_and_keeps_total_time() {
        let mut c = Collector::with_paths(2);
        let a = c.intern("a", "f.php", 1);
        let b = c.intern("b", "f.php", 2);
        let d = c.intern("d", "f.php", 3);
        let m = MemSample::default();
        c.enter(1, a, 0, 0, m);
        c.enter(2, b, 0, 10, m);
        c.enter(3, d, 0, 20, m); // third node: over the cap, folded into b
        c.leave(3, 30, m);
        c.leave(2, 40, m);
        c.leave(1, 50, m);
        assert!(c.paths_truncated());
        let f = c.folded();
        assert!(f.iter().all(|(s, _)| !s.contains('d')));
        assert_eq!(f.iter().map(|(_, n)| n).sum::<u64>(), 50);
        assert_eq!(c.total_self_ns(), 50);
    }
}

#[cfg(test)]
mod depth_tests {
    use super::*;

    #[test]
    fn deep_recursion_is_capped_and_keeps_total_time() {
        let mut c = Collector::with_paths(usize::MAX);
        let f = c.intern("f", "a.php", 1);
        let m = MemSample::default();
        let depth = MAX_STACK_DEPTH * 4;
        for i in 0..depth {
            c.enter(i + 1, f, 0, i as u64 * 10, m);
        }
        for i in (0..depth).rev() {
            c.leave(i + 1, (depth as u64 * 10) + (depth - i) as u64 * 10, m);
        }
        let folded = c.folded();
        // Every stack is at most the cap plus the marker, and the deep ones are summed.
        assert!(folded
            .iter()
            .all(|(s, _)| s.split(';').count() <= MAX_STACK_DEPTH + 1));
        assert!(folded.iter().any(|(s, _)| s.starts_with("...;")));
        assert_eq!(
            folded.iter().map(|(_, n)| n).sum::<u64>(),
            c.total_self_ns()
        );
    }
}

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
}

struct Frame {
    /// Opaque token identifying the PHP frame (e.g. the execute_data address),
    /// used to re-synchronise when enter/leave events are unbalanced.
    token: usize,
    func: FuncId,
    call_line: u32,
    start_ns: u64,
    start_mem: i64,
    child: Cost,
}

#[derive(Default)]
pub struct Collector {
    funcs: Vec<FuncInfo>,
    index: HashMap<FuncKey, FuncId>,
    stats: Vec<FuncStats>,
    edges: BTreeMap<(FuncId, FuncId, u32), Edge>,
    stack: Vec<Frame>,
    /// Number of `leave` events that did not match any open frame.
    pub unmatched_leaves: u64,
}

impl Collector {
    pub fn new() -> Self {
        Self::default()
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
    pub fn enter(&mut self, token: usize, func: FuncId, call_line: u32, now_ns: u64, mem: i64) {
        self.stack.push(Frame {
            token,
            func,
            call_line,
            start_ns: now_ns,
            start_mem: mem,
            child: Cost::default(),
        });
    }

    /// Records the end of the call identified by `token`.
    ///
    /// If frames above it are still open (their `leave` was lost, e.g. a
    /// generator that never resumed), they are closed first. If the token is
    /// not on the stack the event is ignored and counted.
    pub fn leave(&mut self, token: usize, now_ns: u64, mem: i64) {
        let Some(pos) = self.stack.iter().rposition(|f| f.token == token) else {
            self.unmatched_leaves += 1;
            return;
        };
        while self.stack.len() > pos {
            self.pop(now_ns, mem);
        }
    }

    /// Closes every open frame (end of request, `exit()`, fatal error).
    pub fn finish(&mut self, now_ns: u64, mem: i64) {
        while !self.stack.is_empty() {
            self.pop(now_ns, mem);
        }
    }

    fn pop(&mut self, now_ns: u64, mem: i64) {
        let Some(frame) = self.stack.pop() else {
            return;
        };
        let inclusive = Cost {
            time_ns: now_ns.saturating_sub(frame.start_ns),
            mem: mem.saturating_sub(frame.start_mem),
        };
        let exclusive = Cost {
            time_ns: inclusive.time_ns.saturating_sub(frame.child.time_ns),
            mem: inclusive.mem.saturating_sub(frame.child.mem),
        };

        let stats = &mut self.stats[frame.func];
        stats.calls += 1;
        stats.exclusive.add(exclusive);

        if let Some(parent) = self.stack.last_mut() {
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

    fn c() -> Collector {
        Collector::new()
    }

    #[test]
    fn exclusive_time_excludes_callees() {
        let mut c = c();
        let main = c.intern("{main}", "a.php", 0);
        let foo = c.intern("foo", "a.php", 3);
        let bar = c.intern("bar", "a.php", 7);

        c.enter(1, main, 0, 0, 1000);
        c.enter(2, foo, 10, 10, 1000);
        c.enter(3, bar, 4, 20, 1000);
        c.leave(3, 50, 1000); // bar: 30ns
        c.leave(2, 70, 1000); // foo: 60ns incl, 30ns excl
        c.leave(1, 100, 1000); // main: 100ns incl, 40ns excl

        assert_eq!(c.stats(bar).exclusive.time_ns, 30);
        assert_eq!(c.stats(foo).exclusive.time_ns, 30);
        assert_eq!(c.stats(main).exclusive.time_ns, 40);
        // Sum of exclusive times == total wall time.
        let total: u64 = c.functions().map(|(_, _, s)| s.exclusive.time_ns).sum();
        assert_eq!(total, 100);
    }

    #[test]
    fn edges_aggregate_by_call_site() {
        let mut c = c();
        let main = c.intern("{main}", "a.php", 0);
        let foo = c.intern("foo", "a.php", 3);
        c.enter(1, main, 0, 0, 0);
        for (i, line) in [10u32, 10, 11].iter().enumerate() {
            let t = 1 + i * 10;
            c.enter(100 + i, foo, *line, t as u64, 0);
            c.leave(100 + i, t as u64 + 5, 0);
        }
        c.leave(1, 100, 0);

        let edges: Vec<_> = c.edges().map(|(a, b, l, e)| (a, b, l, e.calls)).collect();
        assert_eq!(edges, vec![(main, foo, 10, 2), (main, foo, 11, 1)]);
        assert_eq!(c.stats(foo).calls, 3);
        assert_eq!(c.stats(foo).exclusive.time_ns, 15);
    }

    #[test]
    fn recursion_counts_every_call() {
        let mut c = c();
        let f = c.intern("fact", "a.php", 1);
        c.enter(1, f, 0, 0, 0);
        c.enter(2, f, 2, 10, 0);
        c.enter(3, f, 2, 20, 0);
        c.leave(3, 30, 0);
        c.leave(2, 40, 0);
        c.leave(1, 50, 0);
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
        c.enter(1, main, 0, 0, 100);
        c.enter(2, alloc, 1, 0, 100);
        c.leave(2, 1, 600); // +500
        c.enter(3, free, 2, 1, 600);
        c.leave(3, 2, 200); // -400
        c.leave(1, 3, 300); // main net +200: self = 200 - 500 + 400 = 100
        assert_eq!(c.stats(alloc).exclusive.mem, 500);
        assert_eq!(c.stats(free).exclusive.mem, -400);
        assert_eq!(c.stats(main).exclusive.mem, 100);
    }

    #[test]
    fn finish_closes_open_frames() {
        let mut c = c();
        let main = c.intern("{main}", "a.php", 0);
        let foo = c.intern("foo", "a.php", 1);
        c.enter(1, main, 0, 0, 0);
        c.enter(2, foo, 5, 10, 0);
        c.finish(100, 0); // as after exit()
        assert_eq!(c.depth(), 0);
        assert_eq!(c.stats(foo).exclusive.time_ns, 90);
        assert_eq!(c.stats(main).exclusive.time_ns, 10);
    }

    #[test]
    fn leave_resynchronises_when_inner_leave_was_lost() {
        let mut c = c();
        let main = c.intern("{main}", "a.php", 0);
        let gen = c.intern("gen", "a.php", 1);
        c.enter(1, main, 0, 0, 0);
        c.enter(2, gen, 5, 10, 0);
        c.leave(1, 100, 0); // inner leave never came
        assert_eq!(c.depth(), 0);
        assert_eq!(c.stats(gen).calls, 1);
        assert_eq!(c.stats(main).calls, 1);
    }

    #[test]
    fn unknown_leave_is_ignored() {
        let mut c = c();
        let main = c.intern("{main}", "a.php", 0);
        c.enter(1, main, 0, 0, 0);
        c.leave(99, 10, 0);
        assert_eq!(c.depth(), 1);
        assert_eq!(c.unmatched_leaves, 1);
    }

    #[test]
    fn time_going_backwards_does_not_underflow() {
        let mut c = c();
        let f = c.intern("f", "a.php", 1);
        c.enter(1, f, 0, 100, 0);
        c.leave(1, 50, 0);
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
}

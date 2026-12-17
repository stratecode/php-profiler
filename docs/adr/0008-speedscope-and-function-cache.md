# ADR 0008: speedscope export, per-function cache, pre-generated bindings

- Status: accepted; the speedscope export part was removed again before 0.1.1 (its stacks were an estimate, see ROADMAP). The function cache and pre-generated bindings stay.
- Date: 2026-12-17

## Context

Phase 4 needs flame graphs, a measured and lower overhead, and a way to run on
the company's Alpine images, which have no compiler and no libclang.

## Decision

- **speedscope:** write a `sampled` profile. The collector stores a call graph
  (time per caller, callee, call line), not a timeline, so stacks are rebuilt
  top-down: a function's self time is divided between its callers in proportion
  to the inclusive time of each incoming edge. Back edges (recursion, mutual
  recursion) are removed first so each function's shares add up to exactly one
  and the total weight equals the total self time. This is exact when a function
  has one caller path and an estimate otherwise. A phpt test found the first
  version of this (recursive edges counted in the divisor) losing 15% of the weight.
  It is opt-in (`php_profiler.speedscope`) because the file is extra work and size.
- **Function cache:** per request, `zend_function` address maps to the interned
  function id plus its SQL/I/O classification. Entries are validated against the
  name pointer, scope, file and line, because the engine can reuse the address of
  a freed closure. This removed per-call string allocation, the main cost
  (overhead on `calls.php` from about x4 to about x2 on the light workload).
  Using a hash map for call edges was tried and gave no gain, so edges stay a `BTreeMap`.
- **Bindings:** `build.rs` accepts `PHP_PROFILER_BINDINGS` and `PHP_PROFILER_VERNUM`
  to skip bindgen. `bench/build-musl.sh` generates bindings from the target
  image's headers on a host with libclang and compiles inside `rust:alpine`.
  Bindings depend on the PHP version and architecture, not on the libc, and the
  resulting module was verified to load and profile in `stratecode/php` 7.4, 8.3 and 8.4.

## Consequences

- Flame graphs are an approximation where one function has several callers; the
  cachegrind file remains the exact source.
- Release binaries for musl can reuse the same recipe (not wired into the
  release workflow yet; see the roadmap).
- The cache holds one entry per distinct function per request (bounded by the
  number of functions the request touches).

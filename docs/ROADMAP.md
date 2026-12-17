# Roadmap

Each phase ends with a tagged pre-release and must pass CI on the full PHP
matrix (7.4 to 8.4, NTS, CLI). A phase is done only when its acceptance
criteria are verified by automated tests.

## Phase 0: Foundations (done in 0.1.0-dev)

- [x] Repository layout, documentation, contribution rules
- [x] Rust crate with bindgen-generated Zend bindings and per-version `cfg` flags
- [x] Thin C shim + `config.m4` so the standard `phpize && ./configure && make` flow (used by PIE) builds the Rust core
- [x] Module loads and reports its version in `phpinfo()`
- [x] `composer.json` for PIE
- [x] CI building and testing on PHP 7.4 to 8.4

## Phase 1: Call tree profiler

Goal: a correct call tree with wall time and memory, exported as cachegrind.

- Version-specific hook layer behind one Rust trait:
  - PHP 8.0+: Zend Observer API (`zend_observer_fcall_register`)
  - PHP 7.4: `zend_execute_ex` / `zend_execute_internal` overrides
- Per-call data: function name (class::method), file, line, inclusive and
  exclusive wall time (monotonic clock), memory delta, peak memory
- Aggregation by call path (caller -> callee) to bound memory usage
- INI settings: `php_profiler.enable`, `php_profiler.output_dir`,
  `php_profiler.trigger` (always / env var / cookie / query param)
- Exporter: cachegrind format, one file per request
- Handling of exceptions, generators and `exit()` so the tree never corrupts

Acceptance: phpt fixtures with known call trees produce the expected
cachegrind output on every PHP version; file opens in QCachegrind.

## Phase 2: SQL through PDO

Goal: see every query in context.

- Wrap `PDO::query`, `PDO::exec`, `PDO::prepare` and `PDOStatement::execute`
- Record SQL text, bound parameters (optionally redacted), duration, row count,
  driver, and the call-tree node that triggered it
- N+1 detection: same normalized query executed repeatedly from the same call site
- Export: SQL as call-tree nodes in cachegrind plus a JSON summary per request

Acceptance: phpt tests against SQLite (no external services) covering
prepared and unprepared statements, errors and N+1 detection.

## Phase 3: Memory and I/O

Goal: find memory holes and disk-heavy code.

- Per-function memory deltas and peaks (already collected) surfaced as their own metric
- GC runs, collected cycles and time spent in GC
- Cross-request memory growth per FPM worker (leak detection)
- File/stream I/O: wrap `fopen`, `fread`, `fwrite`, `file_get_contents`,
  `file_put_contents`, `include`/`require` and stream operations; record time and bytes

Acceptance: fixtures with deliberate leaks and I/O patterns are detected and
reported on every PHP version.

## Phase 4: Overhead, flame graphs and distribution

Goal: trustworthy, installable releases.

- Benchmarks: baseline vs php_profiler vs Xdebug vs SPX on synthetic scripts
  and a real framework app; overhead tracked in CI to catch regressions
- speedscope exporter (flame graphs)
- Release pipeline: prebuilt binaries for the full matrix
  (PHP x NTS/ZTS x x86_64/arm64 x glibc/musl x Linux/macOS) attached to GitHub
  releases with PIE naming; package published on Packagist

Acceptance: documented overhead numbers; `pie install stratecode/php-profiler`
works on a clean container without Rust installed.

## Later (not scheduled)

- ZTS support
- Fibers / coroutines (Swoole, ReactPHP, AMPHP) aware call trees
- FPM pool-level views (per-worker aggregation)
- Sampling mode for low-overhead production profiling
- mysqli and other database drivers
- Custom web UI (separate repository)

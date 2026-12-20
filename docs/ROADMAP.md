# Roadmap

Each phase ends with a tagged pre-release and must pass CI on the full PHP
matrix (7.4 to 8.4, NTS and ZTS, CLI). A phase is done only when its acceptance
criteria are verified by automated tests.

## Phase 0: Foundations (done in 0.1.0-dev)

- [x] Repository layout, documentation, contribution rules
- [x] Rust crate with bindgen-generated Zend bindings and per-version `cfg` flags
- [x] Thin C shim + `config.m4` so the standard `phpize && ./configure && make` flow (used by PIE) builds the Rust core
- [x] Module loads and reports its version in `phpinfo()`
- [x] `composer.json` for PIE
- [x] CI building and testing on PHP 7.4 to 8.4

## Phase 1: Call tree profiler (done)

Goal: a correct call tree with wall time and memory, exported as cachegrind.

- [x] Version-specific hook layer:
  - PHP 8.0+: Zend Observer API
  - PHP 7.4: `zend_execute_ex` override; `zend_execute_internal` override on 7.4, 8.0 and 8.1
- [x] Per-call data: function name (`Class::method`), file, declaration line, call-site line, inclusive and exclusive wall time (monotonic clock), memory delta
- [x] Aggregation by call path edge (caller, callee, call line) to bound memory usage
- [x] INI settings: `php_profiler.enable` (system), `php_profiler.output_dir`, `php_profiler.trigger` (comma list of `always`, `env`, `cookie`, `query`), `php_profiler.trigger_value`
- [x] Exporter: cachegrind format, one file per request
- [x] Exceptions, generators, recursion and `exit()` keep the tree consistent
- [x] Validated with an independent cachegrind parser (gprof2dot) and unit + phpt tests on 7.4 to 8.4

Scope changes decided while implementing (see ADR 0004 and 0005):

- Includes/requires are not recorded as frames on any version (the Observer API does not report them); hooking `zend_include_or_eval` moves to phase 3, together with I/O.
- Triggers `cookie` and `query` were first deferred on the assumption that request globals are not available at RINIT. They are: `SG(request_info).cookie_data` and `query_string` hold the raw values at RINIT. Implemented after 0.1.1 (phpt 021).
- Peak memory per function moves to phase 3 (phase 1 records net memory change).

## Phase 2: SQL through PDO (done)

Goal: see every query in context.

- [x] Capture `PDO::query`, `PDO::exec`, `PDO::prepare` and `PDOStatement::execute` (any driver, any ORM)
- [x] Record normalised SQL, duration, error flag, the function and line that made the call; `execute()` is mapped to its `prepare()` SQL
- [x] Rows affected for `exec()`
- [x] Repeated-query detection: the same query from the same call site at least N times (`php_profiler.sql_repeat_threshold`, default 5), the signature of an N+1
- [x] Export: SQL calls as child nodes of the PDO method in cachegrind, plus `sql.<script>.<pid>.<seq>.json`
- [x] Literals redacted by default; bound parameter values are never captured
- [x] phpt tests against SQLite (no external services) on 7.4 to 8.4

Scope decisions (ADR 0006):

- Bound parameter values are not captured at all (safest default). Capturing them under an explicit opt-in is a later item.
- Row counts for `query()`/`execute()` need `PDOStatement::rowCount()`, which would mean calling PHP from inside a hook; only `exec()` reports rows for now.
- Prepared statements created through other paths (e.g. `PDO::connect()` subclasses overriding `prepare` natively) are reported as `<unknown statement>` on `execute()` if their `prepare()` was not observed.

## Phase 3: Memory and I/O

Goal: find memory holes and disk-heavy code.

- [x] Per-function memory peaks (phase 1 records the net change) as their own metric
- [x] Includes/requires as `compile: PATH` frames through `zend_compile_file`
  (scope change: executing an included file is not a frame, `eval` is not recorded; see ADR 0007)
- [x] GC runs, collected cycles and time spent in GC
- [x] Cross-request memory growth per worker process (RSS trend, leak hint)
- [x] File/stream I/O: `file_get_contents`, `file_put_contents`, `fopen`, `fread`,
  `fwrite` and related functions; time, bytes and paths

Acceptance: fixtures with deliberate leaks and I/O patterns are detected and
reported on every PHP version.

## Phase 4: Overhead, flame graphs and distribution

Goal: trustworthy, installable releases.

- [x] Benchmarks: baseline vs php_profiler vs Xdebug on synthetic scripts, on the
  `stratecode/php` images ([BENCHMARKS](BENCHMARKS.md)); overhead guard in CI.
  Still open: a real framework app, SPX/Blackfire comparison
- [x] Per-function name cache (overhead of call-heavy code roughly halved)
- [x] ~~speedscope exporter~~ removed before the first usable release (0.1.1): its stacks were reconstructed from the call graph (an estimate). Exact folded stacks (call-path trie) are the replacement, see "Later"
- [x] Build for Alpine/musl (`bench/build-musl.sh`, bindings can be pre-generated)
- [ ] Release pipeline (glibc and musl on x86_64/arm64, macOS arm64 are wired; ZTS, Intel macOS and the first real tag are open): prebuilt binaries for the full matrix
  (PHP x NTS/ZTS x x86_64/arm64 x glibc/musl x Linux/macOS) attached to GitHub
  releases with PIE naming; package published on Packagist

Acceptance: documented overhead numbers; `pie install stratecode/php-profiler`
works on a clean container without Rust installed.

## Later (not scheduled)

- [x] Exact folded stacks (call-path trie) streamed over UDP, TCP or file to a collector, with the HTTP request context ([INGEST.md](INGEST.md), ADR 0009)
- [x] Automatic route template for Laravel; Symfony via a documented listener (automatic detection for Symfony FrameworkBundle, Slim and others still open)
- [x] Opt-in `timeline` stream message: ordered calls with depth and duration (flame chart in the portal)
- [x] `symbols` stream message (declaration file and line per function) and real request path under PHP-FPM (was the script name)
- ZTS: builds and profiles correctly on a single-threaded CLI (checked on `php:8.3-zts`, in the CI matrix); still untested with several request threads at once (FrankenPHP, Apache worker, `parallel`) and not in the release matrix yet
- Fibers: one shadow stack per fiber (PHP 8.1+, phpt 022); Swoole/ReactPHP/AMPHP event loops are untested
- FPM pool-level views (per-worker aggregation)
- Sampling mode for low-overhead production profiling
- mysqli and other database drivers
- Custom web UI (separate repository)

# Architecture

## Overview

```
            PHP process (CLI or FPM worker)
 ┌───────────────────────────────────────────────────────────┐
 │ Zend Engine                                               │
 │   │ module lifecycle (MINIT/RINIT/RSHUTDOWN/MSHUTDOWN)     │
 │   ▼                                                       │
 │ ext/php_profiler.c  (thin C shim: module entry only)      │
 │   │ extern "C" calls                                      │
 │   ▼                                                       │
 │ Rust core (src/)                                          │
 │   hooks/      version-specific instrumentation            │
 │   collector/  per-request call tree, SQL, memory, I/O     │
 │   export/     cachegrind, JSON                │
 │   ffi/        bindgen bindings (unsafe, internal)         │
 └───────────────────────────────────────────────────────────┘
                      │ files per request
                      ▼
      QCachegrind / Webgrind / future UI
```

## Source layout

| Path | Purpose |
|---|---|
| `src/lib.rs` | `extern "C"` lifecycle entry points called by the shim |
| `src/ffi/` | bindgen bindings (`wrapper.h` lists the headers). The only place raw Zend types live |
| `src/hooks/` | `observer.rs` (8.0+), `execute.rs` (`zend_execute_ex` on 7.x, `zend_execute_internal` where needed), shared enter/leave logic in `mod.rs` |
| `src/collector.rs` | call-tree aggregation. Pure Rust, no Zend types |
| `src/profiler.rs` | per-request state and profile writing |
| `src/export/` | output writers (`cachegrind.rs`) |
| `src/config.rs` | interpretation of INI strings |
| `ext/` | C shim and header |
| `build.rs` | runs `php-config`, generates bindings, emits `cfg` flags |
| `config.m4`, `Makefile.frag` | phpize integration: `make` runs `cargo build`, then links |
| `tests/phpt/` | PHP-level tests run by `make test` (run-tests.php) |

## Build pipeline

1. `phpize` + `./configure` (what PIE runs) locate `cargo` and the target PHP.
2. `make` runs `cargo build --release --lib` with `PHP_CONFIG` pointing to the
   target PHP. `build.rs` reads `php-config --vernum/--includes`, generates
   bindings into `OUT_DIR` and sets `cfg` flags:
   - `php7` / `php8`
   - `php_observer_api` (>= 8.0)
   - `php_observer_internal` (>= 8.2, observer also fires for internal functions)
   - `php_has_fibers` (>= 8.1)
3. The C shim is compiled by the PHP build system and linked with
   `libphp_profiler.a` into `modules/php_profiler.so`.

The ABI of a PHP extension is tied to the PHP minor version and to NTS/ZTS,
so one binary is produced per combination. This is inherent to PHP and is
handled by the release matrix, not by the code.

## Instrumentation strategy

| Concern | PHP 7.4 | PHP 8.0 / 8.1 | PHP 8.2+ |
|---|---|---|---|
| User function calls | override `zend_execute_ex` | Observer API | Observer API |
| Internal function calls | override `zend_execute_internal` | override `zend_execute_internal` (the observer only covers user code before 8.2) | Observer API |
| SQL | replace PDO/PDOStatement method handlers at MINIT | same | same |
| File I/O | replace handlers of selected internal functions; stream wrappers later | same | same |
| Memory | `zend_memory_usage()` / `zend_memory_peak_usage()` at call begin/end | same | same |

Overriding `zend_execute_ex` disables some VM optimizations on 7.4 and
increases stack usage per call; this is acceptable for a development
profiler and is the same technique XHProf/Tideways use. On 8.0+ the
Observer API avoids that cost and coexists with other extensions (Xdebug,
OPcache, APM agents) because handlers are chained by the engine.

## Data model

- Calls are aggregated by **call path edge** (caller function -> callee
  function) rather than stored individually, which bounds memory regardless of
  how many calls happen. Per edge: call count, inclusive/exclusive wall time,
  inclusive/exclusive memory delta, max peak.
- A per-request shadow stack tracks open frames. Unwinding on exceptions and
  `exit()` pops frames until the stack is consistent.
- All state is per request and freed at RSHUTDOWN. It lives in `thread_local!`, so a ZTS
  thread serving one request at a time has its own state; the engine globals are never read
  from Rust (only through engine functions), which is why no TSRM cache is needed.
- Fibers (8.1+): the observer's fiber-switch handler parks the running shadow stack and restores
  the one of the target context. Suspended time is removed from the frames of the fiber, and the time
  a fiber ran is charged as child time of the frame that resumed it (`Fiber::start`/`resume`).

## Configuration (INI)

| Setting | Default | Changeable | Meaning |
|---|---|---|---|
| `php_profiler.enable` | `0` | `php.ini` / `-d` only | Master switch. When `0`, **no hook is installed**: zero overhead |
| `php_profiler.output_dir` | `/tmp` | anywhere | Directory for profiles (created if missing) |
| `php_profiler.trigger` | `always` | anywhere | `always`: every request. `env`: only if env var `PHP_PROFILER_TRIGGER` equals `trigger_value` |
| `php_profiler.trigger_value` | empty | anywhere | Secret for `env`. An empty secret never matches |
| `php_profiler.sql` | `1` | anywhere | Capture PDO SQL calls |
| `php_profiler.sql_literals` | `redact` | anywhere | `redact`: literals become `?`. `keep`: SQL text kept as written (may contain data) |
| `php_profiler.sql_repeat_threshold` | `5` | anywhere | Calls from one call site that mark a query as `repeated`. `0` disables the flag |
| `php_profiler.io` | `1` | anywhere | Capture file/stream I/O |
| `php_profiler.stream` / `stream_max` / `http_headers` / `http_query` | off | anywhere | Stream export and HTTP context, see [INGEST.md](INGEST.md) and ADR 0009 |

The C shim only registers these entries and hands the raw strings to Rust
(`src/config.rs`), which interprets them. `env` reads the process environment:
it works for CLI and for FPM pools that define `env[PHP_PROFILER_TRIGGER]`, but
not for per-request FastCGI params. `cookie`/`query` triggers are planned (see ROADMAP).

Planned for later phases: `php_profiler.output_format`.

## SQL capture

SQL calls are recognised inside the same function hooks that build the call tree
(no extra hook point, no dependency on a driver or ORM):

1. On entry of `PDO::query`/`exec`/`prepare`, the SQL is read from the first argument slot of the call frame; for `PDOStatement::execute` the SQL comes from a map `statement object handle -> SQL` filled when `query()`/`prepare()` returned the statement.
2. The SQL is normalised (`src/sql.rs`) before anything is stored.
3. A synthetic child frame `SQL: <normalised sql>` is entered under the PDO method for the duration of the call, so the query is its own node and the PDO method keeps almost no exclusive time.
4. On exit the return value gives success (`false`/exception = error) and, for `exec`, the affected rows. The event is aggregated by (kind, SQL) with its callers.

```
 PDO::query frame ──► [enter] ──► "SQL: SELECT ... = ?" child frame
        │                                   │
   driver runs query                        │
        │                                   │
 [leave: ok? rows? statement handle] ──► SqlCollector (count, time, callers)
```

Frame arguments are read with the engine's own layout (`ZEND_CALL_FRAME_SLOT`); this is covered by the phpt tests on every supported version.

## Output

One file per profiled request: `cachegrind.out.<script>.<pid>.<seq>` in
`output_dir`. Events: `Time_(ns)` (wall time) and `Memory_(bytes)` (net memory
growth; callgrind costs are unsigned, so negative deltas are clamped to 0).
Inclusive costs are on the `calls=` edges, exclusive costs on the function lines.
Open with QCachegrind/KCachegrind, Webgrind, or `gprof2dot -f callgrind`.

When SQL was captured, a second file `sql.<script>.<pid>.<seq>.json` lists each
distinct (kind, normalised SQL) with `count`, `errors`, `total_ns`, `max_ns`,
`rows` (`exec` only), `callers` (function, line, count) and `repeated`.

Every request also writes `memory.<script>.<pid>.<seq>.json` (request memory,
GC, worker RSS trend, top functions by peak) and, when file functions were
called, `io.<script>.<pid>.<seq>.json`. Includes appear as `compile: PATH`
nodes; see [ADR 0007](adr/0007-phase-3-compile-gc-io-worker.md).

Naming differs by PHP version where PHP itself differs, for example closures are
`{closure}` before 8.4 and `{closure:file:line}` from 8.4.

Known limits: the top-level code of an included file is attributed to the
including function (only compilation is a frame);
generators are recorded per resume; function-name strings are built on every
call (a per-function cache comes with the phase 4 overhead work).

## Safety principles

- A profiler must never crash or change the behaviour of the profiled app.
  Rust code called from C never unwinds across the FFI boundary
  (`panic = "abort"`, and hooks catch errors and disable profiling for the request).
- All `unsafe` access to Zend structures is confined to `ffi/` and `hooks/`,
  wrapped in small, documented, tested functions.
- No allocation through the Zend allocator from Rust unless the data is
  handed back to PHP; profiler state uses Rust's allocator so it does not
  distort the memory metrics it measures.

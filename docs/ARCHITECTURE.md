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
 │   export/     cachegrind, speedscope, JSON                │
 │   ffi/        bindgen bindings (unsafe, internal)         │
 └───────────────────────────────────────────────────────────┘
                      │ files per request
                      ▼
      QCachegrind / Webgrind / speedscope / future UI
```

## Source layout

| Path | Purpose |
|---|---|
| `src/lib.rs` | `extern "C"` lifecycle entry points called by the shim |
| `src/ffi/` | bindgen bindings (`wrapper.h` lists the headers). The only place raw Zend types live |
| `src/hooks/` *(phase 1)* | `Hooks` trait plus `observer.rs` (8.0+) and `execute_ex.rs` (7.4) |
| `src/collector/` *(phase 1)* | call-tree aggregation, request state |
| `src/export/` *(phase 1)* | output writers |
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

## Data model (phase 1)

- Calls are aggregated by **call path edge** (caller function -> callee
  function) rather than stored individually, which bounds memory regardless of
  how many calls happen. Per edge: call count, inclusive/exclusive wall time,
  inclusive/exclusive memory delta, max peak.
- A per-request shadow stack tracks open frames. Unwinding on exceptions and
  `exit()` pops frames until the stack is consistent.
- All state is per request and freed at RSHUTDOWN (NTS: process-global
  `thread_local!`/static; ZTS will require module globals).

## Configuration (planned INI)

| Setting | Default | Meaning |
|---|---|---|
| `php_profiler.enable` | `0` | Master switch |
| `php_profiler.trigger` | `always` | `always`, `env`, `cookie`, `query` |
| `php_profiler.trigger_value` | `""` | Secret value required by the trigger |
| `php_profiler.output_dir` | `/tmp` | Where profiles are written |
| `php_profiler.output_format` | `cachegrind` | `cachegrind`, `speedscope`, `json` |
| `php_profiler.sql_params` | `redact` | `off`, `redact`, `full` |

## Safety principles

- A profiler must never crash or change the behaviour of the profiled app.
  Rust code called from C never unwinds across the FFI boundary
  (`panic = "abort"`, and hooks catch errors and disable profiling for the request).
- All `unsafe` access to Zend structures is confined to `ffi/` and `hooks/`,
  wrapped in small, documented, tested functions.
- No allocation through the Zend allocator from Rust unless the data is
  handed back to PHP; profiler state uses Rust's allocator so it does not
  distort the memory metrics it measures.

# php-profiler

A PHP profiling extension written in Rust. It instruments a running PHP
application to show **where time, memory, SQL and disk I/O go**, function by
function, in the spirit of the Xdebug profiler, but standalone, MIT-licensed
and designed to be cheap enough to eventually run in production.

> **Status: pre-alpha (0.2.0).** Implemented: call tree with wall time and
> memory per function (cachegrind), PDO SQL capture with
> repeated-query detection, peak memory, GC, file I/O and a worker memory trend,
> per-request triggers (env, cookie, query) and fiber-aware call stacks. Validated
> on real FPM (concurrent workers), not yet with several threads (ZTS). See the
> [roadmap](docs/ROADMAP.md) and the compatibility notes below.

## Goals

- **Call tree profiling**: inclusive/exclusive wall time and memory for every
  user and internal function call.
- **SQL visibility**: every query executed through PDO (whatever ORM or
  framework issued it), with parameters, duration, row count and the call
  stack that triggered it. Automatic N+1 detection.
- **Memory analysis**: per-function memory deltas and peaks, GC activity, and
  memory that keeps growing across requests in long-lived FPM workers (real leaks).
- **I/O analysis**: time and bytes spent in file and stream operations.
- **Standard output formats**: cachegrind (QCachegrind, KCachegrind, Webgrind, gprof2dot for graphs) so no custom UI is needed to start.
- **Plug and play**: no dependency on Xdebug or any other extension;
  prebuilt binaries installable with [PIE](https://github.com/php/pie).

## Supported platforms

| | Status |
|---|---|
| PHP | 7.4, 8.0, 8.1, 8.2, 8.3, 8.4 (CI builds and runs the test suite on all of them) |
| Thread safety | **NTS**: all versions, tested in CI. **ZTS**: builds and profiles on a single-threaded CLI (checked on 8.3, CI matrix covers every version); not tested with several request threads at once (FrankenPHP, Apache worker, `parallel`); no prebuilt ZTS binaries yet |
| SAPIs | **CLI** and the built-in server (`php -S`): tested. **FPM**: tested with a real pool (nginx + 8 workers, concurrent requests, CI) and with a Laravel app; see [docs/INGEST.md](docs/INGEST.md) |
| Fibers (PHP 8.1+) | Each fiber has its own call stack. Event loops built on fibers (ReactPHP, AMPHP, Revolt) and Swoole are untested |
| Linux glibc | x86_64 and arm64 prebuilt binaries, built on Ubuntu 22.04 (glibc 2.35). Verified to load on Debian 12 (x86_64); older distributions should build from source |
| Linux musl (Alpine) | x86_64 and arm64 prebuilt binaries. Verified on Alpine images `stratecode/php` (7.4, 8.3, 8.4) and `php:8.3-cli-alpine` (x86_64) |
| macOS | arm64 prebuilt binaries are built in CI; not load-tested. Intel macOS: build from source |
| Xdebug | Can be loaded together, in either order. Checked on 7.4 and 8.3 with `xdebug.mode=profile` and `debug` (no client attached): identical call counts with and without Xdebug, and both write their files. Timings are inflated by Xdebug's own overhead, so benchmark php_profiler alone. Step debugging with a real client and other PHP versions are untested |
| Windows | Not planned |
| Hooks | PHP 8.0+: Zend Observer API (internal functions are observed from 8.2; on 8.0 and 8.1 `zend_execute_internal` is wrapped). PHP 7.4: `zend_execute_ex` / `zend_execute_internal` |
| Triggers | `always`, `env`, `cookie`, `query` (see [Usage](#usage)) |

Prebuilt binaries are attached to each GitHub release and installed by PIE;
without a matching binary PIE builds from source.

## Installation

### With PIE (from version 0.1.1)

```bash
pie install stratecode/php-profiler
```

PIE downloads a prebuilt binary matching your PHP version when one exists and
falls back to building from source (which requires a Rust toolchain).

### From source

Requirements: PHP development headers (`php-dev` / `php-devel`), a C
toolchain, `clang`/`libclang` (for bindgen) and Rust stable
([rustup.rs](https://rustup.rs)).

```bash
phpize
./configure
make
make test
sudo make install
echo "extension=php_profiler" | sudo tee /etc/php/conf.d/50-php_profiler.ini
php --ri php_profiler
```

To target a specific PHP installation, pass `--with-php-config=/path/to/php-config`
to both `phpize` and `./configure`.

## Usage

```bash
# Profile one CLI run
php -d extension=php_profiler \
    -d php_profiler.enable=1 \
    -d php_profiler.output_dir=/tmp/profiles \
    script.php

# Open the result
qcachegrind /tmp/profiles/cachegrind.out.script.php.*      # or KCachegrind / Webgrind
gprof2dot -f callgrind /tmp/profiles/cachegrind.out.* | dot -Tsvg -o profile.svg
```

For FPM, put the settings in the pool's `php.ini`/`conf.d` file. To profile only
selected requests set `php_profiler.trigger=cookie,query` and
`php_profiler.trigger_value=<secret>`, then send the secret with the request, either
as a cookie (`Cookie: PHP_PROFILER=<secret>`) or as a query parameter
(`/page?PHP_PROFILER=<secret>`). For CLI scripts and workers use `trigger=env` and start
the process with `PHP_PROFILER_TRIGGER=<secret>`. The modes can be combined
(`env,cookie,query`); the secret is compared in constant time and an empty secret never
matches. Without `trigger_value` every mode except `always` is inert.

Full reference (accepted values, when each is read, portal example): [docs/CONFIGURATION.md](docs/CONFIGURATION.md).

| INI setting | Default | Meaning |
|---|---|---|
| `php_profiler.enable` | `0` | Master switch, set at startup. `0` installs no hooks (no overhead) |
| `php_profiler.output_dir` | `/tmp` | Where profiles are written |
| `php_profiler.trigger` | `always` | Comma-separated: `always`, `env`, `cookie`, `query` |
| `php_profiler.trigger_value` | empty | Secret for `env`, `cookie` and `query` |
| `php_profiler.sql` | `1` | Capture PDO SQL calls |
| `php_profiler.sql_literals` | `redact` | `redact` replaces literals with `?`; `keep` stores SQL as written |
| `php_profiler.sql_repeat_threshold` | `5` | Same query from one call site this many times is flagged `repeated` |
| `php_profiler.io` | `1` | Capture file and stream I/O (`io.*.json`) |
| `php_profiler.stream` | *(empty)* | Send exact folded stacks to a collector: `udp://h:p`, `tcp://h:p` or `file`. See [docs/INGEST.md](docs/INGEST.md) |
| `php_profiler.stream_max` | `0` | Max message size in bytes (`0` = 1400 UDP, 16384 otherwise) |
| `php_profiler.http_headers` | *(empty)* | Request headers added to the streamed HTTP context (credentials are never sent) |
| `php_profiler.sample_rate` | `1` | Share of requests profiled when the trigger is `always`, `0` to `1`. Requests carrying the secret (env, cookie, query) are never sampled out |
| `php_profiler.min_wall_ms` | `0` | Requests faster than this are not written or streamed (keep only slow ones) |
| `php_profiler.max_paths` | `200000` | Most distinct call paths streamed per request; deeper new paths are folded into their parent and the request is marked `truncated` |
| `php_profiler.max_files` | `0` | Keep only the newest N profiles in `output_dir`, deleting older complete sets (`0` = keep everything) |
| `php_profiler.http_query` | `off` | Query string in the HTTP context: `off`, `keys`, `full` |

### Memory, GC and worker trend

Every profiled request also writes `memory.<script>.<pid>.<seq>.json`:

- `memory`: usage at start and end, peak, growth, and the real (OS-reserved) heap
- `gc`: runs, cycles collected and time spent in the collector during the request
- `worker`: process id, requests seen by this process, RSS (Linux) and, after enough
  requests, the growth per request with `suspected_leak`
- `functions_by_peak`: the 100 functions whose calls raised memory the most (callees included)

Includes show up in the call tree as `compile: /path/file.php` nodes. Only the
compile/load step is measured; with opcache, cache hits are not compiled and
therefore not shown.

### Flame graphs

The cachegrind file already contains the call graph: `gprof2dot -f callgrind` draws it, and
QCachegrind shows callers and callees. A speedscope export existed during development and was
removed before the first usable release, because its stacks were an estimate; exact folded stacks are planned (see the
[roadmap](docs/ROADMAP.md)).

### Overhead

About 95 to 130 ns per call (depends on the machine); 1.2 to 1.5x on typical code, about 3.3x
on code made only of tiny calls, against 9 to 46x for Xdebug's profiler. Installed but
disabled (`php_profiler.enable=0`) it costs nothing measurable (within 3% of plain PHP, like Xdebug's off mode). Details and how to reproduce on
the `stratecode/php` images: [docs/BENCHMARKS.md](docs/BENCHMARKS.md).

### File and stream I/O

`io.<script>.<pid>.<seq>.json` lists bytes read and written, calls, errors and
time per function and per path (top 100; credentials and query strings are
removed from URLs). Disable with `php_profiler.io=0`.

### SQL

Every `PDO::query`, `exec`, `prepare` and `PDOStatement::execute` is recorded, whatever
framework or ORM issued it. Next to the cachegrind file you get
`sql.<script>.<pid>.<seq>.json`:

```json
{"kind": "query", "sql": "SELECT name FROM users WHERE id = ?", "count": 3,
 "total_ns": 18302, "rows": null, "repeated": false,
 "callers": [{"function": "load_users", "line": 6, "count": 3}]}
```

`repeated: true` means that one call site ran the query at least
`sql_repeat_threshold` times, which is the usual signature of an N+1 problem. In the
cachegrind file each query is a node (`SQL: ...`) under the PDO method that ran it.
Literals are replaced with `?` and bound parameter values are never recorded.

Do not point `output_dir` at a web-accessible directory: profiles contain file paths and SQL.

## How it works (short version)

- **Rust core** with Zend Engine bindings generated by `bindgen` from the
  headers of the exact PHP version being built, with `cfg` flags per version.
- **A thin C shim** (`ext/php_profiler.c`) only declares the module entry,
  because the Zend module ABI is defined through C macros.
- **Function hooks**: the Zend Observer API on PHP 8.0+, and
  `zend_execute_ex` / `zend_execute_internal` overrides on PHP 7.4.
- **SQL**: PDO method handlers are wrapped at startup.

Details: [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) and the
[architecture decision records](docs/adr/).

## Documentation

- [Roadmap](docs/ROADMAP.md): phases and acceptance criteria
- [Configuration reference](docs/CONFIGURATION.md)
- [Architecture](docs/ARCHITECTURE.md)
- [Decision records](docs/adr/)
- [Releasing with PIE](docs/RELEASING.md)
- [Contributing](CONTRIBUTING.md) and [agent/maintainer rules](AGENTS.md)

## License

[MIT](LICENSE)

# Changelog

All notable changes to this project are documented here. Format based on
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/); versions follow
[Semantic Versioning](https://semver.org/).

## [Unreleased]

### Added
- Stream: `symbols` message with the file and line where each user function (`Class::method`) is declared, so receivers can show class, method, file and line per frame. Sent once per function per worker process and again every 1000 requests. Additive: older receivers ignore it. See `docs/INGEST.md`.

- Stream: opt-in `timeline` message (`php_profiler.timeline`, `timeline_min_us`, `timeline_max_calls`) with the calls of a request in execution order, depth and duration, for flame charts. Off by default.

### Fixed
- `request.http.path` was the script (`/index.php`) under PHP-FPM behind a front controller, because the engine's `request_uri` is `SCRIPT_NAME` there. The path now comes from `$_SERVER['REQUEST_URI']` (query string and absolute-form scheme/host removed), falling back to the engine value. `tests/fpm` now sets `SCRIPT_NAME` to `/index.php` like a real deployment (before the fix all 123 requests were reported as `/index.php`).

### Documentation
- `docs/CONFIGURATION.md`: reference for every php.ini directive and environment variable, with a portal example. Fixes the `sql_keep_literals` name in `docs/INGEST.md` (the directive is `sql_literals`).

## [0.2.0] - 2026-12-18

### Added
- Stream: `sql` messages (queries with counts, times, N+1 flag) and `io` messages (files, streams and outgoing cURL requests by URL), announced in the `request` message. `curl_exec` is attributed to the URL set through `curl_init`, `curl_setopt` or `curl_setopt_array`; `curl_multi_*` is not covered.
- Streamed `request` message carries `mem` (peak, real peak, usage, `memory_limit`, RSS) and, when the request ended on a fatal error such as out-of-memory, `error`.
- Stream export (`php_profiler.stream`): exact folded stacks per request over UDP, TCP or an NDJSON file, for Vector or the portal. See `docs/INGEST.md`.
- HTTP request context in the streamed `request` message (method, path, status, size, host, opt-in headers and query keys; credentials never sent) and `php_profiler_set_route()` to report the route template.
- `php_profiler.max_files` prunes old profiles from `output_dir`.
- Limits for busy environments: `php_profiler.sample_rate` (secret triggers bypass it), `min_wall_ms` and `max_paths` (request marked `truncated`).
- Automatic route template for Laravel (`request.http.route`), read from `Illuminate\Routing\Route::$uri`; an explicit `php_profiler_set_route()` wins. Symfony integration snippet in `docs/INGEST.md`.
- `tests/fpm/run.sh`: real PHP-FPM test (nginx + 8 workers, concurrent requests) in Docker, run in CI on 7.4, 8.0, 8.3 and 8.4.

### Fixed
- Deep recursion made the stream quadratic (20,000 frames: 6.2 s and 261 MB); streamed stacks are now capped at 128 frames.
- A write failure in `output_dir` no longer loses the stream and is logged once per process.
- musl release jobs: link libgcc statically, so the extension loads on Alpine images that do not ship `libgcc_s.so.1` (PHP 7.4/8.0 and arm64 images).
- `request.error` message on PHP 8.0 (zend_string layout differs from 8.1 for message and file).

## [0.1.1] - 2026-12-17

### Added
- Fibers (PHP 8.1+): each fiber keeps its own call stack. Before, calls made after a `Fiber::resume` were attributed to `Fiber::resume` instead of their real caller.
- ZTS builds are part of the CI matrix; `bench/build-musl.sh` accepts `BUILDER` and `OUT_NAME` to build against glibc/ZTS images.
- Triggers `cookie` and `query`: `php_profiler.trigger` accepts a comma-separated list; the secret in `PHP_PROFILER` (cookie or query parameter) is compared in constant time. Request data is read from `SG(request_info)` at RINIT.

### Fixed
- Release workflow: create the draft release itself, attach every binary and publish only when all 30 assets are present. `v0.1.0` was published empty by hand and, because the repository enforces immutable releases, it can never receive assets, so `0.1.1` is the first installable version.
- musl release jobs failed to find the generated bindings when cargo laid out build-script output differently; `bench/build-musl.sh` now searches for them.
- Re-running the release workflow reuses and empties an existing draft instead of failing on duplicate asset names.

### Removed
- The speedscope export (`php_profiler.speedscope`): stacks were reconstructed from the call graph, so they were an estimate. Never part of a usable release.

### Changed
- README: platform compatibility table with what is verified and what is not.
- Release workflow uses `php/pie-ext-binary-builder@0.0.4` (Node 24; 0.0.2 ran on the deprecated Node 20).

## [0.1.0] - 2026-12-17

### Added
- Phase 4: per-function cache that roughly halves call overhead, benchmark scripts and results for the Alpine images, overhead guard in CI.
- `build.rs` accepts pre-generated bindings (`PHP_PROFILER_BINDINGS`, `PHP_PROFILER_VERNUM`) for builds without libclang.
- Phase 3: per-function peak memory, `compile: PATH` frames for includes, GC runs/collected/time, file and stream I/O (`io.*.json`), request memory report with worker RSS trend (`memory.*.json`).
- INI: `php_profiler.io`.
- Phase 2: PDO SQL capture (`query`, `exec`, `prepare`, `execute`) with literal redaction, per-call-site repeated-query detection, SQL nodes in the cachegrind output and a `sql.*.json` summary.
- INI: `php_profiler.sql`, `php_profiler.sql_literals`, `php_profiler.sql_repeat_threshold`.
- Project skeleton: Rust core with bindgen bindings, thin C shim, phpize build integration.
- Module loads on PHP 7.4 to 8.4 and shows its version in `phpinfo()`.
- `composer.json` for PIE, CI matrix, documentation, roadmap and ADRs.
- Phase 1: call tree profiler. Wall time and net memory per function, aggregated by call edge; Observer API hooks (PHP 8.0+), `zend_execute_ex`/`zend_execute_internal` hooks (7.4, 8.0, 8.1).
- cachegrind exporter, one file per request.
- INI: `php_profiler.enable`, `output_dir`, `trigger` (`always`|`env`), `trigger_value`.

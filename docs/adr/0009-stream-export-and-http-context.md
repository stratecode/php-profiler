# ADR 0009: stream export, HTTP context and two small C additions

- Status: accepted
- Date: 2026-12-17

## Context

Profiles are useful to a team only if they can be collected centrally, and an
API error is easier to understand when the profile carries the request (method,
route, status). The format and transports are in [docs/INGEST.md](../INGEST.md).

## Decision

- **Exact stacks, opt-in.** The collector can keep a call-path trie (`with_paths`)
  that stores exclusive time per path. It is built only when `php_profiler.stream`
  is set. Measured on `bench/workloads` (PHP 8.3, median of 7): about +2% on
  `calls.php` and +1% on `mixed.php` versus streaming off.
- **Never block the request.** UDP is non-blocking; TCP has 100 ms connect and write
  timeouts, drops a failed batch and backs off 5 s; the `file` transport is the lossless option.
- **HTTP context is read at RSHUTDOWN**, only when streaming, from `SG(request_info)`
  and `$_SERVER`. Defaults send no query string and no credentials; headers are an
  allowlist with a fixed denylist.
- **Two small additions to the C shim** (they need engine macros that change between
  PHP versions, same reason as ADR 0002): `php_profiler_server_var()` (reads a string
  from `$_SERVER`, building it first when `auto_globals_jit` has not) and the userland
  function `php_profiler_set_route()` so an application can state its route template.

## Consequences

- The wire format is public: additions must be optional fields; `v` changes only for breaking changes.
- `route` is `null` until an application or a future framework integration sets it.
- Streaming adds one more hand-off at the end of each profiled request; not measured under FPM.

# ADR 0007: Includes, GC, I/O and worker trends in phase 3

- Status: accepted
- Date: 2026-12-17
- Supersedes the include plan of [ADR 0005](0005-includes-not-recorded-in-phase-1.md)

## Context

Phase 3 adds per-function peak memory, include cost, GC, file I/O and leak
detection across requests. ADR 0005 planned to record includes by overriding
`zend_include_or_eval`. That function is not exported as a hookable pointer on
PHP 8, and the Observer API never reports include frames.

## Decision

- **Includes:** override the exported `zend_compile_file` pointer (present on
  7.4 to 8.4, signature stable). Each successful compile of a file inside a
  running function adds a `compile: PATH` child frame under the including
  function, with real time and memory. The path comes from the returned
  `op_array->filename`, so the `zend_file_handle` layout change in 8.1 does not
  matter. The main script is compiled before `{main}` starts and is skipped.
- **What an include frame is not:** the top-level code of the included file
  still runs inside the includer's frame (the engine gives it no observable
  call). Functions it defines are frames as before. `eval` goes through
  `zend_compile_string` and is not recorded.
- **opcache:** if opcache's handler is installed after ours (the usual load
  order), a cache hit never reaches us, so only cache misses show as compile
  frames. That is the interesting cost anyway: cold compiles.
- **Peak memory:** per function, the highest usage seen while a frame was open
  minus the usage at entry, observed at call boundaries and corrected by the
  engine's high-water mark when it rose during the call. Spikes inside a callee
  propagate to its callers.
- **GC:** run and collected counts are deltas of `zend_gc_get_status` (fields
  common to 7.4 and 8.x). Time is measured by wrapping the `gc_collect_cycles`
  pointer, which covers automatic runs and explicit `gc_collect_cycles()`.
- **File I/O:** a table of function names (`src/io.rs`) is applied inside the
  existing hooks. Bytes come from the return value or the string length, paths
  from the first argument. Credentials, query strings and fragments are removed
  from URLs. Per request at most 500 distinct paths are tracked and 100 reported.
- **Worker trend:** RSS (`/proc/self/status`, Linux) at the end of each profiled
  request goes into a 100-sample window after 10 warm-up requests. A leak is
  flagged only with at least 30 samples, slope at least 4 KiB per request,
  r^2 at least 0.7 **and** growth in both halves of the window. The last rule
  exists because a one-off step (a cache filled once) fits a line with r^2 of
  about 0.75; it was found by a unit test.

## Consequences

- Include cost becomes visible; the cachegrind total is unchanged because the
  compile time moves from the includer's exclusive cost to the new frame.
- Worker statistics only count profiled requests. With `trigger=env` the window
  holds only triggered requests; the verdict is a hint, not proof.
- RSS is Linux only (`null` elsewhere). Real FPM is not exercised in CI; the
  multi-request behaviour is tested with the CLI server, which also serves many
  requests from one process.
- Frames for `compile:` use call line 0 (the includer's line is not read).

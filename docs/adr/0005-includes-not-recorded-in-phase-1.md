# ADR 0005: Includes are not recorded as frames in phase 1

- Status: accepted; the planned `zend_include_or_eval` hook was replaced by [ADR 0007](0007-phase-3-compile-gc-io-worker.md)
- Date: 2026-12-17

## Context

On PHP 7.4 the `zend_execute_ex` override sees `include`/`require`/`eval` code
as frames without a function name. The Observer API (8.0+) does not report them.
Recording them on one version only would make profiles differ between versions.

## Decision

Frames with no function name are recorded only as the top-level `{main}`.
Includes, requires and `eval` are skipped on every version; their cost is attributed
to the including function. Functions defined in included files are unaffected.

Recording includes everywhere is planned for phase 3 by overriding
`zend_include_or_eval` (which also yields file-load timing for the I/O analysis).

## Consequences

- Identical call-tree semantics on 7.4 and 8.x.
- Cost of compiling/loading a file is hidden inside its caller until phase 3.

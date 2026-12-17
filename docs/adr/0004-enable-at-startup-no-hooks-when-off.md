# ADR 0004: `php_profiler.enable` is read at startup; no hooks when it is off

- Status: accepted
- Date: 2026-12-17

## Context

Observer handlers are cached per function for the life of the process (and
across requests in FPM), and `zend_execute_ex`/`zend_execute_internal`
overrides slow down every call. A profiler that is loaded but idle must not
tax the application.

## Decision

- `php_profiler.enable` is `PHP_INI_SYSTEM` and read in MINIT. Only when it is on are hooks installed.
- Which requests are profiled is decided per request in RINIT through `php_profiler.trigger` (`always`, `env`). Hooks check a cheap thread-local flag.
- Triggers that depend on request data (`cookie`, `query`) are deferred: `$_COOKIE`/`$_GET` do not exist yet at RINIT.

## Consequences

- Disabled means zero overhead; enabling requires restarting the PHP process or pool.
- With `enable=1` and a non-matching trigger, a flag check per call remains; phase 4 will measure it.
- Observer init handlers always return handlers, because their result is cached per function and would otherwise stay "off" for later profiled requests.

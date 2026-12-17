# ADR 0003: Function hooks per PHP version

- Status: accepted
- Date: 2026-12-17

## Context

A profiler needs a callback at the start and end of every function call.
PHP 8.0 introduced the Zend Observer API for this purpose. PHP 7.4 lacks it.

## Decision

- PHP 8.0+: register observer begin/end handlers via
  `zend_observer_fcall_register` in MINIT.
- PHP 8.0 and 8.1 only observe user functions (internal functions are observed
  from 8.2, see php-src UPGRADING.INTERNALS for 8.2), so on those versions
  internal calls are also captured through a `zend_execute_internal` override.
- PHP 7.4: replace `zend_execute_ex` and `zend_execute_internal` with
  wrappers that record begin/end and call the previous handler.
- Both implementations sit behind one internal Rust trait so the collector
  and exporters are version-agnostic.
- No dependency on Xdebug or any other extension; both mechanisms chain with
  other extensions that hook the same points.

## Consequences

- Two code paths to test; CI covers both on every change.
- 7.4 overhead is higher (VM falls back to recursive execution). Documented,
  acceptable for a development profiler, and 7.4 is end-of-life upstream.

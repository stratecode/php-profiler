# ADR 0001: Rust core with our own bindgen bindings (no ext-php-rs)

- Status: accepted
- Date: 2026-12-17

## Context

The extension must support PHP 7.4 and 8.x on CLI and FPM. The project also
aims to teach how the Zend Engine works and to use Rust for safety and performance.

`ext-php-rs` (0.17.x) is the most popular Rust framework for PHP extensions,
but it requires PHP 8.1 or later.

Datadog's PHP profiler (`dd-trace-php/profiling`) is written in Rust, generates
its own bindings with `bindgen` and supports PHP 7.1+, proving the approach in production.

## Decision

Write the core in Rust and generate Zend bindings with `bindgen` at build time
against the headers of the PHP version being targeted. Expose version
differences as `cfg` flags from `build.rs`.

## Consequences

- PHP 7.4 to 8.4 supported from a single codebase.
- More low-level work than with ext-php-rs: we write our own safe wrappers.
  This is accepted as part of the learning goal.
- Builds from source need Rust and libclang; prebuilt binaries remove that
  requirement for users.

# ADR 0002: Thin C shim for the module entry

- Status: accepted
- Date: 2026-12-17

## Context

The Zend module ABI is defined with C macros (`STANDARD_MODULE_HEADER`,
`ZEND_MODULE_BUILD_ID`, `STANDARD_MODULE_PROPERTIES`, ZTS cache macros) whose
expansion changes between PHP versions and between NTS/ZTS builds. bindgen
cannot evaluate macros that concatenate strings or expand to struct initializers.
PIE also builds extensions through `phpize && ./configure && make`.

## Decision

Keep a single C file (`ext/php_profiler.c`) that only declares the module
entry and forwards every lifecycle callback to `extern "C"` functions in Rust.
The Rust crate is built as a static library by `cargo`, invoked from
`Makefile.frag`, and linked into the module by the PHP build system.

## Consequences

- The C preprocessor handles ABI details correctly for each PHP build.
- The standard phpize flow works unchanged, so PIE builds from source work.
- Rule: no logic in C. Anything beyond forwarding goes in Rust.

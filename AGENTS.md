# Working rules for this repository

These rules apply to every contributor, human or AI agent (Claude Code reads
this file through `CLAUDE.md`). They exist because a profiler runs inside
other people's production processes: a bug here crashes their app.

## 1. Language and communication

- Code, comments, commit messages, docs, issues and PR descriptions: **English**.
- Conversation with the maintainer may be in Spanish.

## 2. Workflow

1. **Plan before code.** Every non-trivial change starts from an item in
   [docs/ROADMAP.md](docs/ROADMAP.md). If it is not there, add it first.
2. **Decisions are recorded.** Any architectural choice (new hook technique,
   new dependency, data-model change, supported-version change) gets an ADR in
   `docs/adr/NNNN-title.md` (context, decision, consequences).
3. **Small, reviewable PRs.** One concern per PR. Target branch: `main`.
   Branch names: `feat/...`, `fix/...`, `docs/...`, `ci/...`, `refactor/...`.
4. **Test first where possible.** Write the phpt fixture that shows the
   expected profile, see it fail, then implement.
5. **Definition of done** for any PR:
   - `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` clean
   - `cargo test` passes
   - `phpize && ./configure && make && make test` passes locally on at least one PHP version
   - CI green on the full matrix (PHP 7.4 to 8.4)
   - Docs updated (README, ROADMAP checkboxes, ARCHITECTURE, CHANGELOG `Unreleased`)
6. **Never claim it works without running it.** Paste the command and its
   result in the PR when behaviour changes.

## 3. Commits

- [Conventional Commits](https://www.conventionalcommits.org/):
  `feat:`, `fix:`, `perf:`, `refactor:`, `test:`, `docs:`, `ci:`, `build:`, `chore:`.
- Imperative mood, subject <= 72 chars, body explains *why*.
- Never commit build artifacts (see `.gitignore`), secrets or generated profiles.

## 4. Code rules

### Rust
- All logic lives in Rust. `ext/php_profiler.c` only forwards lifecycle calls (ADR 0002).
- `unsafe` is allowed only in `src/ffi/` and `src/hooks/`. Every `unsafe`
  block has a `// SAFETY:` comment explaining the invariant.
- No panics across FFI: `panic = "abort"` is set, and hook code must not
  `unwrap()` on data coming from PHP. On unexpected state, disable profiling
  for the current request and log once.
- Version differences use `cfg` flags from `build.rs` (`php7`, `php8`,
  `php_observer_api`, `php_observer_internal`, `php_has_fibers`). Never compare version numbers at runtime
  for things known at compile time.
- Profiler state uses Rust's allocator, not `emalloc`, so it does not
  pollute the memory metrics being measured.
- New crate dependencies need justification in the PR (size, maintenance,
  licence must be MIT/Apache-2.0/BSD compatible).

### C
- Only the shim. No new C files without an ADR.

### PHP versions
- Supported range lives in three places that must stay in sync:
  `composer.json` (`require.php`), `build.rs` (`MIN_PHP`), and the CI matrix.
- The upper bound in `composer.json` is raised only after CI passes on the new version.

## 5. Testing

- `cargo test`: pure-Rust logic (aggregation, exporters, normalizers). Keep
  Zend-independent logic in modules that can be unit-tested without PHP.
- `tests/phpt/`: behaviour inside PHP. Name files `NNN-short-description.phpt`.
  Use `--EXTENSIONS--` and SQLite for SQL tests (no external services).
- Benchmarks (phase 4) must report overhead vs baseline; a PR that raises
  overhead by more than 5% needs explicit justification.

## 6. Security and privacy

- Profiles can contain SQL parameters, file paths and request data. Defaults
  must be safe: SQL parameters redacted, profiling off unless triggered,
  trigger requires a secret value outside the CLI.
- Never write profiles to a web-accessible directory by default.

## 7. Releases

- Semantic Versioning. `0.x` while the API/INI settings may change.
- Version source of truth: `Cargo.toml`. Tag `vX.Y.Z` must match it.
- Process in [docs/RELEASING.md](docs/RELEASING.md).

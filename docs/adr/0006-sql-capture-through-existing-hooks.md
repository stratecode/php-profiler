# ADR 0006: SQL capture through the existing function hooks

- Status: accepted
- Date: 2026-12-17

## Context

Phase 2 must see every SQL statement regardless of driver, ORM or framework,
on PHP 7.4 to 8.4, without extra extensions. Options:

1. Replace the handlers of the PDO/PDOStatement methods in their class function tables.
2. Recognise PDO methods in the function hooks that already exist (ADR 0003).
3. Hook driver internals (`pdo_dbh_t`/`pdo_stmt_t` methods).

## Decision

Option 2. The hook layer already receives every internal method call with its
frame. PDO calls are recognised by name (`PDO::query`, `PDO::exec`,
`PDO::prepare`, `PDOStatement::execute`), the SQL argument is read from the call
frame, and the return value is inspected on exit.

- `execute()` has no SQL argument: the SQL comes from a map keyed by the statement object handle, filled when `query()`/`prepare()` return the statement.
- SQL text is normalised before storing: literals become `?`, comments are dropped, `IN (...)` lists collapse. `sql_literals=keep` opts out.
- Bound parameter values are not captured.
- Row counts: only `exec()` (its return value). `query()`/`execute()` would need a call to `PDOStatement::rowCount()` from inside a hook, which re-enters the engine from an instrumentation point; postponed.
- The call is represented as a synthetic child frame `SQL: ...` of the PDO method so it is a node of the call tree and the totals stay consistent.
- "Repeated" means one (function, line) call site ran the same normalised query at least N times (default 5).

## Consequences

- No class-table patching and no layout assumptions about PDO internals; only the generic call-frame layout is used, and it is exercised by tests on every version.
- A PDO method called through a driver-specific subclass is still seen, because the declaring class is `PDO`.
- Because a SQL string must be recognised by function name, a user class that re-implements `query()` is not itself recorded; its call to `parent::query()` is.
- A double-quoted string in MySQL's default mode is treated as an identifier and not redacted (documented limitation of the normaliser).

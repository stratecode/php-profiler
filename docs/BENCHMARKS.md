# Overhead benchmarks

Measured on the `stratecode/php` images (Alpine, musl, NTS, CLI), comparing the
plain image, php_profiler, and Xdebug in the matching `-xdebug` image. Numbers
are the **median wall time of the whole PHP process** over 7 runs (startup and
the profile write at shutdown included), so short scripts understate the cost
per call: about 25 to 30 ms of every figure is fixed PHP startup.

Machine: 4 vCPU cloud VM, one container at a time. Run-to-run noise is about
5%; treat anything under 10% as equal. These are indicative numbers for a
developer machine, not a benchmark suite.

Workloads (`bench/workloads/`):

| File | What it stresses |
|---|---|
| `calls.php` | Worst case for a function-level profiler: 1.6 million tiny user calls (recursive `fib(27)` plus 1M method calls) |
| `mixed.php` | Application-like: sorting with callbacks, `preg_replace`, `array_map`, file I/O on 20k rows |
| `sql.php` | PDO + SQLite: 5k prepared inserts and 3k queries |

## Results (php_profiler 0.1.1, 2026-12-18)

Time in ms, with the ratio to the baseline in parentheses. "loaded, enable=0" is the
extension installed but switched off (no hooks): the cost of having it in `php.ini`
without profiling.

**PHP 7.4**

| workload | baseline ms | php_profiler loaded, enable=0 | php_profiler | Xdebug loaded, off | Xdebug profile |
|---|---|---|---|---|---|
| calls.php | 88 | 89 (x1.01) | 287 (x3.26) | 88 (x1.00) | 4088 (x46.45) |
| mixed.php | 123 | 123 (x1.00) | 180 (x1.46) | 123 (x1.00) | 1414 (x11.50) |
| sql.php | 60 | 62 (x1.03) | 79 (x1.32) | 62 (x1.03) | 95 (x1.58) |

**PHP 8.3**

| workload | baseline ms | php_profiler loaded, enable=0 | php_profiler | Xdebug loaded, off | Xdebug profile |
|---|---|---|---|---|---|
| calls.php | 92 | 95 (x1.03) | 307 (x3.34) | 93 (x1.01) | 2734 (x29.72) |
| mixed.php | 114 | 111 (x0.97) | 171 (x1.50) | 111 (x0.97) | 1032 (x9.05) |
| sql.php | 65 | 65 (x1.00) | 77 (x1.18) | 65 (x1.00) | 91 (x1.40) |

**PHP 8.4**

| workload | baseline ms | php_profiler loaded, enable=0 | php_profiler | Xdebug loaded, off | Xdebug profile |
|---|---|---|---|---|---|
| calls.php | 95 | 95 (x1.00) | 304 (x3.20) | 95 (x1.00) | 2788 (x29.35) |
| mixed.php | 117 | 113 (x0.97) | 180 (x1.54) | 117 (x1.00) | 1049 (x8.97) |
| sql.php | 69 | 71 (x1.03) | 82 (x1.19) | 69 (x1.00) | 98 (x1.42) |

Reading them:

- Per user/internal call php_profiler adds roughly 130 ns on this run (about 210 ms over
  1.6M calls on `calls.php`; the earlier run on a quieter machine measured 95 ns). Xdebug's
  profiler is 6 to 9 times slower than ours on call-heavy and mixed code in these runs (up to 14 times on 7.4); on SQL-bound code both are close.
- Code that does real work between calls (`mixed.php`, `sql.php`) pays 18 to 54%.
- `php_profiler.enable=0` installs no hooks at all (ADR 0004), so a loaded but
  disabled extension is free: within noise of the baseline (x0.97 to x1.03), the same as
  Xdebug's off mode.
- With the default `php_profiler.trigger=always` every request is profiled. In
  production use `trigger=env`, `cookie` or `query` so only requests carrying the secret pay the cost.

What was measured is the first version of the optimisation work: caching the
name and classification of each function per request roughly halved the overhead
(`calls.php` was x4.0 before the cache with a lighter workload, `mixed.php` x2.3).
Replacing the edge map by a hash map made no measurable difference and was not kept.

## Reproduce

Needs Docker, plus Rust and libclang on the host (only to generate the bindings;
the compile runs in `rust:alpine`):

```bash
bench/build-musl.sh 8.3     # -> bench/.build/8.3/php_profiler.so for the Alpine image
bench/run.sh 8.3 9          # markdown table, 9 runs per cell
```

`bench/build-musl.sh` copies the PHP headers out of the target image, generates
the bindings with `bindgen` on the host, and builds the staticlib and the C shim
inside `rust:alpine` (offline, with vendored crates). The result loads in the
company images:

```bash
docker run -v "$PWD/bench/.build/8.3/php_profiler.so:/ext/php_profiler.so:ro" stratecode/php:8.3 \
  php -d extension=/ext/php_profiler.so --ri php_profiler
```

## Regression guard

CI runs `calls.php` with and without the extension on every PHP version and fails
if the ratio exceeds 5x (measured: 3.1 to 3.3 on Alpine, 2.8 to 3.0 on the first
GitHub runs for 7.4 and 8.4; a local Ubuntu PHP 8.3 gave about 4). The threshold is deliberately loose because shared runners are noisy;
it catches order-of-magnitude regressions such as per-call allocation coming back,
not 10% drifts. Track real changes by re-running the tables above in a PR that
touches `src/hooks/`, as required by AGENTS.md section 5.

## Limits

- Only CLI was measured; FPM adds per-request RINIT/RSHUTDOWN cost (one file written per request).
- No real framework application yet. Planned once a sample app is agreed.
- Blackfire and SPX are not compared: Blackfire needs an account and agent, SPX is not in the images.
- Memory overhead of the profiler itself (Rust heap, one entry per distinct function and call edge) was not measured.

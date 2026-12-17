# Overhead benchmarks

Measured on the `stratecode/php` images (Alpine, musl, NTS, CLI), comparing the
plain image, php_profiler, and Xdebug in the matching `-xdebug` image. Numbers
are the **median wall time of the whole PHP process** over 9 runs (startup and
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

## Results (php_profiler 0.1.0-dev, 2026-12-17)

Time in ms, with the ratio to the baseline in parentheses.

**PHP 7.4**

| workload | baseline | php_profiler | + speedscope | Xdebug loaded, off | Xdebug `mode=profile` |
|---|---|---|---|---|---|
| calls.php | 65 | 215 (x3.31) | 216 (x3.32) | 67 (x1.03) | 2801 (x43.09) |
| mixed.php | 100 | 144 (x1.44) | 143 (x1.43) | 97 (x0.97) | 1008 (x10.08) |
| sql.php | 47 | 58 (x1.23) | 58 (x1.23) | 46 (x0.98) | 70 (x1.49) |

**PHP 8.3**

| workload | baseline | php_profiler | + speedscope | Xdebug loaded, off | Xdebug `mode=profile` |
|---|---|---|---|---|---|
| calls.php | 73 | 226 (x3.10) | 225 (x3.08) | 71 (x0.97) | 1902 (x26.05) |
| mixed.php | 92 | 139 (x1.51) | 144 (x1.57) | 95 (x1.03) | 736 (x8.00) |
| sql.php | 52 | 59 (x1.13) | 61 (x1.17) | 52 (x1.00) | 71 (x1.37) |

**PHP 8.4**

| workload | baseline | php_profiler | + speedscope | Xdebug loaded, off | Xdebug `mode=profile` |
|---|---|---|---|---|---|
| calls.php | 72 | 230 (x3.19) | 233 (x3.24) | 74 (x1.03) | 1881 (x26.12) |
| mixed.php | 93 | 142 (x1.53) | 141 (x1.52) | 90 (x0.97) | 748 (x8.04) |
| sql.php | 53 | 61 (x1.15) | 62 (x1.17) | 55 (x1.04) | 72 (x1.36) |

Reading them:

- Per user/internal call php_profiler adds roughly 95 ns (about 155 ms over 1.6M
  calls on `calls.php`). Xdebug's profiler is 8 to 13 times slower than ours on
  the same code (up to 43 times on 7.4).
- Code that does real work between calls (`mixed.php`, `sql.php`) pays 13 to 57%.
- `php_profiler.enable=0` installs no hooks at all (ADR 0004), so a loaded but
  disabled extension is free. The "Xdebug loaded, off" column shows the same is
  true for Xdebug's off mode.
- The speedscope export is built from data already collected; its cost is within noise.
- With the default `php_profiler.trigger=always` every request is profiled. In
  production use `trigger=env` so only requests carrying the secret pay the cost.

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

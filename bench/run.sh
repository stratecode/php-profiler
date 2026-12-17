#!/bin/sh
# Overhead of php_profiler vs plain PHP and Xdebug on the stratecode/php images.
#
#   bench/run.sh 8.3 [RUNS]      (run bench/build-musl.sh 8.3 first)
#
# Prints the median wall time of the whole PHP process (startup and the
# profile write at shutdown included) for each workload and variant.
set -eu
VER="${1:?usage: run.sh PHP_VERSION [RUNS]}"
RUNS="${2:-7}"
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
SO="$ROOT/bench/.build/$VER/php_profiler.so"
[ -f "$SO" ] || { echo "missing $SO: run bench/build-musl.sh $VER"; exit 1; }

# Median wall time (ms) of the whole php process, measured from outside by time.php.
bench() { # image workload ini...
  img="$1"; wl="$2"; shift 2
  docker run -v "$SO:/ext/php_profiler.so:ro" -v "$ROOT/bench:/b:ro" --entrypoint php "$img" \
    -d xdebug.mode=off /b/time.php "$RUNS" "$@" "/b/workloads/$wl"
}

PP="-d extension=/ext/php_profiler.so -d php_profiler.enable=1 -d php_profiler.output_dir=/tmp"
printf '| workload | baseline ms | php_profiler loaded, enable=0 | php_profiler | Xdebug loaded, off | Xdebug profile |\n|---|---|---|---|---|---|\n'
for wl in calls.php mixed.php sql.php; do
  base=$(bench "stratecode/php:$VER" "$wl")
  poff=$(bench "stratecode/php:$VER" "$wl" -d extension=/ext/php_profiler.so -d php_profiler.enable=0)
  pp=$(bench "stratecode/php:$VER" "$wl" $PP)
  xoff=$(bench "stratecode/php:$VER-xdebug" "$wl" -d xdebug.mode=off)
  xprof=$(bench "stratecode/php:$VER-xdebug" "$wl" -d xdebug.mode=profile -d xdebug.start_with_request=yes -d xdebug.output_dir=/tmp)
  r() { awk -v a="$1" -v b="$base" 'BEGIN{printf "%d (x%.2f)", a, a/b}'; }
  printf '| %s | %s | %s | %s | %s | %s |\n' "$wl" "$base" "$(r "$poff")" "$(r "$pp")" "$(r "$xoff")" "$(r "$xprof")"
done

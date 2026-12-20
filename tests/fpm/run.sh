#!/bin/sh
# Real PHP-FPM test: nginx + FPM pool (8 static workers) in Docker, concurrent requests,
# then checks that every request produced exactly one consistent streamed profile.
#
#   tests/fpm/run.sh 8.3        (needs docker, cargo and libclang, like bench/build-musl.sh)
set -eu
VER="${1:?usage: run.sh PHP_VERSION}"
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
T="$ROOT/tests/fpm"
TAG="ppfpm$$"
PROF="$(mktemp -d)"
chmod 777 "$PROF"

PHP_IMAGE="php:$VER-fpm-alpine" "$ROOT/bench/build-musl.sh" "$VER" >/dev/null
SO="$ROOT/bench/.build/$VER/php_profiler.so"

docker network create "$TAG" >/dev/null
cleanup() { docker stop "$TAG-fpm" "$TAG-nginx" >/dev/null 2>&1 || true; docker network rm "$TAG" >/dev/null 2>&1 || true; }
trap cleanup EXIT

docker run -d --name "$TAG-fpm" --network "$TAG" --network-alias fpm \
  -v "$T/app:/app:ro" -v "$SO:/ext/php_profiler.so:ro" -v "$PROF:/prof" "php:$VER-fpm-alpine" sh -c '
printf "extension=/ext/php_profiler.so\nphp_profiler.enable=1\nphp_profiler.output_dir=/prof\nphp_profiler.stream=file\nphp_profiler.http_headers=x-request-id\nphp_profiler.timeline=on\nphp_profiler.timeline_min_us=100\nmemory_limit=64M\ndisplay_errors=0\n" > /usr/local/etc/php/conf.d/pp.ini
printf "[www]\npm=static\npm.max_children=8\nclear_env=no\n" > /usr/local/etc/php-fpm.d/zz-pm.conf
exec php-fpm -F' >/dev/null
docker run -d --name "$TAG-nginx" --network "$TAG" -p 127.0.0.1:0:8080 \
  -v "$T/nginx.conf:/etc/nginx/nginx.conf:ro" -v "$T/app:/app:ro" nginx:alpine >/dev/null
PORT=$(docker port "$TAG-nginx" 8080/tcp | head -1 | sed 's/.*://')

for i in $(seq 1 50); do curl -s -o /dev/null "http://127.0.0.1:$PORT/slow" && break; sleep 0.3; done
rm -f "$PROF"/*

{ for i in $(seq 1 100); do echo "/orders/$i"; done
  for i in $(seq 1 10); do echo /boom; echo /slow; done
  for i in 1 2 3; do echo /oom; done; } |
  xargs -P 8 -I{} curl -s -o /dev/null -H "x-request-id: t-{}" "http://127.0.0.1:$PORT{}"
sleep 2
# Unlike the CLI before PHP 8.2, FPM runs module shutdown after an out-of-memory fatal (checked on 7.4).
OOM=3
python3 -I "$T/check.py" "$PROF" $((120 + OOM)) "$OOM"

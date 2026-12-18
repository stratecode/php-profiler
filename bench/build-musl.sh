#!/bin/sh
# Builds php_profiler.so for the Alpine/musl images of stratecode/php.
#
#   bench/build-musl.sh 8.3          -> bench/.build/8.3/php_profiler.so
#
# Needs: docker, and on the host cargo + libclang (bindings are generated from the
# image's own PHP headers; the musl image has no libclang). The compile itself runs
# in rust:alpine, so no PHP or compiler is needed on the host.
set -eu
VER="${1:?usage: build-musl.sh PHP_VERSION (e.g. 8.3)}"
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
W="$ROOT/bench/.build/${OUT_NAME:-$VER}"
IMAGE="${PHP_IMAGE:-stratecode/php:$VER}"
BUILDER="${BUILDER:-rust:alpine}"   # e.g. rust:1-bookworm for glibc images
OUT_NAME="${OUT_NAME:-$VER}"
rm -rf "$W"; mkdir -p "$W/out"

# 1. Headers and php-config from the image the extension must load into.
cid=$(docker create "$IMAGE")
docker cp "$cid:/usr/local/include/php" "$W/include"
docker cp "$cid:/usr/local/bin/php-config" "$W/php-config"
sed -i.bak "s|^prefix=.*|prefix=$W|; s|^include_dir=.*|include_dir=$W/include|" "$W/php-config"
VERNUM=$(sh "$W/php-config" --vernum)

# 2. Bindings (host libclang), then source copy + vendored crates for the offline container build.
PHP_CONFIG="$W/php-config" CARGO_TARGET_DIR="$W/target-host" cargo build --release --lib --manifest-path "$ROOT/Cargo.toml"
# The location of build-script output differs between cargo versions (build/pkg-hash/out
# before 1.91, build/pkg/hash/out after), so search for it.
BINDINGS=$(find "$W/target-host" -name zend_bindings.rs -path '*php_profiler*' -print0 | xargs -0 ls -t | head -1)
test -n "$BINDINGS" || { echo "zend_bindings.rs not found under $W/target-host" >&2; exit 1; }
cp "$BINDINGS" "$W/bindings.rs"
mkdir -p "$W/src"
(cd "$ROOT" && git ls-files -z --cached --others --exclude-standard | xargs -0 -I{} cp --parents {} "$W/src/")
rm -f "$W/src/rust-toolchain.toml"
(cd "$ROOT" && cargo vendor "$W/vendor" >/dev/null)
mkdir -p "$W/src/.cargo"
printf '[source.crates-io]\nreplace-with = "vendored"\n[source.vendored]\ndirectory = "/vendor"\n' > "$W/src/.cargo/config.toml"

# 3. Compile in Alpine.
docker run -v "$W/src:/src" -v "$W/vendor:/vendor:ro" -v "$W/include:/inc:ro" -v "$W/bindings.rs:/bindings.rs:ro" \
  -v "$W/out:/out" -e PHP_PROFILER_BINDINGS=/bindings.rs -e PHP_PROFILER_VERNUM="$VERNUM" -w /src --entrypoint sh "$BUILDER" -c '
set -e
cargo build --release --lib --offline
INC="-I/inc -I/inc/main -I/inc/TSRM -I/inc/Zend -I/inc/ext"
gcc -fPIC -O2 -DCOMPILE_DL_PHP_PROFILER=1 -DZEND_ENABLE_STATIC_TSRMLS_CACHE=1 $INC -Iext -c ext/php_profiler.c -o /out/php_profiler.o
gcc -shared -static-libgcc -o /out/php_profiler.so /out/php_profiler.o target/release/libphp_profiler.a'
cp "$W/out/php_profiler.so" "$W/php_profiler.so"
echo "built $W/php_profiler.so (PHP $VERNUM, builder $BUILDER)"

# Builds the Rust static library before the PHP module is linked.
# cargo is incremental, so always invoking it is cheap.
.PHONY: php-profiler-cargo-build
php-profiler-cargo-build:
	cd $(srcdir) && PHP_CONFIG="$(PHP_PROFILER_PHP_CONFIG)" CARGO_TARGET_DIR="$(builddir)/target" \
		$(PHP_PROFILER_CARGO) build $(PHP_PROFILER_CARGO_PROFILE_FLAG) --lib

$(PHP_PROFILER_RUST_LIB): php-profiler-cargo-build

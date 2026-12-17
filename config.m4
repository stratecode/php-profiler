dnl config.m4 for php_profiler
dnl
dnl Build flow (driven by phpize / PIE):
dnl   phpize && ./configure && make
dnl `make` first runs `cargo build` (see Makefile.frag) to produce the Rust
dnl static library, then compiles the C shim in ext/ and links both into
dnl modules/php_profiler.so.

PHP_ARG_ENABLE([php-profiler],
  [whether to enable php_profiler support],
  [AS_HELP_STRING([--enable-php-profiler], [Enable php_profiler support])],
  [yes])

PHP_ARG_WITH([php-profiler-cargo],
  [path to the cargo binary],
  [AS_HELP_STRING([--with-php-profiler-cargo=PATH], [Path to cargo (default: search PATH)])],
  [no], [no])

PHP_ARG_ENABLE([php-profiler-rust-debug],
  [whether to build the Rust code in debug mode],
  [AS_HELP_STRING([--enable-php-profiler-rust-debug], [Build Rust in debug mode (slow)])],
  [no], [no])

if test "$PHP_PHP_PROFILER" != "no"; then
  if test "$PHP_PHP_PROFILER_CARGO" != "no"; then
    PHP_PROFILER_CARGO="$PHP_PHP_PROFILER_CARGO"
  else
    AC_PATH_PROG([PHP_PROFILER_CARGO], [cargo], [no], [$PATH:$HOME/.cargo/bin])
  fi
  if test "$PHP_PROFILER_CARGO" = "no" || test ! -x "$PHP_PROFILER_CARGO"; then
    AC_MSG_ERROR([cargo not found. Install Rust from https://rustup.rs or pass --with-php-profiler-cargo=PATH. Prebuilt binaries are available through PIE for supported platforms.])
  fi

  if test "$PHP_PHP_PROFILER_RUST_DEBUG" = "yes"; then
    PHP_PROFILER_CARGO_PROFILE_FLAG=""
    PHP_PROFILER_CARGO_PROFILE_DIR="debug"
  else
    PHP_PROFILER_CARGO_PROFILE_FLAG="--release"
    PHP_PROFILER_CARGO_PROFILE_DIR="release"
  fi

  PHP_PROFILER_RUST_LIB="\$(builddir)/target/$PHP_PROFILER_CARGO_PROFILE_DIR/libphp_profiler.a"

  dnl Link the Rust static library (plus the system libs Rust's std needs).
  PHP_PROFILER_SHARED_LIBADD="$PHP_PROFILER_RUST_LIB -lpthread -ldl -lm"
  PHP_PROFILER_SHARED_DEPENDENCIES="$PHP_PROFILER_RUST_LIB"

  PHP_PROFILER_PHP_CONFIG="$PHP_CONFIG"
  PHP_SUBST([PHP_PROFILER_PHP_CONFIG])
  PHP_SUBST([PHP_PROFILER_CARGO])
  PHP_SUBST([PHP_PROFILER_CARGO_PROFILE_FLAG])
  PHP_SUBST([PHP_PROFILER_RUST_LIB])
  PHP_SUBST([PHP_PROFILER_SHARED_LIBADD])
  PHP_SUBST([PHP_PROFILER_SHARED_DEPENDENCIES])

  PHP_NEW_EXTENSION([php_profiler], [ext/php_profiler.c], [$ext_shared],, [-DZEND_ENABLE_STATIC_TSRMLS_CACHE=1])
  PHP_ADD_BUILD_DIR([$ext_builddir/ext])
  PHP_ADD_MAKEFILE_FRAGMENT
fi

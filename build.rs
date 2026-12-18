//! Generates Rust bindings for the Zend Engine headers of the PHP version we
//! are building against, and exposes `cfg` flags so code can branch per version.
//!
//! The PHP installation is discovered through `php-config` (override with the
//! `PHP_CONFIG` environment variable, e.g. `PHP_CONFIG=/usr/bin/php-config7.4`).
//!
//! Cross-builds where libclang is not available (for example Alpine/musl
//! containers) can skip bindgen: set `PHP_PROFILER_BINDINGS` to a
//! `zend_bindings.rs` generated earlier for the same PHP version and
//! `PHP_PROFILER_VERNUM` to its `PHP_VERSION_ID`. See docs/BENCHMARKS.md.

use std::{env, path::PathBuf, process::Command};

/// Minimum supported PHP version (PHP_VERSION_ID).
const MIN_PHP: u64 = 70400;

fn pregenerated() -> Option<(PathBuf, u64)> {
    let b = env::var("PHP_PROFILER_BINDINGS").ok()?;
    let v = env::var("PHP_PROFILER_VERNUM")
        .expect("PHP_PROFILER_BINDINGS also needs PHP_PROFILER_VERNUM")
        .parse()
        .expect("invalid PHP_PROFILER_VERNUM");
    Some((PathBuf::from(b), v))
}

fn php_config(arg: &str) -> String {
    let bin = env::var("PHP_CONFIG").unwrap_or_else(|_| "php-config".into());
    let out = Command::new(&bin)
        .arg(arg)
        .output()
        .unwrap_or_else(|e| panic!("failed to run `{bin} {arg}`: {e}. Is php-dev installed?"));
    assert!(out.status.success(), "`{bin} {arg}` failed");
    String::from_utf8(out.stdout).unwrap().trim().to_string()
}

fn main() {
    println!("cargo:rerun-if-changed=src/ffi/wrapper.h");
    println!("cargo:rerun-if-env-changed=PHP_CONFIG");
    println!("cargo:rerun-if-env-changed=PHP_PROFILER_BINDINGS");
    println!("cargo:rerun-if-env-changed=PHP_PROFILER_VERNUM");

    let pre = pregenerated();
    let vernum: u64 = match &pre {
        Some((_, v)) => *v,
        None => php_config("--vernum").parse().expect("invalid --vernum"),
    };
    assert!(
        vernum >= MIN_PHP,
        "PHP {vernum} is not supported; minimum is {MIN_PHP}"
    );

    // Version-specific cfg flags. Declare every flag for `check-cfg`.
    println!("cargo::rustc-check-cfg=cfg(php7, php8, php_observer_api, php_observer_internal, php_has_fibers)");
    println!(
        "cargo:rustc-cfg={}",
        if vernum < 80000 { "php7" } else { "php8" }
    );
    if vernum >= 80000 {
        // Zend Observer API (zend_observer.h) is available from PHP 8.0.
        println!("cargo:rustc-cfg=php_observer_api");
    }
    if vernum >= 80200 {
        // From 8.2, observer handlers are also called for internal functions.
        println!("cargo:rustc-cfg=php_observer_internal");
    }
    if vernum >= 80100 {
        println!("cargo:rustc-cfg=php_has_fibers");
    }
    println!("cargo:rustc-env=PHP_PROFILER_BUILT_FOR_PHP={vernum}");

    let out = PathBuf::from(env::var("OUT_DIR").unwrap()).join("zend_bindings.rs");
    if let Some((path, _)) = pre {
        println!("cargo:rerun-if-changed={}", path.display());
        std::fs::copy(&path, &out).expect("cannot copy pre-generated bindings");
        return;
    }

    let includes: Vec<String> = php_config("--includes")
        .split_whitespace()
        .map(str::to_string)
        .collect();

    let mut builder = bindgen::Builder::default()
        .header("src/ffi/wrapper.h")
        .clang_args(&includes)
        .allowlist_function("php_info_print_table_.*")
        .allowlist_function("zend_memory_usage|zend_memory_peak_usage|zend_gc_get_status|zend_read_property|zend_hash_index_find")
        .allowlist_var("zend_compile_file|gc_collect_cycles")
        .allowlist_function("execute_ex|execute_internal")
        .allowlist_var("zend_execute_ex|zend_execute_internal")
        .allowlist_type("zend_module_entry|zend_execute_data|zend_function|zend_op_array|zend_string|zend_class_entry|zend_object|zval|zend_gc_status|zend_file_handle|zend_array|HashTable|zend_resource")
        .allowlist_var("IS_UNDEF|IS_NULL|IS_FALSE|IS_TRUE|IS_LONG|IS_STRING|IS_ARRAY|IS_OBJECT|IS_RESOURCE")
        .allowlist_var("PHP_VERSION_ID|ZEND_MODULE_API_NO|ZEND_DEBUG|ZTS")
        .allowlist_var("ZEND_INTERNAL_FUNCTION|ZEND_USER_FUNCTION|ZEND_EVAL_CODE")
        .derive_default(true)
        .layout_tests(false);
    if vernum >= 80000 {
        builder = builder
            .allowlist_function("zend_observer_fcall_register")
            .allowlist_type("zend_observer_fcall_.*");
    }
    if vernum >= 80100 {
        builder = builder
            .allowlist_function("zend_observer_fiber_switch_register")
            .allowlist_type("zend_observer_fiber_switch_handler|zend_fiber_context");
    }
    let bindings = builder
        .generate()
        .expect("bindgen failed to generate Zend bindings");

    bindings
        .write_to_file(out)
        .expect("could not write bindings");
}

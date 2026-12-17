/*
 * Thin C shim: the only C in the project.
 *
 * The Zend module ABI (zend_module_entry layout, STANDARD_MODULE_HEADER,
 * ZEND_MODULE_BUILD_ID, ZTS globals) is expressed through C macros that change
 * between PHP versions. Letting the C preprocessor resolve them keeps the Rust
 * side free of per-version struct-layout hacks. Everything here forwards to Rust.
 * See docs/adr/0002-thin-c-shim.md.
 */
#ifdef HAVE_CONFIG_H
#include "config.h"
#endif

#include "php.h"
#include "php_ini.h"
#include "SAPI.h"
#include "ext/standard/info.h"
#include "php_php_profiler.h"

/*
 * INI settings. They are only declared here; their meaning is implemented in
 * Rust (src/config.rs), which receives the raw strings.
 */
PHP_INI_BEGIN()
    PHP_INI_ENTRY("php_profiler.enable", "0", PHP_INI_SYSTEM, NULL)
    PHP_INI_ENTRY("php_profiler.output_dir", "/tmp", PHP_INI_ALL, NULL)
    PHP_INI_ENTRY("php_profiler.trigger", "always", PHP_INI_ALL, NULL)
    PHP_INI_ENTRY("php_profiler.trigger_value", "", PHP_INI_ALL, NULL)
    PHP_INI_ENTRY("php_profiler.sql", "1", PHP_INI_ALL, NULL)
    PHP_INI_ENTRY("php_profiler.sql_literals", "redact", PHP_INI_ALL, NULL)
    PHP_INI_ENTRY("php_profiler.sql_repeat_threshold", "5", PHP_INI_ALL, NULL)
    PHP_INI_ENTRY("php_profiler.io", "1", PHP_INI_ALL, NULL)
    PHP_INI_ENTRY("php_profiler.speedscope", "0", PHP_INI_ALL, NULL)
PHP_INI_END()

static PHP_MINIT_FUNCTION(php_profiler)
{
    REGISTER_INI_ENTRIES();
    return php_profiler_rs_minit(type, module_number, INI_STR("php_profiler.enable")) == 0
        ? SUCCESS : FAILURE;
}

static PHP_MSHUTDOWN_FUNCTION(php_profiler)
{
    UNREGISTER_INI_ENTRIES();
    return php_profiler_rs_mshutdown(type, module_number) == 0 ? SUCCESS : FAILURE;
}

static PHP_RINIT_FUNCTION(php_profiler)
{
#if defined(ZTS) && defined(COMPILE_DL_PHP_PROFILER)
    ZEND_TSRMLS_CACHE_UPDATE();
#endif
    return php_profiler_rs_rinit(type, module_number,
                                 INI_STR("php_profiler.trigger"),
                                 INI_STR("php_profiler.trigger_value"),
                                 INI_STR("php_profiler.output_dir"),
                                 INI_STR("php_profiler.sql"),
                                 INI_STR("php_profiler.sql_literals"),
                                 INI_STR("php_profiler.sql_repeat_threshold"),
                                 INI_STR("php_profiler.io"),
                                 INI_STR("php_profiler.speedscope"),
                                 SG(request_info).cookie_data,
                                 SG(request_info).query_string) == 0
        ? SUCCESS : FAILURE;
}

static PHP_RSHUTDOWN_FUNCTION(php_profiler)
{
    return php_profiler_rs_rshutdown(type, module_number) == 0 ? SUCCESS : FAILURE;
}

static PHP_MINFO_FUNCTION(php_profiler)
{
    php_profiler_rs_minfo(zend_module);
}

zend_module_entry php_profiler_module_entry = {
    STANDARD_MODULE_HEADER,
    "php_profiler",
    NULL, /* functions */
    PHP_MINIT(php_profiler),
    PHP_MSHUTDOWN(php_profiler),
    PHP_RINIT(php_profiler),
    PHP_RSHUTDOWN(php_profiler),
    PHP_MINFO(php_profiler),
    NULL, /* version: filled from Rust in get_module() */
    STANDARD_MODULE_PROPERTIES
};

#ifdef COMPILE_DL_PHP_PROFILER
# ifdef ZTS
ZEND_TSRMLS_CACHE_DEFINE()
# endif
ZEND_DLEXPORT zend_module_entry *get_module(void)
{
    /* Single source of truth for the version: Cargo.toml. */
    php_profiler_module_entry.version = php_profiler_rs_version();
    return &php_profiler_module_entry;
}
#endif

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
    PHP_INI_ENTRY("php_profiler.stream", "", PHP_INI_ALL, NULL)
    PHP_INI_ENTRY("php_profiler.stream_max", "0", PHP_INI_ALL, NULL)
    PHP_INI_ENTRY("php_profiler.http_headers", "", PHP_INI_ALL, NULL)
    PHP_INI_ENTRY("php_profiler.http_query", "off", PHP_INI_ALL, NULL)
    PHP_INI_ENTRY("php_profiler.sample_rate", "1", PHP_INI_ALL, NULL)
    PHP_INI_ENTRY("php_profiler.min_wall_ms", "0", PHP_INI_ALL, NULL)
    PHP_INI_ENTRY("php_profiler.max_paths", "200000", PHP_INI_ALL, NULL)
    PHP_INI_ENTRY("php_profiler.timeline", "off", PHP_INI_ALL, NULL)
    PHP_INI_ENTRY("php_profiler.timeline_min_us", "200", PHP_INI_ALL, NULL)
    PHP_INI_ENTRY("php_profiler.timeline_max_calls", "2000", PHP_INI_ALL, NULL)
    PHP_INI_ENTRY("php_profiler.max_files", "0", PHP_INI_ALL, NULL)
PHP_INI_END()

/*
 * Value of $_SERVER[key] when it is a string, for the Rust HTTP capture.
 * auto_globals_jit may not have built $_SERVER yet, so ask the engine to.
 */
const char *php_profiler_server_var(const char *key)
{
    zval *arr, *val;

    zend_is_auto_global_str("_SERVER", sizeof("_SERVER") - 1);
    arr = &PG(http_globals)[TRACK_VARS_SERVER];
    if (Z_TYPE_P(arr) != IS_ARRAY) {
        return NULL;
    }
    val = zend_hash_str_find(Z_ARRVAL_P(arr), key, strlen(key));
    if (val == NULL || Z_TYPE_P(val) != IS_STRING) {
        return NULL;
    }
    return Z_STRVAL_P(val);
}

/* php_profiler_set_route(string $template): void */
ZEND_BEGIN_ARG_INFO_EX(arginfo_php_profiler_set_route, 0, 0, 1)
    ZEND_ARG_INFO(0, template)
ZEND_END_ARG_INFO()

static PHP_FUNCTION(php_profiler_set_route)
{
    char *route;
    size_t len;

    if (zend_parse_parameters(ZEND_NUM_ARGS(), "s", &route, &len) == FAILURE) {
        return;
    }
    php_profiler_rs_set_route(route);
}

static const zend_function_entry php_profiler_functions[] = {
    PHP_FE(php_profiler_set_route, arginfo_php_profiler_set_route)
    PHP_FE_END
};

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
                                 SG(request_info).cookie_data,
                                 SG(request_info).query_string,
                                 INI_STR("php_profiler.stream"),
                                 INI_STR("php_profiler.stream_max"),
                                 INI_STR("php_profiler.http_headers"),
                                 INI_STR("php_profiler.http_query"),
                                 INI_STR("php_profiler.sample_rate"),
                                 INI_STR("php_profiler.min_wall_ms"),
                                 INI_STR("php_profiler.max_paths"),
                                 INI_STR("php_profiler.max_files"),
                                 INI_STR("php_profiler.timeline"),
                                 INI_STR("php_profiler.timeline_min_us"),
                                 INI_STR("php_profiler.timeline_max_calls")) == 0
        ? SUCCESS : FAILURE;
}

/* Last error when it was fatal (the request ended on it), else NULL/0. */
static const char *php_profiler_fatal(int *type, const char **file, int *line)
{
    int t = PG(last_error_type);
    *type = 0;
    *file = NULL;
    *line = 0;
    if (!(t & (E_ERROR | E_CORE_ERROR | E_COMPILE_ERROR)) || PG(last_error_message) == NULL) {
        return NULL;
    }
    *type = t;
    *line = (int) PG(last_error_lineno);
    /* last_error_message is a zend_string since 8.0, last_error_file since 8.1. */
#if PHP_VERSION_ID >= 80100
    *file = PG(last_error_file) ? ZSTR_VAL(PG(last_error_file)) : NULL;
#else
    *file = PG(last_error_file);
#endif
#if PHP_VERSION_ID >= 80000
    return ZSTR_VAL(PG(last_error_message));
#else
    return PG(last_error_message);
#endif
}

static PHP_RSHUTDOWN_FUNCTION(php_profiler)
{
    int err_type, err_line;
    const char *err_file;
    const char *err_msg = php_profiler_fatal(&err_type, &err_file, &err_line);

    return php_profiler_rs_rshutdown(type, module_number,
                                     SG(request_info).request_method,
                                     SG(request_info).request_uri,
                                     SG(request_info).query_string,
                                     (long) SG(sapi_headers).http_response_code,
                                     (long) SG(request_info).content_length,
                                     (long) PG(memory_limit),
                                     err_type, err_msg, err_file, err_line) == 0
        ? SUCCESS : FAILURE;
}

static PHP_MINFO_FUNCTION(php_profiler)
{
    php_profiler_rs_minfo(zend_module);
}

zend_module_entry php_profiler_module_entry = {
    STANDARD_MODULE_HEADER,
    "php_profiler",
    php_profiler_functions,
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

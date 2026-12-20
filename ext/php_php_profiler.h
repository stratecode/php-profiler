#ifndef PHP_PHP_PROFILER_H
#define PHP_PHP_PROFILER_H

extern zend_module_entry php_profiler_module_entry;
#define phpext_php_profiler_ptr &php_profiler_module_entry

/* Implemented in Rust (src/lib.rs). */
const char *php_profiler_rs_version(void);
int php_profiler_rs_minit(int type, int module_number, const char *enable);
int php_profiler_rs_mshutdown(int type, int module_number);
int php_profiler_rs_rinit(int type, int module_number, const char *trigger,
                          const char *trigger_value, const char *output_dir,
                          const char *sql, const char *sql_literals,
                          const char *sql_repeat_threshold, const char *io,
                          const char *cookie, const char *query,
                          const char *stream, const char *stream_max,
                          const char *http_headers, const char *http_query,
                          const char *sample_rate, const char *min_wall_ms,
                          const char *max_paths, const char *max_files,
                          const char *timeline, const char *timeline_min_us,
                          const char *timeline_max_calls);
int php_profiler_rs_rshutdown(int type, int module_number,
                              const char *method, const char *uri,
                              const char *query, long status,
                              long content_length, long memory_limit,
                              int err_type, const char *err_msg,
                              const char *err_file, int err_line);
void php_profiler_rs_set_route(const char *route);
void php_profiler_rs_minfo(zend_module_entry *zend_module);

#endif

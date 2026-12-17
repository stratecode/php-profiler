/*
 * Headers exposed to Rust through bindgen.
 * Keep this list minimal: every header added here increases build time and
 * the surface that can break between PHP versions.
 */
#include "php.h"
#include "php_ini.h"
#include "ext/standard/info.h"
#include "zend_API.h"
#include "zend_compile.h"
#include "zend_execute.h"
#include "zend_modules.h"
#include "zend_gc.h"
#if PHP_VERSION_ID >= 80000
#include "zend_observer.h"
#endif

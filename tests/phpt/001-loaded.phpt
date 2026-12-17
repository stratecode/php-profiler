--TEST--
php_profiler is loaded and reports its version
--EXTENSIONS--
php_profiler
--FILE--
<?php
var_dump(extension_loaded('php_profiler'));
var_dump(is_string(phpversion('php_profiler')) && phpversion('php_profiler') !== '');
--EXPECT--
bool(true)
bool(true)

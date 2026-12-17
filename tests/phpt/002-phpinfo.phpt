--TEST--
php_profiler renders its phpinfo() section
--EXTENSIONS--
php_profiler
--FILE--
<?php
ob_start();
phpinfo(INFO_MODULES);
$info = ob_get_clean();
var_dump(strpos($info, 'php_profiler support => enabled') !== false);
--EXPECT--
bool(true)

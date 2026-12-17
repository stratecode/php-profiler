--TEST--
With php_profiler.enable=0 nothing is written and the script behaves normally
--SKIPIF--
<?php if (!extension_loaded('php_profiler')) die('skip'); ?>
--FILE--
<?php
require __DIR__ . '/inc/profile.inc';
$r = pp_run(__DIR__ . '/fixtures/basic.php', [], [], false);
echo $r['out'];
var_dump($r['code'], count($r['files']));
pp_rmdir($r['dir']);
--EXPECT--
done
int(0)
int(0)

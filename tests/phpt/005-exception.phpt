--TEST--
Exceptions unwinding through several frames keep the call tree consistent
--SKIPIF--
<?php if (!extension_loaded('php_profiler')) die('skip'); ?>
--FILE--
<?php
require __DIR__ . '/inc/profile.inc';
$r = pp_run(__DIR__ . '/fixtures/exception.php');
echo $r['out'];
$p = pp_parse($r['files'][0]);
$f = $p['fns'];
var_dump($f['outer']['calls'], $f['middle']['calls'], $f['thrower']['calls']);
var_dump($f['outer']['callees']['middle'], $f['middle']['callees']['thrower']);
var_dump(pp_consistent($p));
pp_rmdir($r['dir']);
--EXPECT--
caught
int(1)
int(1)
int(1)
int(1)
int(1)
bool(true)

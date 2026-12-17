--TEST--
exit() inside nested calls still produces a complete profile
--SKIPIF--
<?php if (!extension_loaded('php_profiler')) die('skip'); ?>
--FILE--
<?php
require __DIR__ . '/inc/profile.inc';
$r = pp_run(__DIR__ . '/fixtures/exit.php');
echo $r['out'];
var_dump(count($r['files']));
$p = pp_parse($r['files'][0]);
$f = $p['fns'];
var_dump(isset($f['top'], $f['deep'], $f['{main}']));
var_dump($f['top']['callees']['deep']);
var_dump(pp_consistent($p));
pp_rmdir($r['dir']);
--EXPECT--
bye
int(1)
bool(true)
int(1)
bool(true)

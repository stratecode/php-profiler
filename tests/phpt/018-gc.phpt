--TEST--
GC: automatic and explicit collections are counted with the time spent in the collector
--SKIPIF--
<?php if (!extension_loaded('php_profiler')) die('skip'); ?>
--FILE--
<?php
require __DIR__ . '/inc/profile.inc';
$r = pp_run(__DIR__ . '/fixtures/gc_cycles.php');
echo $r['out'];
$d = pp_json_decode($r['memory'][0]);
$gc = $d['gc'];
// 25000 cycles with the default 10001-root threshold: at least two automatic runs, plus the explicit one
var_dump($gc['runs'] >= 3);
var_dump($gc['collected'] >= 20000);
var_dump($gc['time_ns'] > 0);
pp_rmdir($r['dir']);
--EXPECT--
done
bool(true)
bool(true)
bool(true)

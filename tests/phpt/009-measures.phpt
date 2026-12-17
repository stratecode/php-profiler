--TEST--
Time (ns) and memory (bytes) magnitudes are plausible
--SKIPIF--
<?php if (!extension_loaded('php_profiler')) die('skip'); ?>
--FILE--
<?php
require __DIR__ . '/inc/profile.inc';
$r = pp_run(__DIR__ . '/fixtures/measure.php');
echo $r['out'];
$f = pp_parse($r['files'][0])['fns'];
// usleep(30000) = 30 ms; allow scheduler slack but require at least 25 ms and below 5 s.
var_dump($f['usleep']['self_time'] >= 25_000_000 && $f['usleep']['self_time'] < 5_000_000_000);
// range(1, 200000) allocates well over 1 MB.
var_dump($f['range']['self_mem'] > 1_000_000);
pp_rmdir($r['dir']);
--EXPECT--
200000
bool(true)
bool(true)

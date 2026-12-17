--TEST--
Recursion and generators are recorded; includes are attributed to their caller; profile stays consistent
--SKIPIF--
<?php if (!extension_loaded('php_profiler')) die('skip'); ?>
--FILE--
<?php
require __DIR__ . '/inc/profile.inc';

$r = pp_run(__DIR__ . '/fixtures/recursion.php');
echo $r['out'];
$p = pp_parse($r['files'][0]);
var_dump($p['fns']['fact']['calls']);   // 5 recursive calls
var_dump(isset($p['fns']['gen']));
var_dump(pp_consistent($p));
pp_rmdir($r['dir']);

$r = pp_run(__DIR__ . '/fixtures/include.php');
echo $r['out'];
$p = pp_parse($r['files'][0]);
// Executing an included file is not a frame (same on every PHP version): the
// function defined in the included file is attributed to its caller.
var_dump(count(array_filter(array_keys($p['fns']), function ($n) { return strpos($n, 'include') === 0; })));
var_dump($p['fns']['from_include']['calls']);
var_dump($p['fns']['{main}']['callees']['from_include']);
var_dump(pp_consistent($p));
pp_rmdir($r['dir']);
--EXPECT--
120
012
int(5)
bool(true)
bool(true)
42
int(0)
int(1)
int(1)
bool(true)

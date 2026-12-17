--TEST--
Fibers: every fiber keeps its own call stack, so calls after a resume stay under their real caller
--SKIPIF--
<?php
if (!extension_loaded('php_profiler')) die('skip');
if (PHP_VERSION_ID < 80100) die('skip needs fibers (PHP 8.1+)');
?>
--FILE--
<?php
require __DIR__ . '/inc/profile.inc';
$r = pp_run(__DIR__ . '/fixtures/fibers.php');
echo $r['out'];
$p = pp_parse($r['files'][0]);
$f = $p['fns'];
var_dump($f['work']['calls']);                       // 4 in main + 4 in task + 4 in inner
var_dump($f['{main}']['callees']['main']);
var_dump($f['main']['callees']['work']);
var_dump($f['task']['callees']['work']);              // work(1000) and work(500), once per fiber
var_dump($f['task']['callees']['inner']);
var_dump($f['inner']['callees']['work']);             // work(2000) and work(3000), once per fiber
var_dump($f['inner']['callees']['Fiber::suspend']);
var_dump(isset($f['Fiber::resume']['callees']['work']));   // not misattributed after a resume
var_dump(isset($f['Fiber::resume']['callees']['inner']));
var_dump(pp_consistent($p));
pp_rmdir($r['dir']);
--EXPECT--
done
int(12)
int(1)
int(4)
int(4)
int(2)
int(4)
int(2)
bool(false)
bool(false)
bool(true)

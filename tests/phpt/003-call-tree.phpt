--TEST--
Call tree: functions, methods, closures and internal functions are recorded with call counts
--SKIPIF--
<?php if (!extension_loaded('php_profiler')) die('skip'); ?>
--FILE--
<?php
require __DIR__ . '/inc/profile.inc';
$r = pp_run(__DIR__ . '/fixtures/basic.php');
echo $r['out'];
var_dump(count($r['files']));
$p = pp_parse($r['files'][0]);
$f = $p['fns'];
var_dump(isset($f['{main}']));
var_dump($f['Svc::make']['calls'], $f['Svc::run']['calls'], $f['mid']['calls'], $f['leaf']['calls']);
var_dump($f['str_repeat']['calls'], $f['strtoupper']['calls']);
// PHP < 8.4 names closures "{closure}"; 8.4+ uses "{closure:file:line}".
var_dump(pp_calls_prefixed($p, '{closure'));
var_dump($f['{main}']['callees']['Svc::make'], $f['{main}']['callees']['Svc::run']);
var_dump($f['mid']['callees']['leaf']);
var_dump(pp_consistent($p));
pp_rmdir($r['dir']);
--EXPECT--
done
int(1)
bool(true)
int(1)
int(1)
int(1)
int(4)
int(4)
int(4)
int(1)
int(1)
int(1)
int(3)
bool(true)

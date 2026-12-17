--TEST--
php_profiler.trigger=env profiles only requests carrying the secret
--SKIPIF--
<?php if (!extension_loaded('php_profiler')) die('skip'); ?>
--FILE--
<?php
require __DIR__ . '/inc/profile.inc';
$ini = ['php_profiler.trigger' => 'env', 'php_profiler.trigger_value' => 's3cret'];
$script = __DIR__ . '/fixtures/basic.php';

$a = pp_run($script, $ini);                                         // no env var
$b = pp_run($script, $ini, ['PHP_PROFILER_TRIGGER' => 'wrong']);    // wrong secret
$c = pp_run($script, $ini, ['PHP_PROFILER_TRIGGER' => 's3cret']);   // right secret
$d = pp_run($script, ['php_profiler.trigger' => 'env'], ['PHP_PROFILER_TRIGGER' => '']); // empty secret
var_dump(count($a['files']), count($b['files']), count($c['files']), count($d['files']));
foreach ([$a, $b, $c, $d] as $r) { pp_rmdir($r['dir']); }
--EXPECT--
int(0)
int(0)
int(1)
int(0)

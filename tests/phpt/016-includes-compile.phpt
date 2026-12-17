--TEST--
Includes: compilation shows as a compile: node under the including function; no node when nothing is compiled
--SKIPIF--
<?php if (!extension_loaded('php_profiler')) die('skip'); ?>
--FILE--
<?php
require __DIR__ . '/inc/profile.inc';
$r = pp_run(__DIR__ . '/fixtures/compile_include.php');
echo $r['out'];
$p = pp_parse($r['files'][0]);
$compile = array_values(array_filter(array_keys($p['fns']), function ($n) { return strpos($n, 'compile: ') === 0; }));
var_dump(count($compile));
var_dump(substr($compile[0], -strlen('compile_included.inc')) === 'compile_included.inc');
// compiled once (the require_once is a no-op), under loader(), not under {main}
var_dump($p['fns'][$compile[0]]['calls']);
var_dump(isset($p['fns']['loader']['callees'][$compile[0]]));
var_dump(isset($p['fns']['{main}']['callees'][$compile[0]]));
var_dump(pp_consistent($p));
pp_rmdir($r['dir']);
--EXPECT--
done
int(1)
bool(true)
int(1)
bool(true)
bool(false)
bool(true)

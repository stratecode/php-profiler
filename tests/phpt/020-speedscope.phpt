--TEST--
speedscope export: opt-in, valid frame references, total weight matches the cachegrind summary
--SKIPIF--
<?php if (!extension_loaded('php_profiler')) die('skip'); ?>
--FILE--
<?php
require __DIR__ . '/inc/profile.inc';

// off by default
$r = pp_run(__DIR__ . '/fixtures/recursion.php');
var_dump(count($r['speedscope']));
pp_rmdir($r['dir']);

$r = pp_run(__DIR__ . '/fixtures/recursion.php', ['php_profiler.speedscope' => '1']);
echo $r["out"];
var_dump(count($r['speedscope']));
$d = pp_json_decode($r['speedscope'][0]);
$prof = $d['profiles'][0];
var_dump($prof['type'], $prof['unit']);
var_dump(count($prof['samples']) === count($prof['weights']));
$nframes = count($d['shared']['frames']);
$ok = true;
foreach ($prof['samples'] as $stack) {
    foreach ($stack as $i) {
        $ok = $ok && is_int($i) && $i >= 0 && $i < $nframes;
    }
}
var_dump($ok);
$names = array_column($d['shared']['frames'], 'name');
var_dump(in_array('{main}', $names, true), in_array('fact', $names, true));
// every stack starts at the root
$roots = array_unique(array_map(function ($s) use ($names) { return $names[$s[0]]; }, $prof['samples']));
var_dump($roots);
// total weight equals total exclusive time (cachegrind summary), within rounding of tiny paths
$p = pp_parse($r['files'][0]);
$sum = array_sum($prof['weights']);
var_dump(abs($sum - $p['summary'][0]) <= max(50, $p['summary'][0] * 0.01));
pp_rmdir($r['dir']);
--EXPECT--
int(0)
120
012
int(1)
string(7) "sampled"
string(11) "nanoseconds"
bool(true)
bool(true)
bool(true)
bool(true)
array(1) {
  [0]=>
  string(6) "{main}"
}
bool(true)

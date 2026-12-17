--TEST--
Memory report: per-function peak sees allocations freed before return; request totals are present
--SKIPIF--
<?php if (!extension_loaded('php_profiler')) die('skip'); ?>
--FILE--
<?php
require __DIR__ . '/inc/profile.inc';
$r = pp_run(__DIR__ . '/fixtures/memory_peak.php');
echo $r['out'];
var_dump(count($r['memory']));
$d = pp_json_decode($r['memory'][0]);
$by = [];
foreach ($d['functions_by_peak'] as $f) {
    $by[$f['function']] = $f;
}
// range(1, 200000) needs more than 1.5 MB on every supported version, and it
// is freed again before spike() returns, so only the peak shows it.
var_dump($by['spike']['peak_bytes'] > 1500000);
var_dump($by['spike']['calls']);
var_dump(isset($by['calm']));              // zero growth is not listed
var_dump($by['{main}']['peak_bytes'] >= $by['spike']['peak_bytes']);
$m = $d['memory'];
var_dump($m['peak_bytes'] > 1500000, $m['end_bytes'] > 0, $m['real_peak_bytes'] >= $m['real_end_bytes']);
// the call tree itself is still consistent
$p = pp_parse($r['files'][0]);
var_dump(pp_consistent($p));
pp_rmdir($r['dir']);
--EXPECT--
int(1)
bool(true)
int(2)
bool(false)
bool(true)
bool(true)
bool(true)
bool(true)
bool(true)

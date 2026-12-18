--TEST--
Limits: sample_rate (secret triggers bypass it), min_wall_ms and max_paths
--SKIPIF--
<?php
if (!extension_loaded('php_profiler')) die('skip');
if (!function_exists('proc_open')) die('skip needs proc_open');
?>
--FILE--
<?php
require __DIR__ . '/inc/profile.inc';

function run(array $ini, array $env = []): array
{
    $r = pp_run(__DIR__ . '/fixtures/limits.php', $ini + ['php_profiler.stream' => 'file'], $env);
    $streams = glob($r['dir'] . '/stacks.*.ndjson');
    $req = null;
    if ($streams) {
        foreach (pp_json_lines(file_get_contents($streams[0])) as $m) {
            if ($m['type'] === 'request') $req = $m;
        }
    }
    $out = ['files' => count($r['files']), 'stream' => count($streams), 'req' => $req];
    pp_rmdir($r['dir']);
    return $out;
}

$all = run([]);
echo "default: files=$all[files] stream=$all[stream] truncated=", var_export(isset($all['req']['truncated']), true), "\n";
$none = run(['php_profiler.sample_rate' => '0']);
echo "rate 0: files=$none[files] stream=$none[stream]\n";
$secret = run(['php_profiler.sample_rate' => '0', 'php_profiler.trigger' => 'always,env', 'php_profiler.trigger_value' => 'k'], ['PHP_PROFILER_TRIGGER' => 'k']);
echo "rate 0 + secret: files=$secret[files]\n";
$bad = run(['php_profiler.sample_rate' => 'abc']);
echo "rate invalid: files=$bad[files]\n";
$fast = run(['php_profiler.min_wall_ms' => '60000']);
echo "min_wall 60s: files=$fast[files] stream=$fast[stream]\n";
$cap = run(['php_profiler.max_paths' => '3']);
echo "max_paths 3: truncated=", var_export($cap['req']['truncated'] ?? false, true),
    " same_wall_ns_order=", var_export($cap['req']['wall_ns'] > 0, true), "\n";
?>
--EXPECT--
default: files=1 stream=1 truncated=false
rate 0: files=0 stream=0
rate 0 + secret: files=1
rate invalid: files=1
min_wall 60s: files=0 stream=0
max_paths 3: truncated=true same_wall_ns_order=true

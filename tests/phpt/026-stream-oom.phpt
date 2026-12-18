--TEST--
Stream export: an out-of-memory request reports request.error and still writes its profile
--SKIPIF--
<?php
if (!extension_loaded('php_profiler')) die('skip');
if (!function_exists('proc_open')) die('skip needs proc_open');
if (PHP_VERSION_ID < 80200) die('skip PHP before 8.2 exits on out-of-memory without running module shutdown, so no profile exists');
?>
--FILE--
<?php
require __DIR__ . '/inc/profile.inc';

foreach (['oom'] as $mode) {
    $r = pp_run(__DIR__ . '/fixtures/mem_fatal.php', ['php_profiler.stream' => 'file', 'memory_limit' => '32M', 'display_errors' => '0'], ['PP_MODE' => $mode]);
    $msgs = pp_json_lines(file_get_contents(glob($r['dir'] . '/stacks.*.ndjson')[0]));
    $req = array_values(array_filter($msgs, function ($m) { return $m['type'] === 'request'; }))[0];
    $mem = $req['mem'];
    echo $mode, ': exit_ok=', var_export($r['code'] === 0, true),
        ' limit=', $mem['limit_bytes'],
        ' peak_ok=', var_export($mem['peak_bytes'] > 0 && $mem['peak_real_bytes'] >= $mem['peak_bytes'], true),
        ' usage>0=', var_export($mem['usage_bytes'] > 0, true),
        ' http=', var_export(array_key_exists('http', $req), true),
        ' error=', isset($req['error']) ? $req['error']['type'] . ' oom=' . var_export(strpos($req['error']['message'], 'Allowed memory size of 33554432 bytes exhausted') === 0, true) . ' line=' . $req['error']['line'] : 'none',
        ' profile=', count($r['files']), "\n";
    pp_rmdir($r['dir']);
}
?>
--EXPECT--
oom: exit_ok=false limit=33554432 peak_ok=true usage>0=true http=false error=E_ERROR oom=true line=14 profile=1

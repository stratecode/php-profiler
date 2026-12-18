--TEST--
Route detection: a Laravel route is picked up without app code, and an explicit route wins
--SKIPIF--
<?php
if (!extension_loaded('php_profiler')) die('skip');
if (PHP_SAPI !== 'cli' || !function_exists('proc_open')) die('skip needs cli with proc_open');
?>
--FILE--
<?php
require __DIR__ . '/inc/profile.inc';
$dir = pp_tmpdir();
$srv = null;
$port = 0;
for ($try = 0; $try < 10 && !$srv; $try++) {
    $port = random_int(20000, 40000);
    $args = [PHP_BINARY, '-n', '-d', 'extension_dir=' . pp_extdir(),
        '-d', 'extension=php_profiler', '-d', 'php_profiler.enable=1',
        '-d', 'php_profiler.output_dir=' . $dir, '-d', 'php_profiler.stream=file',
                '-S', "127.0.0.1:$port", __DIR__ . '/fixtures/route_laravel.php'];
    $srv = proc_open($args, [1 => ['file', '/dev/null', 'w'], 2 => ['file', '/dev/null', 'w']], $pipes);
    $up = false;
    for ($i = 0; $i < 50 && !$up; $i++) {
        $s = @fsockopen('127.0.0.1', $port, $e, $m, 0.2);
        if ($s) { fclose($s); $up = true; } else { usleep(100000); }
    }
    if (!$up) { proc_terminate($srv); proc_close($srv); $srv = null; }
}
if (!$srv) { echo "no server\n"; return; }

foreach (['/detected', '/manual', '/other'] as $p) {
    file_get_contents("http://127.0.0.1:$port$p", false, stream_context_create(['http' => ['ignore_errors' => true]]));
}
usleep(500000);
proc_terminate($srv);
proc_close($srv);

$raw = '';
foreach (glob($dir . '/stacks.*.ndjson') as $f) $raw .= file_get_contents($f);
$reqs = [];
foreach (pp_json_lines($raw) as $m) {
    if ($m['type'] === 'request') $reqs[$m['http']['path']] = $m['http']['route'];
}
ksort($reqs);
foreach ($reqs as $path => $route) {
    echo $path, ' => ', $route === null ? 'null' : $route, "\n";
}
pp_rmdir($dir);
?>
--EXPECT--
/detected => /api/orders/{id}
/manual => /chosen/{by}/app
/other => null

--TEST--
Trigger cookie,query: only requests carrying the secret are profiled (cli-server)
--SKIPIF--
<?php
require __DIR__ . '/inc/profile.inc';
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
        '-d', 'php_profiler.trigger=cookie,query', '-d', 'php_profiler.trigger_value=s3 cret',
        '-d', 'php_profiler.output_dir=' . $dir,
        '-S', "127.0.0.1:$port", __DIR__ . '/fixtures/worker_router.php'];
    $srv = proc_open($args, [1 => ['file', '/dev/null', 'w'], 2 => ['file', '/dev/null', 'w']], $pipes);
    $up = false;
    for ($i = 0; $i < 50 && !$up; $i++) {
        $s = @fsockopen('127.0.0.1', $port, $e, $m, 0.2);
        if ($s) { fclose($s); $up = true; } else { usleep(100000); }
    }
    if (!$up) { proc_terminate($srv); proc_close($srv); $srv = null; }
}
if (!$srv) { echo "no server\n"; return; }

function hit(string $url, string $cookie = ''): void {
    $ctx = stream_context_create(['http' => ['header' => $cookie ? "Cookie: $cookie\r\n" : '']]);
    file_get_contents($url, false, $ctx);
}
$base = "http://127.0.0.1:$port/";
function count_files(string $dir): int { return count(glob($dir . '/cachegrind.out.*')); }
function settle(): void { usleep(300000); }

hit($base);                                        settle(); echo "plain: ", count_files($dir), "\n";
hit($base . '?PHP_PROFILER=wrong');                settle(); echo "wrong query: ", count_files($dir), "\n";
hit($base, 'PHP_PROFILER=wrong');                  settle(); echo "wrong cookie: ", count_files($dir), "\n";
hit($base . '?a=1&PHP_PROFILER=s3%20cret');        settle(); echo "good query: ", count_files($dir), "\n";
hit($base, 'x=1; PHP_PROFILER=s3%20cret');         settle(); echo "good cookie: ", count_files($dir), "\n";
hit($base);                                        settle(); echo "plain again: ", count_files($dir), "\n";

proc_terminate($srv);
proc_close($srv);
pp_rmdir($dir);
?>
--EXPECT--
plain: 0
wrong query: 0
wrong cookie: 0
good query: 1
good cookie: 2
plain again: 2

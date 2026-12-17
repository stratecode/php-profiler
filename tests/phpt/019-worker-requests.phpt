--TEST--
Worker report: several requests served by one process are counted and carry RSS (cli-server)
--SKIPIF--
<?php
require __DIR__ . '/inc/profile.inc';
if (!extension_loaded('php_profiler')) die('skip');
if (PHP_SAPI !== 'cli' || !function_exists('proc_open')) die('skip needs cli with proc_open');
if (!is_readable('/proc/self/status')) die('skip needs /proc (Linux)');
?>
--FILE--
<?php
require __DIR__ . '/inc/profile.inc';
$dir = pp_tmpdir();
$port = 0;
$srv = null;
for ($try = 0; $try < 10 && !$srv; $try++) {
    $port = random_int(20000, 40000);
    $args = [PHP_BINARY, '-n', '-d', 'extension_dir=' . pp_extdir(),
        '-d', 'extension=php_profiler', '-d', 'php_profiler.enable=1',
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
for ($i = 0; $i < 4; $i++) {
    file_get_contents("http://127.0.0.1:$port/");
}
// Give the server a moment to flush the last request's files.
usleep(300000);
proc_terminate($srv);
proc_close($srv);
$files = glob($dir . '/memory.*.json');
var_dump(count($files));
$seen = [];
$pids = [];
foreach ($files as $f) {
    $d = pp_json_decode($f);
    $seen[] = $d['worker']['requests_seen'];
    $pids[$d['worker']['pid']] = true;
    $rss_ok = $d['worker']['rss_end_bytes'] > 0 && $d['worker']['rss_start_bytes'] > 0;
}
sort($seen);
var_dump($seen);
var_dump(count($pids));       // one process served them all
var_dump($rss_ok);
var_dump($d['worker']['suspected_leak']);   // far too few samples for a verdict
pp_rmdir($dir);
--EXPECT--
int(4)
array(4) {
  [0]=>
  int(1)
  [1]=>
  int(2)
  [2]=>
  int(3)
  [3]=>
  int(4)
}
int(1)
bool(true)
NULL

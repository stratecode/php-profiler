--TEST--
Robustness: output pruning, unwritable output_dir, deep recursion and exit() under the stream
--SKIPIF--
<?php
if (!extension_loaded('php_profiler')) die('skip');
if (!function_exists('proc_open')) die('skip needs proc_open');
?>
--FILE--
<?php
require __DIR__ . '/inc/profile.inc';

function request_of(string $dir): ?array
{
    foreach (glob($dir . '/stacks.*.ndjson') as $f) {
        foreach (pp_json_lines(file_get_contents($f)) as $m) {
            if ($m['type'] === 'request') return $m;
        }
    }
    return null;
}

// max_files keeps only the newest profiles (one shared directory).
$dir = pp_tmpdir();
for ($i = 0; $i < 6; $i++) {
    $r = pp_run(__DIR__ . '/fixtures/basic.php', ['php_profiler.output_dir' => $dir, 'php_profiler.max_files' => '3', 'php_profiler.stream' => 'file']);
    usleep(20000);
}
echo "kept: cachegrind=", count(glob($dir . '/cachegrind.out.*')), ' memory=', count(glob($dir . '/memory.*.json')),
    ' stacks=', count(glob($dir . '/stacks.*.ndjson')), "\n";
pp_rmdir($dir);

// A directory that cannot be written must not lose the stream nor break the request.
$srv = stream_socket_server('tcp://127.0.0.1:0', $en, $es);
$port = (int) substr(strrchr(stream_socket_get_name($srv, false), ':'), 1);
$r = pp_run(__DIR__ . '/fixtures/basic.php', ['php_profiler.output_dir' => '/proc/pp_nope/x', 'php_profiler.stream' => "tcp://127.0.0.1:$port"]);
$c = stream_socket_accept($srv, 2);
$got = pp_json_lines(stream_get_contents($c));
echo "unwritable: exit=", $r['code'], ' files=', count($r['files']), ' streamed=', count($got) > 1 ? 'yes' : 'no',
    ' warned=', substr_count($r['out'], 'php_profiler:'), "\n";

// Deep recursion: bounded stacks, time preserved.
$r = pp_run(__DIR__ . '/fixtures/deep.php', ['php_profiler.stream' => 'file']);
$sum = 0;
$maxDepth = 0;
foreach (glob($r['dir'] . '/stacks.*.ndjson') as $f) {
    foreach (pp_json_lines(file_get_contents($f)) as $m) {
        if ($m['type'] !== 'stacks') continue;
        foreach ($m['samples'] as [$stack, $ns]) {
            $sum += $ns;
            $maxDepth = max($maxDepth, substr_count($stack, ';') + 1);
        }
    }
}
$req = request_of($r['dir']);
echo "deep: bounded=", var_export($maxDepth <= 129, true), ' sum=wall_ns=', var_export($sum === $req['wall_ns'], true), "\n";
pp_rmdir($r['dir']);

// exit() still produces a request message.
$r = pp_run(__DIR__ . '/fixtures/exit.php', ['php_profiler.stream' => 'file']);
echo "exit: request=", var_export(request_of($r['dir']) !== null, true), "\n";
pp_rmdir($r['dir']);
?>
--EXPECT--
kept: cachegrind=3 memory=3 stacks=3
unwritable: exit=0 files=0 streamed=yes warned=1
deep: bounded=true sum=wall_ns=true
exit: request=true

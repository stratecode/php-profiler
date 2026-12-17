--TEST--
Stream export: folded stacks reach a file and a TCP collector, and add up to the profile
--SKIPIF--
<?php
if (!extension_loaded('php_profiler')) die('skip');
if (!function_exists('proc_open')) die('skip needs proc_open');
?>
--FILE--
<?php
require __DIR__ . '/inc/profile.inc';

function lines(string $text): array
{
    return array_map(fn($l) => json_decode($l, true), array_values(array_filter(explode("\n", $text))));
}

function check(array $msgs, array $cg, string $label): void
{
    $stacks = array_values(array_filter($msgs, fn($m) => $m['type'] === 'stacks'));
    $req = array_values(array_filter($msgs, fn($m) => $m['type'] === 'request'));
    $sum = 0;
    foreach ($stacks as $m) {
        foreach ($m['samples'] as [$stack, $ns]) $sum += $ns;
    }
    $ts = array_unique(array_map(fn($m) => $m['ts_ms'], $msgs));
    $rid = array_unique(array_map(fn($m) => "$m[host]:$m[pid]:$m[req]", $msgs));
    echo $label, ': requests=', count($req),
        ' datagrams_match=', var_export($req[0]['datagrams'] === count($stacks), true),
        ' sum=wall_ns=', var_export($sum === $req[0]['wall_ns'], true),
        ' one_ts=', var_export(count($ts) === 1, true),
        ' one_rid=', var_export(count($rid) === 1, true),
        ' no_http=', var_export(!array_key_exists('http', $req[0]), true),
        ' close_to_cachegrind=', var_export(abs($sum - $cg['summary'][0]) <= max(1000, $cg['summary'][0] * 0.02), true),
        "\n";
}

// File target.
$r = pp_run(__DIR__ . '/fixtures/basic.php', ['php_profiler.stream' => 'file']);
$f = glob($r['dir'] . '/stacks.*.ndjson');
echo "file lines: ", count($f), "\n";
check(lines(file_get_contents($f[0])), pp_parse($r['files'][0]), 'file');
pp_rmdir($r['dir']);

// TCP target: the parent is the collector.
$srv = stream_socket_server('tcp://127.0.0.1:0', $en, $es);
$port = (int) substr(strrchr(stream_socket_get_name($srv, false), ':'), 1);
$r = pp_run(__DIR__ . '/fixtures/basic.php', ['php_profiler.stream' => "tcp://127.0.0.1:$port"]);
$c = stream_socket_accept($srv, 2);
$data = stream_get_contents($c);
check(lines($data), pp_parse($r['files'][0]), 'tcp');
pp_rmdir($r['dir']);

// Env alias PHP_PROFILER_UDP and a dead TCP port must not break the request.
$r = pp_run(__DIR__ . '/fixtures/basic.php', ['php_profiler.stream' => 'tcp://127.0.0.1:1']);
echo "dead collector: exit=", $r['code'], ' profile=', count($r['files']), "\n";
pp_rmdir($r['dir']);

// Off by default: no stream file.
$r = pp_run(__DIR__ . '/fixtures/basic.php');
echo "default: ", count(glob($r['dir'] . '/stacks.*')), "\n";
pp_rmdir($r['dir']);
?>
--EXPECT--
file lines: 1
file: requests=1 datagrams_match=true sum=wall_ns=true one_ts=true one_rid=true no_http=true close_to_cachegrind=true
tcp: requests=1 datagrams_match=true sum=wall_ns=true one_ts=true one_rid=true no_http=true close_to_cachegrind=true
dead collector: exit=0 profile=1
default: 0

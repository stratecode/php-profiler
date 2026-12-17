--TEST--
Stream export: the request message carries the HTTP context, without secrets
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
        '-d', 'php_profiler.trigger=always,query', '-d', 'php_profiler.trigger_value=s3cret',
        '-d', 'php_profiler.output_dir=' . $dir, '-d', 'php_profiler.stream=file',
        '-d', 'php_profiler.http_headers=X-Request-Id,Authorization,cookie',
        '-d', 'php_profiler.http_query=keys',
        '-S', "127.0.0.1:$port", __DIR__ . '/fixtures/http_route.php'];
    $srv = proc_open($args, [1 => ['file', '/dev/null', 'w'], 2 => ['file', '/dev/null', 'w']], $pipes);
    $up = false;
    for ($i = 0; $i < 50 && !$up; $i++) {
        $s = @fsockopen('127.0.0.1', $port, $e, $m, 0.2);
        if ($s) { fclose($s); $up = true; } else { usleep(100000); }
    }
    if (!$up) { proc_terminate($srv); proc_close($srv); $srv = null; }
}
if (!$srv) { echo "no server\n"; return; }

$ctx = stream_context_create(['http' => [
    'method' => 'POST', 'content' => 'a=b', 'ignore_errors' => true,
    'header' => "X-Request-Id: r-1\r\nAuthorization: Bearer SECRET\r\nCookie: sid=SECRET\r\nContent-Type: application/x-www-form-urlencoded\r\n",
]]);
file_get_contents("http://127.0.0.1:$port/orders/42?token=abc&PHP_PROFILER=s3cret&page=2", false, $ctx);
file_get_contents("http://127.0.0.1:$port/plain", false, stream_context_create(['http' => ['ignore_errors' => true]]));
usleep(500000);
proc_terminate($srv);
proc_close($srv);

$raw = '';
foreach (glob($dir . '/stacks.*.ndjson') as $f) $raw .= file_get_contents($f);
$reqs = [];
foreach (pp_json_lines($raw) as $m) {
    if ($m['type'] === 'request') $reqs[$m['http']['path']] = $m['http'];
}
ksort($reqs);
foreach ($reqs as $path => $h) {
    $hdr = [];
    foreach ($h['headers'] ?? [] as $k => $v) $hdr[] = "$k=$v";
    echo $path, ' ', $h['method'], ' ', $h['status'], ' route=', $h['route'] ?? 'null',
        ' len=', $h['content_length'] ?? '-', ' host=', $h['host'],
        ' keys=', implode(',', $h['query_keys'] ?? ['none']), ' headers=', implode(',', $hdr), "\n";
}
foreach (['SECRET', 's3cret', 'abc', 'Bearer'] as $needle) {
    echo "leak $needle: ", var_export(strpos($raw, $needle) !== false, true), "\n";
}
pp_rmdir($dir);
?>
--EXPECTF--
/orders/42 POST 500 route=/orders/{id} len=3 host=127.0.0.1:%d keys=token,page headers=x-request-id=r-1
/plain GET 200 route=null len=- host=127.0.0.1:%d keys= headers=
leak SECRET: false
leak s3cret: false
leak abc: false
leak Bearer: false

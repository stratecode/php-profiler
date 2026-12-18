--TEST--
Stream export: sql and io messages, including outgoing cURL requests, without secrets
--SKIPIF--
<?php
if (!extension_loaded('php_profiler')) die('skip');
if (!function_exists('proc_open')) die('skip needs proc_open');
require __DIR__ . '/inc/profile.inc';
if (!pp_has_ext('curl') || !pp_has_ext('pdo_sqlite')) die('skip needs curl and pdo_sqlite');
?>
--FILE--
<?php
require __DIR__ . '/inc/profile.inc';
$srv = null;
for ($try = 0; $try < 10 && !$srv; $try++) {
    $port = random_int(20000, 40000);
    $srv = proc_open([PHP_BINARY, '-n', '-S', "127.0.0.1:$port", __DIR__ . '/fixtures/ok_server.php'],
        [1 => ['file', '/dev/null', 'w'], 2 => ['file', '/dev/null', 'w']], $pipes);
    $up = false;
    for ($i = 0; $i < 50 && !$up; $i++) {
        $s = @fsockopen('127.0.0.1', $port, $e, $m, 0.2);
        if ($s) { fclose($s); $up = true; } else { usleep(100000); }
    }
    if (!$up) { proc_terminate($srv); proc_close($srv); $srv = null; }
}
if (!$srv) { echo "no server\n"; return; }

$r = pp_run(__DIR__ . '/fixtures/stream_sql_io.php', ['php_profiler.stream' => 'file'],
    ['PP_PORT' => (string) $port], true, ['pdo', 'pdo_sqlite', 'curl']);
proc_terminate($srv);
proc_close($srv);

$raw = '';
foreach (glob($r['dir'] . '/stacks.*.ndjson') as $f) $raw .= file_get_contents($f);
$msgs = pp_json_lines($raw);
$by = ['sql' => [], 'io' => [], 'request' => []];
foreach ($msgs as $m) if (isset($by[$m['type']])) $by[$m['type']][] = $m;
$req = $by['request'][0];
echo 'exit=', $r['code'], ' sql_msgs=', count($by['sql']), '=', $req['sql']['messages'],
    ' io_msgs=', count($by['io']), '=', $req['io']['messages'], "\n";

$q = [];
foreach ($by['sql'] as $m) foreach ($m['queries'] as $x) $q[] = $x;
foreach ($q as $x) {
    echo $x['kind'], ' count=', $x['count'], ' repeated=', var_export($x['repeated'], true),
        ' rows=', var_export($x['rows'], true), ' sql=', $x['sql'], "\n";
}
echo 'sql total calls=', $req['sql']['calls'], "\n";

$fn = [];
$paths = [];
foreach ($by['io'] as $m) foreach ($m['ops'] as $o) {
    if (isset($o['function'])) $fn[$o['function']] = $o;
    else $paths[$o['path']] = $o;
}
echo 'curl_exec calls=', $fn['curl_exec']['calls'], ' errors=', $fn['curl_exec']['errors'], "\n";
$urls = [];
foreach ($paths as $p => $o) {
    if (strpos($p, 'http://') === 0) {
        $urls[preg_replace('/:\d+\//', ':PORT/', $p)] = ' calls=' . $o['calls'] . ' errors=' . $o['errors'];
    }
}
ksort($urls);
foreach ($urls as $u => $v) echo $u, $v, "\n";
echo 'file_put_contents=', isset($fn['file_put_contents']) ? 'yes' : 'no', "\n";
foreach (['hunter2', 'SECRETQ', 'secret-value'] as $needle) {
    echo "leak $needle: ", var_export(strpos($raw, $needle) !== false, true), "\n";
}
// Off by default for the sql/io blocks when nothing ran: basic.php has neither.
$r2 = pp_run(__DIR__ . '/fixtures/basic.php', ['php_profiler.stream' => 'file']);
$raw2 = '';
foreach (glob($r2['dir'] . '/stacks.*.ndjson') as $f) $raw2 .= file_get_contents($f);
echo 'plain request has sql/io: ', var_export(strpos($raw2, '"type":"sql"') !== false || strpos($raw2, '"type":"io"') !== false || strpos($raw2, '"io":{') !== false, true), "\n";
pp_rmdir($r['dir']);
pp_rmdir($r2['dir']);
?>
--EXPECT--
exit=0 sql_msgs=1=1 io_msgs=1=1
exec count=1 repeated=false rows=0 sql=CREATE TABLE t (id INTEGER, note TEXT)
prepare count=1 repeated=false rows=NULL sql=INSERT INTO t VALUES (?, ?)
execute count=6 repeated=true rows=NULL sql=INSERT INTO t VALUES (?, ?)
query count=1 repeated=false rows=NULL sql=SELECT * FROM t WHERE id = ?
sql total calls=9
curl_exec calls=4 errors=1
http://127.0.0.1:PORT/a calls=1 errors=0
http://127.0.0.1:PORT/b calls=1 errors=0
http://127.0.0.1:PORT/c calls=1 errors=0
http://127.0.0.1:PORT/refused calls=1 errors=1
file_put_contents=yes
leak hunter2: false
leak SECRETQ: false
leak secret-value: false
plain request has sql/io: false

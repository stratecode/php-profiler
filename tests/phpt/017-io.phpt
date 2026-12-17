--TEST--
I/O report: bytes and time by function and path, errors counted, URL credentials and query stripped
--SKIPIF--
<?php if (!extension_loaded('php_profiler')) die('skip'); ?>
--FILE--
<?php
require __DIR__ . '/inc/profile.inc';
$tmp = pp_tmpdir();
$r = pp_run(__DIR__ . '/fixtures/io_basic.php', [], ['PP_IO_DIR' => $tmp]);
echo $r['out'];
var_dump(count($r['io']));
$d = pp_json_decode($r['io'][0]);
$fn = [];
foreach ($d['functions'] as $f) {
    $fn[$f['function']] = $f;
}
var_dump($fn['file_put_contents']['bytes_written']);
var_dump($fn['fwrite']['bytes_written']);
var_dump($fn['file_get_contents']['bytes_read']);   // read before the append
var_dump($fn['fread']['bytes_read']);
var_dump($fn['file_get_contents']['calls'], $fn['file_get_contents']['errors']);
var_dump($fn['fopen']['calls'], $fn['fclose']['calls']);
var_dump($d['totals']['bytes_written'], $d['totals']['bytes_read']);
$paths = [];
foreach ($d['paths'] as $p) {
    $paths[$p['path']] = $p;
}
var_dump($paths["$tmp/data.txt"]['bytes_written']);   // fwrite has no path: only file_put_contents counts here
var_dump($paths["$tmp/missing.txt"]['errors']);
$json = file_get_contents($r['io'][0]);
var_dump(strpos($json, 'secret') === false, strpos($json, 'abc123') === false);
var_dump(isset($paths['http://127.0.0.1:1/private']));
pp_rmdir($r['dir']);
pp_rmdir($tmp);
--EXPECT--
1000 100
int(1)
int(1000)
int(5)
int(1000)
int(100)
int(3)
int(2)
int(2)
int(2)
int(1005)
int(1100)
int(1000)
int(1)
bool(true)
bool(true)
bool(true)

--TEST--
SQL: php_profiler.sql=0 records no SQL (no JSON, no SQL nodes) but still profiles the call tree
--SKIPIF--
<?php
require __DIR__ . "/inc/profile.inc";
if (!extension_loaded("php_profiler") || !pp_has_ext("pdo_sqlite")) die("skip needs php_profiler and pdo_sqlite");
?>
--FILE--
<?php
require __DIR__ . '/inc/profile.inc';
$r = pp_run(__DIR__ . '/fixtures/sql_basic.php', ['php_profiler.sql' => '0'], [], true, ['pdo', 'pdo_sqlite']);
echo $r['out'];
var_dump(count($r['sql']), count($r['files']));
$p = pp_parse($r['files'][0]);
var_dump($p['fns']['PDO::query']['calls']);
var_dump(count(array_filter(array_keys($p['fns']), function ($n) { return strpos($n, 'SQL') === 0; })));
pp_rmdir($r['dir']);
--EXPECT--
2
ALICE,BOB,carol
2
int(0)
int(1)
int(3)
int(0)

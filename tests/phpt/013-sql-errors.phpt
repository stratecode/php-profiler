--TEST--
SQL: failed statements (exception and silent modes) are counted and keep the tree consistent
--SKIPIF--
<?php
require __DIR__ . "/inc/profile.inc";
if (!extension_loaded("php_profiler") || !pp_has_ext("pdo_sqlite")) die("skip needs php_profiler and pdo_sqlite");
?>
--FILE--
<?php
require __DIR__ . '/inc/profile.inc';
$r = pp_run(__DIR__ . '/fixtures/sql_error.php', [], [], true, ['pdo', 'pdo_sqlite']);
echo $r['out'];
$q = pp_sql($r['sql'][0])['by'];
var_dump($q['query: SELECT * FROM missing_table']['count'], $q['query: SELECT * FROM missing_table']['errors']);
var_dump($q['exec: DROP TABLE nope']['errors']);
$p = pp_parse($r['files'][0]);
var_dump($p['fns']['broken']['calls'], pp_consistent($p));
pp_rmdir($r['dir']);
--EXPECT--
caught
bool(false)
ok
int(1)
int(1)
int(1)
int(1)
bool(true)

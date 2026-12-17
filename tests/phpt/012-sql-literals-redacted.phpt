--TEST--
SQL: literals and bound parameter values never reach the output unless sql_literals=keep
--SKIPIF--
<?php
require __DIR__ . "/inc/profile.inc";
if (!extension_loaded("php_profiler") || !pp_has_ext("pdo_sqlite")) die("skip needs php_profiler and pdo_sqlite");
?>
--FILE--
<?php
require __DIR__ . '/inc/profile.inc';
function pp_all_output(array $r): string
{
    $s = '';
    foreach (array_merge($r['files'], $r['sql']) as $f) { $s .= file_get_contents($f); }
    return $s;
}
$r = pp_run(__DIR__ . '/fixtures/sql_secret.php', [], [], true, ['pdo', 'pdo_sqlite']);
$all = pp_all_output($r);
var_dump(strpos($all, 'topsecret') === false, strpos($all, '98765') === false);
var_dump(strpos($all, 'SELECT * FROM t WHERE token = ? AND id = ?') !== false);
pp_rmdir($r['dir']);

$r = pp_run(__DIR__ . '/fixtures/sql_secret.php', ['php_profiler.sql_literals' => 'keep'], [], true, ['pdo', 'pdo_sqlite']);
$all = pp_all_output($r);
var_dump(strpos($all, 'topsecret-literal') !== false);
var_dump(strpos($all, 'topsecret-param') === false);   // bound values are never captured
pp_rmdir($r['dir']);
--EXPECT--
bool(true)
bool(true)
bool(true)
bool(true)
bool(true)

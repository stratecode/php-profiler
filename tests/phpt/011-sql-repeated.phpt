--TEST--
SQL: the same query repeated from one call site is flagged (possible N+1), distinct sites are not
--SKIPIF--
<?php
require __DIR__ . "/inc/profile.inc";
if (!extension_loaded("php_profiler") || !pp_has_ext("pdo_sqlite")) die("skip needs php_profiler and pdo_sqlite");
?>
--FILE--
<?php
require __DIR__ . '/inc/profile.inc';
$r = pp_run(__DIR__ . '/fixtures/sql_repeated.php', [], [], true, ['pdo', 'pdo_sqlite']);
echo $r['out'];
$q = pp_sql($r['sql'][0])['by']['query: SELECT * FROM t WHERE id = ?'];
var_dump($q['count'], $q['repeated']);
var_dump(count($q['callers']));          // loop site + 2 separate lines
$loop = array_filter($q['callers'], fn($c) => $c['function'] === 'n_plus_one');
var_dump(reset($loop)['count']);
pp_rmdir($r['dir']);

// A higher threshold clears the flag, a threshold of 0 disables detection.
foreach (['11' => false, '10' => true, '0' => false] as $t => $expected) {
    $r = pp_run(__DIR__ . '/fixtures/sql_repeated.php', ['php_profiler.sql_repeat_threshold' => $t], [], true, ['pdo', 'pdo_sqlite']);
    $q = pp_sql($r['sql'][0])['by']['query: SELECT * FROM t WHERE id = ?'];
    var_dump($q['repeated'] === $expected);
    pp_rmdir($r['dir']);
}
--EXPECT--
ok
int(12)
bool(true)
int(3)
int(10)
bool(true)
bool(true)
bool(true)

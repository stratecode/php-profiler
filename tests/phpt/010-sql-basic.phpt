--TEST--
SQL: query, exec, prepare and execute are captured with normalised text, callers and row counts
--SKIPIF--
<?php
require __DIR__ . "/inc/profile.inc";
if (!extension_loaded("php_profiler") || !pp_has_ext("pdo_sqlite")) die("skip needs php_profiler and pdo_sqlite");
?>
--FILE--
<?php
require __DIR__ . '/inc/profile.inc';
$r = pp_run(__DIR__ . '/fixtures/sql_basic.php', [], [], true, ['pdo', 'pdo_sqlite']);
echo $r['out'];
var_dump(count($r['sql']));
$q = pp_sql($r['sql'][0])['by'];
var_dump($q['exec: CREATE TABLE users (id INTEGER PRIMARY KEY, name TEXT)']['rows']);
var_dump($q['exec: UPDATE users SET name = upper(name) WHERE id IN (?)']['rows']);
var_dump($q['prepare: INSERT INTO users (id, name) VALUES (?, ?)']['count']);
// execute() is mapped back to the SQL given to prepare()
var_dump($q['execute: INSERT INTO users (id, name) VALUES (?, ?)']['count']);
var_dump($q['execute: SELECT count(*) FROM users WHERE id > :min']['count']);
var_dump(isset($q['execute: <unknown statement>']));
// interpolated literals are redacted and aggregate into one query
$sel = $q['query: SELECT name FROM users WHERE id = ?'];
var_dump($sel['count'], $sel['callers'][0]['function'], $sel['callers'][0]['count']);
var_dump($sel['total_ns'] > 0 && $sel['max_ns'] <= $sel['total_ns']);

// call tree: SQL appears as a node under the PDO method
$p = pp_parse($r['files'][0]);
$f = $p['fns'];
var_dump($f['load_users']['callees']['PDO::query']);
var_dump($f['PDO::query']['callees']['SQL: SELECT name FROM users WHERE id = ?']);
var_dump($f['SQL: SELECT name FROM users WHERE id = ?']['calls']);
var_dump(pp_consistent($p));
pp_rmdir($r['dir']);
--EXPECT--
2
ALICE,BOB,carol
2
int(1)
int(0)
int(2)
int(1)
int(3)
int(1)
bool(false)
int(3)
string(10) "load_users"
int(3)
bool(true)
int(3)
int(3)
int(3)
bool(true)

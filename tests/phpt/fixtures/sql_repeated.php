<?php
$db = new PDO('sqlite::memory:');
$db->exec('CREATE TABLE t (id INTEGER)');
function n_plus_one(PDO $db): void
{
    for ($i = 0; $i < 10; $i++) {
        $db->query("SELECT * FROM t WHERE id = $i");
    }
}
n_plus_one($db);
$db->query('SELECT * FROM t WHERE id = 1');
$db->query('SELECT * FROM t WHERE id = 2');
echo "ok\n";

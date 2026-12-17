<?php
$db = new PDO('sqlite::memory:');
$db->exec('CREATE TABLE t (token TEXT)');
$db->exec("INSERT INTO t VALUES ('topsecret-literal')");
$st = $db->prepare('SELECT * FROM t WHERE token = ?');
$st->execute(['topsecret-param']);
$db->query("SELECT * FROM t WHERE token = 'topsecret-literal' AND id = 98765");
echo "ok\n";

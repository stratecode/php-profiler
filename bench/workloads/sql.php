<?php
// PDO + SQLite: many small statements.
$pdo = new PDO('sqlite::memory:');
$pdo->exec('CREATE TABLE t (id INTEGER PRIMARY KEY, v TEXT)');
$ins = $pdo->prepare('INSERT INTO t (id, v) VALUES (?, ?)');
$pdo->beginTransaction();
for ($i = 0; $i < 5000; $i++) { $ins->execute([$i, "value $i"]); }
$pdo->commit();
$sum = 0;
for ($i = 0; $i < 3000; $i++) { $sum += strlen($pdo->query("SELECT v FROM t WHERE id = $i")->fetchColumn()); }
echo $sum, "\n";

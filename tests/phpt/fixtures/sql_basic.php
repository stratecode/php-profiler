<?php
function load_users(PDO $db, array $ids): array
{
    $out = [];
    foreach ($ids as $id) {
        $out[] = $db->query("SELECT name FROM users WHERE id = $id")->fetchColumn();
    }
    return $out;
}

$db = new PDO('sqlite::memory:');
$db->setAttribute(PDO::ATTR_ERRMODE, PDO::ERRMODE_EXCEPTION);
$db->exec('CREATE TABLE users (id INTEGER PRIMARY KEY, name TEXT)');
$ins = $db->prepare('INSERT INTO users (id, name) VALUES (?, ?)');
$ins->execute([1, 'alice']);
$ins->execute([2, 'bob']);
$ins->execute([3, 'carol']);
echo $db->exec("UPDATE users SET name = upper(name) WHERE id IN (1, 2)"), "\n";
echo implode(',', load_users($db, [1, 2, 3])), "\n";
$sel = $db->prepare('SELECT count(*) FROM users WHERE id > :min');
$sel->execute([':min' => 1]);
echo $sel->fetchColumn(), "\n";

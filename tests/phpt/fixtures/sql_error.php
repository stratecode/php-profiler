<?php
function broken(PDO $db): string
{
    try {
        $db->query('SELECT * FROM missing_table');
    } catch (PDOException $e) {
        return 'caught';
    }
    return 'not caught';
}
$db = new PDO('sqlite::memory:');
$db->setAttribute(PDO::ATTR_ERRMODE, PDO::ERRMODE_EXCEPTION);
echo broken($db), "\n";
$db->setAttribute(PDO::ATTR_ERRMODE, PDO::ERRMODE_SILENT);
var_dump($db->exec('DROP TABLE nope'));
echo "ok\n";

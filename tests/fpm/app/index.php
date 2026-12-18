<?php
// Tiny app for the FPM test: a DB route, an error, a slow request and an OOM.
$path = parse_url($_SERVER['REQUEST_URI'], PHP_URL_PATH);
function lookup(int $id): array
{
    static $pdo;
    $pdo = $pdo ?: new PDO('sqlite::memory:');
    $pdo->exec('create table if not exists o (id integer, total integer)');
    $pdo->prepare('insert into o values (?, ?)')->execute([$id, 10]);
    $st = $pdo->prepare('select * from o where id = ?');
    $st->execute([$id]);
    return $st->fetchAll(PDO::FETCH_ASSOC);
}
if (preg_match('#^/orders/(\d+)$#', $path, $m)) {
    if (function_exists('php_profiler_set_route')) {
        php_profiler_set_route('/orders/{id}');
    }
    header('Content-Type: text/plain');
    echo count(lookup((int) $m[1]));
} elseif ($path === '/boom') {
    throw new RuntimeException('boom');
} elseif ($path === '/slow') {
    usleep(30000);
    echo 'slow';
} elseif ($path === '/oom') {
    $a = [];
    while (true) {
        $a[] = str_repeat('x', 1024 * 1024);
    }
} else {
    http_response_code(404);
}

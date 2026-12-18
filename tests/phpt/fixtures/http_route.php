<?php
function work(int $n): int
{
    $s = 0;
    for ($i = 0; $i < $n; $i++) {
        $s += strlen(md5((string) $i));
    }
    return $s;
}

if (strpos($_SERVER['REQUEST_URI'], '/orders/') === 0) {
    php_profiler_set_route('/orders/{id}');
    http_response_code(500);
}
work(500);
echo 'ok';

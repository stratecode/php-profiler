<?php
function work(int $n): int
{
    $s = 0;
    for ($i = 0; $i < $n; $i++) {
        $s += strlen(md5((string) $i));
    }
    return $s;
}
work(200);
if (getenv('PP_MODE') === 'oom') {
    $a = [];
    while (true) {
        $a[] = str_repeat('x', 1024 * 1024);
    }
}
echo 'ok';

if (getenv('PP_MODE') === 'fatal') {
    undefined_function();
}

<?php
function work(int $n) { $x = 0; for ($i = 0; $i < $n; $i++) { $x += $i; } return $x; }
function inner(string $name) { work(2000); $v = Fiber::suspend($name); work(3000); return $v; }
function task(string $name) { work(1000); $r = inner($name); work(500); return $r; }
function main() {
    $a = new Fiber('task'); $b = new Fiber('task');
    $a->start('A'); work(100);
    $b->start('B'); work(200);
    $a->resume(1); work(300);
    $b->resume(2);
    work(400);
}
main();
echo "done\n";

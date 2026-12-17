<?php
// Worst case for any function-level profiler: millions of tiny calls.
function fib(int $n): int { return $n < 2 ? $n : fib($n - 1) + fib($n - 2); }
class Acc { private int $t = 0; public function add(int $v): void { $this->t += $v; } public function get(): int { return $this->t; } }
$a = new Acc();
for ($i = 0; $i < 1000000; $i++) { $a->add($i); }
echo fib(27), ' ', $a->get(), "\n";

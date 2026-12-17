<?php
function fact(int $n): int { return $n <= 1 ? 1 : $n * fact($n - 1); }
function gen() { for ($i = 0; $i < 3; $i++) { yield $i; } }
echo fact(5), "\n";
foreach (gen() as $v) { echo $v; }
echo "\n";

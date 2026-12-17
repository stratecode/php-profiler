<?php
function leaf(int $x): int
{
    return strlen(strtoupper(str_repeat('a', $x)));
}

function mid(int $n): int
{
    $t = 0;
    for ($i = 0; $i < $n; $i++) {
        $t += leaf($i);
    }
    return $t;
}

class Svc
{
    public function run(): int
    {
        return mid(3);
    }

    public static function make(): self
    {
        return new self();
    }
}

Svc::make()->run();
(function () {
    return leaf(1);
})();
echo "done\n";

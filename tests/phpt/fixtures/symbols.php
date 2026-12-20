<?php
// Fixture for 031-stream-symbols.phpt: declaration sites must be reported by Class::method.
namespace App;

class Repo
{
    public function find(int $id): int
    {
        return $id * 2;
    }
}

function helper(): int
{
    return (new Repo())->find(21);
}

helper();
helper();

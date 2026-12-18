<?php
function r(int $n): int
{
    return $n ? r($n - 1) + 1 : 0;
}
echo r(3000), "\n";

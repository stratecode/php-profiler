<?php
function spike(): int
{
    $a = range(1, 200000); // ~3 MB packed array, freed on return
    return count($a);
}
function calm(): int
{
    return 1;
}
spike();
spike();
calm();

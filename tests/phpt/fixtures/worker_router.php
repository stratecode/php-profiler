<?php
$x = [];
for ($i = 0; $i < 1000; $i++) {
    $x[] = str_repeat('a', 10);
}
echo count($x);

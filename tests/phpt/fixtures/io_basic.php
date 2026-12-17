<?php
$dir = getenv('PP_IO_DIR');
$f = "$dir/data.txt";
file_put_contents($f, str_repeat('x', 1000));
$s = file_get_contents($f);
$h = fopen($f, 'a');
fwrite($h, 'abcde');
fclose($h);
$h = fopen($f, 'r');
$chunk = fread($h, 100);
fclose($h);
@file_get_contents('http://user:secret@127.0.0.1:1/private?token=abc123');
@file_get_contents("$dir/missing.txt");
echo strlen($s), ' ', strlen($chunk), "\n";

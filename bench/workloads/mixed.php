<?php
// Typical application-like work: arrays, strings, sorting, closures, I/O.
function slug(string $s): string { return trim(preg_replace('/[^a-z0-9]+/', '-', strtolower($s)), '-'); }
$rows = [];
for ($i = 0; $i < 20000; $i++) {
    $rows[] = ['id' => $i, 'name' => "Item number $i of the list", 'price' => ($i * 7919) % 1000 / 10];
}
usort($rows, function ($a, $b) { return $b['price'] <=> $a['price'] ?: $a['id'] <=> $b['id']; });
$out = array_map(function ($r) { return slug($r['name']) . ':' . number_format($r['price'], 2); }, $rows);
$f = tempnam(sys_get_temp_dir(), 'bench');
file_put_contents($f, implode("\n", $out));
$n = count(file($f));
unlink($f);
echo $n, ' ', md5(implode(',', array_slice($out, 0, 100))), "\n";

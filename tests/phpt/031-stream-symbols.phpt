--TEST--
Stream export: symbols message names the file and line where each function is declared
--SKIPIF--
<?php
if (!extension_loaded('php_profiler')) die('skip');
if (!function_exists('proc_open')) die('skip needs proc_open');
?>
--FILE--
<?php
require __DIR__ . '/inc/profile.inc';
$script = __DIR__ . '/fixtures/symbols.php';
$r = pp_run($script, ['php_profiler.stream' => 'file']);
$raw = '';
foreach (glob($r['dir'] . '/stacks.*.ndjson') as $f) $raw .= file_get_contents($f);
$msgs = pp_json_lines($raw);
$types = array_column($msgs, 'type');
echo 'last=', end($types), ' symbols=', count(array_keys($types, 'symbols')), "\n";
$fns = [];
foreach ($msgs as $m) if ($m['type'] === 'symbols') foreach ($m['fns'] as $f) $fns[$f['n']] = $f;
ksort($fns);
foreach ($fns as $n => $f) {
    echo $n, ' ', $f['f'] === $script ? 'fixture' : $f['f'], ':', $f['l'], "\n";
}
// Every user function of the stacks (except {main}) has a symbol.
$stackFns = [];
foreach ($msgs as $m) if ($m['type'] === 'stacks') foreach ($m['samples'] as $s) foreach (explode(';', $s[0]) as $n) $stackFns[$n] = 1;
echo 'missing=', implode(',', array_filter(array_keys($stackFns), fn($n) => $n !== '{main}' && !isset($fns[$n]) && strpos($n, '\\') !== false)), "\n";
?>
--EXPECT--
last=request symbols=1
App\Repo::find fixture:7
App\helper fixture:13
missing=

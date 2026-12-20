--TEST--
Stream export: timeline message lists the calls in execution order with depth and duration
--SKIPIF--
<?php
if (!extension_loaded('php_profiler')) die('skip');
if (!function_exists('proc_open')) die('skip needs proc_open');
?>
--FILE--
<?php
require __DIR__ . '/inc/profile.inc';
$script = __DIR__ . '/fixtures/timeline.php';
function timeline(array $ini): array {
    global $script;
    $r = pp_run($script, ['php_profiler.stream' => 'file'] + $ini);
    $raw = '';
    foreach (glob($r['dir'] . '/stacks.*.ndjson') as $f) $raw .= file_get_contents($f);
    return pp_json_lines($raw);
}

// Off by default: no timeline message and no request.timeline.
$msgs = timeline([]);
echo 'default: ', count(array_filter($msgs, fn($m) => $m['type'] === 'timeline')), ' ', isset(end($msgs)['timeline']) ? 'announced' : 'not announced', "\n";

// On: calls of at least 1 ms, in order.
$msgs = timeline(['php_profiler.timeline' => 'on', 'php_profiler.timeline_min_us' => '1000']);
$calls = [];
foreach ($msgs as $m) {
    if ($m['type'] !== 'timeline') continue;
    foreach ($m['calls'] as [$start, $dur, $depth, $fn, $line]) $calls[] = [$start, $dur, $depth, $m['fns'][$fn], $line];
}
foreach ($calls as [$start, $dur, $depth, $name, $line]) {
    echo str_repeat('  ', $depth), $name, ' line=', $line, ' dur>=', $dur >= 1000000 ? 'ok' : 'short', "\n";
}
$starts = array_column($calls, 0);
$sorted = $starts; sort($sorted);
echo 'ordered=', var_export($starts === $sorted, true), ' first_start=', $starts[0], "\n";
$req = end($msgs);
echo 'request.timeline: calls=', $req['timeline']['calls'], ' messages=', $req['timeline']['messages'], ' truncated=', var_export($req['timeline']['truncated'], true), "\n";

// Cap: only the longest survive and the request says so.
$msgs = timeline(['php_profiler.timeline' => '1', 'php_profiler.timeline_min_us' => '0', 'php_profiler.timeline_max_calls' => '3']);
$req = end($msgs);
echo 'capped: calls=', $req['timeline']['calls'], ' truncated=', var_export($req['timeline']['truncated'], true), "\n";
?>
--EXPECT--
default: 0 not announced
{main} line=0 dur>=ok
  run line=8 dur>=ok
    step_one line=7 dur>=ok
      usleep line=3 dur>=ok
    step_two line=7 dur>=ok
      usleep line=4 dur>=ok
      inner line=4 dur>=ok
        usleep line=5 dur>=ok
    step_one line=7 dur>=ok
      usleep line=3 dur>=ok
ordered=true first_start=0
request.timeline: calls=10 messages=1 truncated=false
capped: calls=3 truncated=true

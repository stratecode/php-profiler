<?php
// Usage: php time.php RUNS PHP_ARG... SCRIPT   -> prints the median wall time (ms) of the child php process.
$runs = (int) $argv[1];
$cmd = array_merge([PHP_BINARY], array_slice($argv, 2));
$run = function () use ($cmd): float {
    $t = hrtime(true);
    $p = proc_open($cmd, [1 => ['file', '/dev/null', 'w'], 2 => ['file', '/dev/null', 'w']], $pipes);
    $code = proc_close($p);
    $ms = (hrtime(true) - $t) / 1e6;
    if ($code !== 0) {
        fwrite(STDERR, "child failed with exit code $code\n");
        exit(1);
    }
    return $ms;
};
$run(); // warm-up
$t = [];
for ($i = 0; $i < $runs; $i++) {
    $t[] = $run();
}
sort($t);
printf("%d\n", $t[intdiv(count($t), 2)]);

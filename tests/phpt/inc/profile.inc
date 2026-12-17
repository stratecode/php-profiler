<?php
/**
 * Test helpers: run a PHP script under php_profiler in a child process and
 * parse the cachegrind file it writes.
 */

function pp_tmpdir(): string
{
    $d = sys_get_temp_dir() . '/php_profiler_test_' . getmypid() . '_' . uniqid();
    mkdir($d, 0777, true);
    return $d;
}

function pp_rmdir(string $dir): void
{
    foreach (glob($dir . '/*') ?: [] as $f) {
        is_dir($f) ? pp_rmdir($f) : unlink($f);
    }
    @rmdir($dir);
}

/**
 * @return array{out:string, code:int, files:string[], dir:string}
 */
function pp_run(string $script, array $ini = [], array $env = [], bool $enable = true): array
{
    $dir = pp_tmpdir();
    $args = [PHP_BINARY, '-n', '-d', 'extension_dir=' . (realpath(ini_get('extension_dir')) ?: ini_get('extension_dir')),
        '-d', 'extension=php_profiler', '-d', 'memory_limit=256M'];
    $ini = ['php_profiler.enable' => $enable ? '1' : '0', 'php_profiler.output_dir' => $dir] + $ini;
    foreach ($ini as $k => $v) {
        $args[] = '-d';
        $args[] = "$k=$v";
    }
    $args[] = $script;
    $proc = proc_open($args, [1 => ['pipe', 'w'], 2 => ['pipe', 'w']], $pipes, null, $env + getenv());
    $out = stream_get_contents($pipes[1]) . stream_get_contents($pipes[2]);
    $code = proc_close($proc);
    $files = glob($dir . '/cachegrind.out.*') ?: [];
    return ['out' => $out, 'code' => $code, 'files' => $files, 'dir' => $dir];
}

/**
 * Parses a cachegrind file.
 *
 * @return array{summary:array, fns:array<string,array{calls:int,self_time:int,self_mem:int,callees:array<string,int>}>}
 */
function pp_parse(string $path): array
{
    $fns = [];
    $summary = null;
    $cur = null;
    $cfn = null;
    $pendingCalls = null;
    foreach (file($path, FILE_IGNORE_NEW_LINES) as $line) {
        if (strpos($line, 'summary: ') === 0) {
            $summary = array_map('intval', explode(' ', substr($line, 9)));
        } elseif (strpos($line, 'fn=') === 0) {
            $cur = substr($line, 3);
            $fns[$cur] ??= ['calls' => 0, 'self_time' => 0, 'self_mem' => 0, 'callees' => []];
            $pendingSelf = true;
        } elseif (strpos($line, 'cfn=') === 0) {
            $cfn = substr($line, 4);
        } elseif (strpos($line, 'calls=') === 0) {
            $pendingCalls = (int) explode(' ', substr($line, 6))[0];
        } elseif (preg_match('/^(\d+) (\d+) (\d+)$/', $line, $m)) {
            if ($pendingCalls !== null) {
                $fns[$cur]['callees'][$cfn] = ($fns[$cur]['callees'][$cfn] ?? 0) + $pendingCalls;
                $fns[$cfn] ??= ['calls' => 0, 'self_time' => 0, 'self_mem' => 0, 'callees' => []];
                $fns[$cfn]['calls'] += $pendingCalls;
                $pendingCalls = null;
            } else {
                $fns[$cur]['self_time'] += (int) $m[2];
                $fns[$cur]['self_mem'] += (int) $m[3];
            }
        }
    }
    return ['summary' => $summary, 'fns' => $fns];
}

/** Sum of exclusive times equals the summary line. */
function pp_consistent(array $p): bool
{
    $t = array_sum(array_column($p['fns'], 'self_time'));
    $m = array_sum(array_column($p['fns'], 'self_mem'));
    return $p['summary'] === [$t, $m];
}

/** Sum of calls of all functions whose name starts with $prefix (closures are named differently per PHP version). */
function pp_calls_prefixed(array $p, string $prefix): int
{
    $n = 0;
    foreach ($p['fns'] as $name => $f) {
        if (strpos($name, $prefix) === 0) {
            $n += $f['calls'];
        }
    }
    return $n;
}

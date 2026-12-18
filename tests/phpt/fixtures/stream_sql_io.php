<?php
// SQL, file I/O and outgoing cURL requests, for the stream tests.
$port = getenv('PP_PORT');
$pdo = new PDO('sqlite::memory:');
$pdo->exec('CREATE TABLE t (id INTEGER, note TEXT)');
$ins = $pdo->prepare('INSERT INTO t VALUES (?, ?)');
for ($i = 0; $i < 6; $i++) {
    $ins->execute([$i, 'secret-value-' . $i]);
}
$pdo->query('SELECT * FROM t WHERE id = 3')->fetchAll();
file_put_contents(sys_get_temp_dir() . '/pp_stream_io_' . getmypid(), 'hello');
unlink(sys_get_temp_dir() . '/pp_stream_io_' . getmypid());

$base = "http://user:hunter2@127.0.0.1:$port";
$run = function ($ch) {
    curl_setopt($ch, CURLOPT_RETURNTRANSFER, true);
    return curl_exec($ch);
};
$ch = curl_init("$base/a?token=SECRETQ");          // URL given to curl_init
$run($ch);
$ch = curl_init();                                  // CURLOPT_URL via curl_setopt
curl_setopt($ch, CURLOPT_URL, "$base/b");
$run($ch);
$ch = curl_init();                                  // CURLOPT_URL via curl_setopt_array
curl_setopt_array($ch, [CURLOPT_RETURNTRANSFER => true, CURLOPT_URL => "$base/c"]);
curl_exec($ch);
$ch = curl_init("http://127.0.0.1:1/refused");      // connection refused: failed call
curl_setopt($ch, CURLOPT_CONNECTTIMEOUT_MS, 200);
$run($ch);

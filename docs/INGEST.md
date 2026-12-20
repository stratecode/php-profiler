# Streaming profiles to an ingester

php_profiler can send each request's **exact folded stacks** (one line per call
path with its self time) to a collector such as [Vector](https://vector.dev) or
the [php-profiler-portal](https://github.com/stratecode/php-profiler-portal), in
addition to the local files. It is off unless `php_profiler.stream` is set, and
costs nothing then (the call-path trie is only built when streaming).

## Configuration

| INI | Default | Meaning |
|---|---|---|
| `php_profiler.stream` | *(empty)* | `udp://host:port`, `tcp://host:port` or `file`. A bare `host:port` means UDP. Env alias when the INI is empty: `PHP_PROFILER_UDP=host:port` |
| `php_profiler.stream_max` | `0` | Maximum message size in bytes (minimum 512). `0` = 1400 for UDP, 16384 for TCP and file |
| `php_profiler.http_headers` | *(empty)* | Comma-separated request headers to include (see below) |
| `php_profiler.http_query` | `off` | `off`, `keys` (parameter names only) or `full` |

Profiling itself still follows `enable` and `trigger`: only profiled requests are streamed.

### Limits for busy environments

| INI | Default | Effect |
|---|---|---|
| `php_profiler.sample_rate` | `1` | Profile this share of requests (`0.1` = 10%). Applies to `always` only: a request with the secret in env, cookie or query is always profiled. Invalid or out-of-range values mean 1 (never drop data by accident) |
| `php_profiler.min_wall_ms` | `0` | Do not write or stream requests faster than this. The cost of profiling them is still paid; use it to keep only the slow ones |
| `php_profiler.max_paths` | `200000` | Memory bound for the call-path trie. Past the cap, new paths are folded into their parent, the total time is unchanged, and the `request` message carries `"truncated":true` |

| `php_profiler.timeline`, `timeline_min_us`, `timeline_max_calls` | `off`, `200`, `2000` | Opt-in ordered calls for flame charts (see below) |
| `php_profiler.max_files` | `0` | Keep the newest N profiles in `output_dir` and delete older complete sets (cachegrind, SQL, I/O, memory and stream files with the same stem; nothing else). Stops a dev machine from filling its disk |

Other guarantees (tested): the stream is sent before the local files, so a full or read-only `output_dir` does not lose it (the failure is logged once per process, not per request); stacks deeper than 128 frames keep their innermost 128 behind a `...` marker with their time summed (a 20,000-deep recursion went from 6.2 s and 261 MB of stream to 65 ms and 19 KB); `exit()` and fatal errors still produce their `request` message.

A collector that is down never delays a request: TCP gives up after 100 ms and does not retry for 5 s, UDP does not wait at all.

## Messages

One JSON object per message. `"v":1`. Unknown `type` values and unknown fields must be ignored by the receiver (new fields are added without changing `v`).

`stacks`: a slice of the request's call paths. Self-contained and additive, so there is no reassembly.

```json
{"v":1,"type":"stacks","app":"index.php","host":"web-1","pid":812,"req":41,"ts_ms":1797551708134,"unit":"ns","samples":[["{main}",25335],["{main};work",496238],["{main};work;md5",450439]]}
```

`sql`: the request's queries (only if it ran any), one entry per distinct normalised statement, in order of first appearance. Parameters are never sent (statements are normalised; `php_profiler.sql_literals` applies as for the local file). Each entry: `kind` (`query`, `exec`, `prepare`, `execute`), `sql` (cut at 1024 bytes), `count`, `errors`, `total_ns`, `max_ns`, `rows` (affected rows, `null` unless `exec`), `repeated` (some call site made at least `sql_repeat_threshold` calls: the N+1 flag) and `callers` (the 3 busiest `{function,line,count}`). Many queries span several `sql` messages, each self-contained.

```json
{"v":1,"type":"sql","app":"index.php","host":"web-1","pid":812,"req":41,"ts_ms":1797551708134,"queries":[{"kind":"execute","sql":"INSERT INTO t VALUES (?, ?)","count":6,"errors":0,"total_ns":410000,"max_ns":90000,"rows":null,"repeated":true,"callers":[{"function":"Repo::save","line":14,"count":6}]}]}
```

`io`: file and stream I/O, including outgoing cURL requests (only if there was any). `ops` mixes two entry kinds: `{"function":...}` (totals per PHP function, e.g. `file_get_contents`, `curl_exec`) and `{"path":...}` (the 100 slowest paths or URLs); both carry `calls`, `errors`, `time_ns`, `bytes_read`, `bytes_written`. URLs lose credentials, query string and fragment. `curl_exec` is attributed to the URL last set with `curl_init($url)`, `curl_setopt(CURLOPT_URL)` or `curl_setopt_array`; `bytes_read` is the body length only with `CURLOPT_RETURNTRANSFER` (otherwise the body goes to output and counts 0). **Not covered:** `curl_multi_*` and redirects (the URL is the first one), SQL through a driver other than PDO.

```json
{"v":1,"type":"io","app":"index.php","host":"web-1","pid":812,"req":41,"ts_ms":1797551708134,"ops":[{"function":"curl_exec","calls":2,"errors":1,"time_ns":1754081,"bytes_read":6,"bytes_written":0},{"path":"https://api.example.com/v1/users","calls":1,"errors":0,"time_ns":940807,"bytes_read":412,"bytes_written":0}]}
```

`symbols`: where the functions of the stacks are declared, so a receiver can show `Class::method`, file and line. One entry per user function: `n` (the exact frame text used in `stacks`), `f` (declaration file) and `l` (line where it starts). Internal functions, `{main}`, `compile: ...` and `SQL ...` frames have none. To keep datagrams small a worker process sends each function **once** and repeats everything every 1000 requests (and after it restarts), so a receiver must keep the latest known location per `(app, n)` and treat a missing symbol as "unknown". The same `n` declared in two files yields two entries.

```json
{"v":1,"type":"symbols","app":"index.php","host":"web-1","pid":812,"req":41,"ts_ms":1797551708134,"fns":[{"n":"App\\Repo::find","f":"/var/www/src/Repo.php","l":7}]}
```

`timeline` (opt-in, `php_profiler.timeline=on`): the request's calls **in execution order**, which the aggregated `stacks` cannot give. Each call is `[start_ns, dur_ns, depth, fn, line]`: start relative to the first call of the request, inclusive wall time, nesting depth (0 = `{main}`), index into the message's own `fns` name table (the same text as in `stacks`), and the line in the caller that made the call. Only calls of at least `timeline_min_us` are kept (a parent always lasts at least as long as its children, so the kept calls form a consistent tree) and at most `timeline_max_calls`, longest first. Many calls span several messages, sent in order, each with its own `fns`. When enabled, `request` carries `"timeline":{"calls","messages","truncated"}` so a receiver can detect loss.

```json
{"v":1,"type":"timeline","app":"index.php","host":"web-1","pid":812,"req":41,"ts_ms":1797551708134,"calls":[[0,9800000,0,0,0],[120000,9500000,1,1,12],[300000,4100000,2,2,40]],"fns":["{main}","App\\Kernel::handle","App\\Repo::find"],"unit":"ns"}
```

`request`: one per request, sent last (after its `stacks`, `symbols`, `sql` and `io`). When there are queries or I/O it carries `"sql":{"calls","time_ns","messages"}` and `"io":{calls,errors,time_ns,bytes_read,bytes_written,"messages"}`: totals plus how many `sql`/`io` messages were sent, so a receiver can detect loss like with `datagrams`.

```json
{"v":1,"type":"request","app":"index.php","host":"web-1","pid":812,"req":41,"ts_ms":1797551708134,"wall_ns":1423909,"datagrams":1,"http":{"method":"POST","path":"/orders/42","status":500,"route":"/orders/{id}","content_length":3,"host":"shop.test","query_keys":["token","page"],"headers":{"x-request-id":"r-1"}},"mem":{"peak_bytes":34227728,"peak_real_bytes":67108864,"usage_bytes":34220152,"limit_bytes":67108864,"rss_bytes":70176768},"error":{"type":"E_ERROR","message":"Allowed memory size of 67108864 bytes exhausted (tried to allocate 2097152 bytes)","file":"/app/report.php","line":6}}
```

- Request identity: `host:pid:req:ts_ms`. `ts_ms` is identical in every message of one request.
- `wall_ns` is the sum of all self times (it equals the cachegrind `summary` time, within rounding), so a receiver can check it against what it received.
- `datagrams` is the number of `stacks` messages sent. Received fewer: that is the loss.
- A stack too long for one message is cut from the root side and starts with `...`.
- The `http` key is **absent** when the request is not HTTP (CLI). Inside it, `route` is `null` unless the application sets it. `content_length`, `host`, `query`/`query_keys` and `headers` appear only when known/enabled.

- `mem` is present on every request: `peak_bytes` (`memory_get_peak_usage(false)`), `peak_real_bytes` (`memory_get_peak_usage(true)`, the figure `memory_limit` is checked against; in a long-lived worker it can still include an earlier, larger request), `usage_bytes` (at the end of the request), `limit_bytes` (`memory_limit`, `-1` unlimited) and `rss_bytes` (process RSS, Linux only, omitted when unknown).
- `error` is present only when the request **ended on a fatal error** (`E_ERROR`, `E_CORE_ERROR`, `E_COMPILE_ERROR`), read from the engine's last error at shutdown: `type`, `message` (cut at 512 bytes), `file`, `line`. An out-of-memory kill shows up as `E_ERROR` with a message starting `Allowed memory size of N bytes exhausted`. Uncaught exceptions are also reported as `E_ERROR`. The message can contain data from the request, so treat it like a log line. **CLI limitation before PHP 8.2:** the CLI exits on an out-of-memory fatal without running module shutdown (observed on 7.4: plain PHP exits with status 1 and no RSHUTDOWN runs; the CI also shows no profile on 8.0 and 8.1), so such a CLI run produces no profile. Under PHP-FPM the OOM is reported on 7.4 too (tested); web requests are what the `request.error` field is for. A SIGKILL by the kernel OOM killer leaves no PHP error and no message at all.
- The `request` message must fit one datagram: if `http` + `mem` + `error` + the `sql`/`io` totals exceed the size limit, `http` is dropped first, then `error`, then the `sql`/`io` totals. `mem` is never dropped.

### HTTP context and privacy

Defaults are safe (AGENTS.md section 6): method, path **without** query string (the web server's `REQUEST_URI`, not the script: under PHP-FPM the engine reports `/index.php` for every route behind a front controller), status, size and `Host`.

- The query string is opt-in (`http_query`). The trigger parameter `PHP_PROFILER` is always removed from it.
- Headers are opt-in by allowlist. These are **never** sent, even if listed: `authorization`, `proxy-authorization`, `cookie`, `set-cookie`, `x-api-key`, `x-auth-token`, `x-csrf-token`, `x-xsrf-token`. Values are cut at 256 bytes. Names are lowercase.
- **Route template.** `route` is the framework's template (`/orders/{id}`), not the URL.
  - **Laravel: automatic.** The extension reads `Illuminate\Routing\Route::$uri` when the route runs (verified on a stock Laravel app under PHP-FPM). Nothing to install.
  - **Anything else: one call.** `php_profiler_set_route('/orders/{id}')` from your code; it always wins over detection. Symfony, with the real `HttpKernel`/`RouterListener`/`UrlMatcher` components (the full-stack FrameworkBundle was not tried):

    ```php
    $dispatcher->addListener(KernelEvents::REQUEST, function (RequestEvent $e) use ($routes) {
        $name = $e->getRequest()->attributes->get('_route');
        if ($name && function_exists('php_profiler_set_route') && ($r = $routes->get($name))) {
            php_profiler_set_route($r->getPath());   // with FrameworkBundle: $router->getRouteCollection()
        }
    }, -64); // after RouterListener (priority 32)
    ```

  - Without either, `route` is `null` and the receiver groups by `path`.

## Transports and what is lossless

| Transport | Loss | Notes |
|---|---|---|
| `udp://` | **Possible.** | Fire and forget, one message per datagram (<= 1400 B). Measured with the proof of concept that used the same datagrams: lossless up to about 20k datagrams/s per receiver, 39% loss at 50k/s with a 4 MB receive buffer. A typical request is 1 to 30 datagrams. Raise the receiver's buffer (`rmem_max`, Vector `receive_buffer_bytes`) first. |
| `tcp://` | None while the collector is reachable. | Newline-delimited JSON, same messages, persistent connection per process. Connect and write time out at 100 ms so a dead collector never stalls a request; a failed batch is **dropped, not re-sent** (re-sending could double count) and no reconnect is attempted for 5 s. |
| `file` | **None** (the only guaranteed path). | Appends the same lines to `<output_dir>/stacks.<script>.<pid>.<seq>.ndjson`. The ingester tails the files and checkpoints its position. You own cleanup of old files. |

With UDP or TCP, loss is **visible**: `datagrams` minus the distinct `stacks` messages received. If you cannot accept any loss, use `file`.

The local cachegrind/JSON files are still written. To avoid keeping them, point `output_dir` at a tmpfs or clean it periodically.

## Vector examples

Verified against Vector 0.64 (TCP and file sources, `file` sink); the UDP source uses the same JSON decoding and was verified earlier end to end into Pyroscope.

```yaml
sources:
  php_udp:
    type: socket
    mode: udp
    address: 0.0.0.0:9000
    max_length: 65507
    receive_buffer_bytes: 4194304
    decoding: { codec: json }
  php_tcp:
    type: socket
    mode: tcp
    address: 0.0.0.0:9001
    decoding: { codec: json }          # newline-delimited framing is the TCP default
  php_files:
    type: file
    include: ["/var/profiles/stacks.*.ndjson"]
    read_from: beginning
    # remove_after_secs: 3600          # clean up once fully read
transforms:
  php_files_json:
    type: remap
    inputs: [php_files]
    source: . = parse_json!(string!(.message))
sinks:
  out:
    type: console                      # or your store: ClickHouse, Loki, HTTP, ...
    inputs: [php_udp, php_tcp, php_files_json]
    encoding: { codec: json }
```

## Using the portal UI

[php-profiler-portal](https://github.com/stratecode/php-profiler-portal) ingests `stacks` and `request` on UDP :9000 through Vector into ClickHouse and shows them in a Vue UI:

```bash
git clone https://github.com/stratecode/php-profiler-portal && cd php-profiler-portal
docker compose up -d --wait             # UI on http://localhost:8080
PHP_PROFILER_UDP=127.0.0.1:9000 php -d extension=php_profiler -d php_profiler.enable=1 script.php
```

From another container on the compose network use `PHP_PROFILER_UDP=vector:9000`.
The portal's own docs describe how it stores and displays the data; what it
shows for these messages (loss counters, HTTP columns, route grouping) is
defined there, not here.

## What is verified

- `cargo test` and phpt 023/024: the stacks of a request, over `file` and TCP, add up to `wall_ns` and (within 2%) to the cachegrind summary; every message of a request shares one `ts_ms`; a dead TCP collector does not fail the request; the HTTP block has the expected fields and no secret (`Authorization`, `Cookie`, the trigger value, query values) appears anywhere in the output. HTTP capture was tested on the PHP built-in server.
- phpt 030: `sql` and `io` messages carry the queries (with the N+1 flag), files and the four ways of giving cURL a URL (init, setopt, setopt_array, refused connection); credentials and query strings in URLs and statement parameters never appear. Run on 8.3 and, with the musl build, on 7.4 (cURL handles are resources there).
- Real Vector 0.64: TCP and file sources received the messages intact.
- Real PHP-FPM (`tests/fpm/run.sh VER`, also in CI): nginx and 8 static workers in Docker, 123 concurrent requests (database route, exception, slow, out-of-memory); every request produced exactly one consistent profile, with the right `http` block, header, route and OOM flag, and no mixing between workers. The same was run by hand against a stock Laravel application (193 requests, 8 parallel: 193 profiles, 3 OOM flagged). Cookie and query triggers also work under FPM.
- **Not verified:** automatic `route` from a framework (see ROADMAP), behaviour with several threads (ZTS), UDP behaviour on a real network.

# Configuration reference (php.ini)

php_profiler is configured only through `php.ini` directives (plus two environment
variables, see the end). Everything is **off by default**: with `php_profiler.enable=0`
the extension installs no hooks and costs nothing.

The list below is the complete set registered by `ext/php_profiler.c`. Check it on
your installation with:

```bash
php --ri php_profiler          # version and whether profiling is on
php -r 'print_r(ini_get_all("php_profiler"));'   # every directive, default and current value
```

> `php --ri` shows only the state line, not the directives; use `ini_get_all()` for those.

## Minimum configuration

Only `enable` is required. Everything else has a safe default.

```ini
extension=php_profiler
php_profiler.enable=1
```

With only that, every request is profiled and written to `/tmp` (see
[Security](#security-checklist) before using it on a shared host).

## When a value is read

| Directive | Changeable in | Read |
|---|---|---|
| `php_profiler.enable` | `php.ini` / `conf.d` / `-d` only (`PHP_INI_SYSTEM`) | once, at PHP startup |
| all the others | anywhere (`PHP_INI_ALL`: php.ini, `-d`, FPM `php_admin_value`/`php_value`, `.user.ini`, `ini_set()`) | at the **start of each request** |

So `ini_set('php_profiler.…')` inside a script has **no effect on that request**
(checked: `ini_set('php_profiler.output_dir', '/nonexistent')` in the script still wrote
the profile to the configured directory). Set them before the request starts.
Invalid values never abort anything: they fall back to the default shown below.

## Directives

### Switch and trigger

| Directive | Default | Accepted values | Purpose |
|---|---|---|---|
| `php_profiler.enable` | `0` | `1`/`on`/`true`/`yes` enable; anything else disables | Master switch. `0` installs no hooks (no overhead). A restart of PHP/FPM is needed to change it. |
| `php_profiler.trigger` | `always` | Comma-separated list of `always`, `env`, `cookie`, `query` (case-insensitive) | Which request signal starts profiling. Unknown or empty values fall back to `always`. |
| `php_profiler.trigger_value` | *(empty)* | Any string | Secret for `env`, `cookie` and `query`. Compared in constant time. **An empty secret never matches**, so those three modes stay inert until you set it. |

How each mode fires (the secret is `trigger_value`):

| Mode | Signal |
|---|---|
| `always` | every request |
| `env` | environment variable `PHP_PROFILER_TRIGGER=<secret>` (CLI, workers) |
| `cookie` | cookie `PHP_PROFILER=<secret>` |
| `query` | query parameter `?PHP_PROFILER=<secret>` (URL-decoded before comparing) |

Modes combine: `trigger=env,cookie,query`.

### Output

| Directive | Default | Accepted values | Purpose |
|---|---|---|---|
| `php_profiler.output_dir` | `/tmp` | Absolute path; empty falls back to `/tmp` | Directory for the local files: `cachegrind.out.*`, `memory.*.json`, plus `sql.*`/`io.*` files when there is data. Must be writable by the PHP user. |
| `php_profiler.max_files` | `0` | Integer ≥ 0 (`0` = keep all) | Keep only the newest N profiles in `output_dir`, deleting older complete sets (same-stem cachegrind, SQL, I/O, memory and stream files; nothing else). |
| `php_profiler.timeline` | `off` | `on`/`1`/`true`/`yes` | Also send the calls of each request **in execution order** (`timeline` messages, see `docs/INGEST.md`) so a receiver can draw a flame chart. Needs `stream`. Costs memory and bytes per request, hence off by default. |
| `php_profiler.timeline_min_us` | `200` | Integer ≥ 0 (microseconds) | Calls shorter than this are not recorded individually (their time stays in their parent). |
| `php_profiler.timeline_max_calls` | `2000` | Integer 1..100000 | Most calls sent per request. Past it the shortest are dropped and the request says `"truncated":true`. Over UDP each 1400-byte datagram carries roughly 30 calls: prefer `tcp://` or `file` for large values. |

### What is captured

| Directive | Default | Accepted values | Purpose |
|---|---|---|---|
| `php_profiler.sql` | `1` | `1`/`on`/`true`/`yes` on; anything else off | Capture PDO queries (counts, timings, N+1 flag). |
| `php_profiler.sql_literals` | `redact` | `redact`, `keep` | `redact` replaces literals with `?`. `keep` stores SQL as written and may therefore store personal data. Any value other than `keep` redacts. |
| `php_profiler.sql_repeat_threshold` | `5` | Integer ≥ 0 | A query issued this many times from one call site is flagged `repeated` (the N+1 signal). Invalid → `5`. |
| `php_profiler.io` | `1` | `1`/`on`/`true`/`yes` on; anything else off | Capture file and stream I/O, including outgoing cURL calls. |

### Limits for busy environments

| Directive | Default | Accepted values | Purpose |
|---|---|---|---|
| `php_profiler.sample_rate` | `1` | Decimal `0`–`1` (`0.1` = 10 %) | Share of requests profiled under `always`. Requests carrying the secret (env/cookie/query) are never sampled out. Out-of-range or unparseable values mean `1` (data is never dropped by accident). `0` profiles nothing under `always`. |
| `php_profiler.min_wall_ms` | `0` | Decimal > 0 milliseconds; `0` or negative = off | Do not write or stream requests faster than this. The profiling cost is still paid; it only filters the output. |
| `php_profiler.max_paths` | `200000` | Integer > 0 | Memory bound for the streamed call-path set. Beyond it, new paths fold into their parent (total time unchanged) and the `request` message gets `"truncated":true`. |

### Streaming to a collector (Vector / portal)

| Directive | Default | Accepted values | Purpose |
|---|---|---|---|
| `php_profiler.stream` | *(empty = off)* | `udp://host:port`, `tcp://host:port`, bare `host:port` (= UDP), or `file` | Send each profiled request as NDJSON messages. `file` writes `stacks.*.ndjson` into `output_dir`. An invalid value disables streaming silently. If empty, the env var `PHP_PROFILER_UDP=host:port` is used instead (the INI wins when both are set). |
| `php_profiler.stream_max` | `0` | Integer bytes; values below `512` are raised to `512` | Maximum message size. `0` = 1400 for UDP, 16384 for TCP and file. |
| `php_profiler.http_headers` | *(empty)* | Comma-separated header names, e.g. `x-request-id,user-agent` | Request headers added to the streamed HTTP context. `authorization`, `proxy-authorization`, `cookie`, `set-cookie`, `x-api-key`, `x-auth-token`, `x-csrf-token` and `x-xsrf-token` are **never** sent, even if listed. Values are cut at 256 bytes. |
| `php_profiler.http_query` | `off` | `off`, `keys`, `full` | Query string in the HTTP context: nothing, parameter names only, or the raw string (may contain personal data). The `PHP_PROFILER` trigger parameter is always removed. |

Streaming follows `enable` and `trigger`: only profiled requests are sent. Message
formats are in [INGEST.md](INGEST.md).

## Environment variables

| Variable | Used by | Purpose |
|---|---|---|
| `PHP_PROFILER_TRIGGER` | `trigger=env` | The secret the process must carry to be profiled |
| `PHP_PROFILER_UDP` | `stream` | `host:port` alias for `php_profiler.stream=udp://host:port` when the INI is empty |

## Example: send traces to the local php-profiler-portal

The [portal](https://github.com/stratecode/php-profiler-portal) (`docker compose up -d`)
runs Vector listening on `127.0.0.1:9000/udp` and `127.0.0.1:9001/tcp`.

`conf.d/50-php_profiler.ini` for PHP on the host:

```ini
extension=php_profiler
php_profiler.enable=1

; Profile only requests that carry the secret (recommended outside throw-away dev boxes)
php_profiler.trigger=cookie,query,env
php_profiler.trigger_value=change-me

; UDP: fire and forget, never blocks a request. Use tcp://127.0.0.1:9001 for lossless delivery.
php_profiler.stream=udp://127.0.0.1:9000

; Optional context shown in the portal
php_profiler.http_headers=x-request-id
php_profiler.http_query=keys

; Keep local files bounded (the stream is sent before the files are written)
php_profiler.output_dir=/var/tmp/php-profiler
php_profiler.max_files=50
```

PHP in a container: `127.0.0.1` is the container itself, so point to the host
(`--add-host=host.docker.internal:host-gateway`, then
`php_profiler.stream=udp://host.docker.internal:9000`) or join the portal's compose
network (`--network php-profiler-portal_default`, `php_profiler.stream=udp://vector:9000`).
Without editing any ini: `PHP_PROFILER_UDP=host.docker.internal:9000`.

Quick check without the portal:

```bash
php -d extension=php_profiler -d php_profiler.enable=1 \
    -d php_profiler.stream=udp://127.0.0.1:9000 script.php
```

## Security checklist

- Keep `trigger` on `cookie`/`query`/`env` with a strong `trigger_value` on anything reachable from a network. `always` profiles every request.
- `output_dir` must **not** be web-accessible. Profiles can contain SQL parameters (only with `sql_literals=keep`), file paths and request data.
- Leave `sql_literals=redact` and `http_query` at `off` or `keys` unless you need more.
- The portal has no authentication and binds to `127.0.0.1`; do not expose it.

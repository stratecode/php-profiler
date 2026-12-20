//! Streams a request's exact folded stacks to an external ingester (Vector, the
//! portal, anything that reads JSON lines).
//!
//! Wire format (`docs/INGEST.md`): one JSON object per message, either `stacks`
//! (a slice of the request's `[stack, self_ns]` pairs) or `request` (one summary
//! per request, sent last). Every `stacks` message is self-contained and
//! additive, so there is no reassembly and a lost message only loses its slice.
//!
//! Transports:
//! * `udp://host:port`: one message per datagram (<= 1400 bytes by default).
//!   Fire and forget, lossy under load.
//! * `tcp://host:port`: the same messages, newline-delimited, on a persistent
//!   connection. No loss while the connection is up; if the collector is
//!   unreachable the batch is dropped (a request must never wait for it).
//! * `file`: the same lines appended to `<output_dir>/stacks.<script>.<pid>.<seq>.ndjson`
//!   for an ingester that tails files (Vector's `file` source). Lossless: files
//!   persist and ingesters checkpoint their position.

use crate::export::json::escape;
use crate::io::{IoCollector, IoStats, REPORT_PATHS};
use crate::sql::SqlCollector;
use std::cell::RefCell;
use std::io::Write;
use std::net::{TcpStream, ToSocketAddrs, UdpSocket};
use std::path::Path;
use std::sync::OnceLock;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Safe UDP payload: Ethernet MTU 1500 minus IP and UDP headers, with margin.
pub const DEFAULT_UDP_MAX: usize = 1400;
/// Line size for TCP and files, where no MTU applies.
pub const DEFAULT_LINE_MAX: usize = 16 * 1024;

const TCP_CONNECT_TIMEOUT: Duration = Duration::from_millis(100);
const TCP_WRITE_TIMEOUT: Duration = Duration::from_millis(100);
/// After a failed connection do not try again for this long: a dead collector
/// must not add its connect timeout to every request.
const TCP_RETRY_AFTER: Duration = Duration::from_secs(5);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    Udp(String),
    Tcp(String),
    File,
}

impl Target {
    /// `udp://host:port`, `tcp://host:port`, `file`. A bare `host:port` means UDP.
    /// Anything else (including an empty string) disables streaming.
    pub fn parse(s: &str) -> Option<Target> {
        let s = s.trim();
        if s.eq_ignore_ascii_case("file") {
            return Some(Target::File);
        }
        let (scheme, rest) = match s.split_once("://") {
            Some((sch, rest)) => (sch.to_ascii_lowercase(), rest),
            None => ("udp".to_owned(), s),
        };
        let valid = rest
            .rsplit_once(':')
            .is_some_and(|(h, p)| !h.is_empty() && p.parse::<u16>().is_ok());
        if !valid {
            return None;
        }
        match scheme.as_str() {
            "udp" => Some(Target::Udp(rest.to_owned())),
            "tcp" => Some(Target::Tcp(rest.to_owned())),
            _ => None,
        }
    }

    /// Largest message for this transport unless the user sets one.
    pub fn default_max(&self) -> usize {
        match self {
            Target::Udp(_) => DEFAULT_UDP_MAX,
            _ => DEFAULT_LINE_MAX,
        }
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct SendStats {
    /// Messages handed to the transport (stacks + request).
    pub sent: u32,
    /// Messages that could not be sent.
    pub dropped: u32,
    pub bytes: u64,
}

pub struct Meta<'a> {
    pub app: &'a str,
    pub host: &'a str,
    pub pid: u32,
    pub req: u64,
    pub wall_ns: u64,
    pub http: Option<&'a crate::http::HttpInfo>,
    pub mem: Option<MemInfo>,
    pub error: Option<&'a ErrInfo>,
    /// The per-request path cap was hit; some stacks are folded into their parent.
    pub truncated: bool,
    /// Queries of the request, sent as `sql` messages.
    pub sql: Option<&'a SqlCollector>,
    /// File and stream I/O (including outgoing HTTP), sent as `io` messages.
    pub io: Option<&'a IoCollector>,
    /// `repeat_threshold`: a query called this often from one call site is `repeated`.
    pub repeat: u32,
    /// Where the functions of the stacks are declared, sent as `symbols` messages.
    /// Only the ones this process has not sent yet (see `profiler::new_symbols`).
    pub symbols: &'a [Symbol],
    /// Ordered calls of the request, sent as `timeline` messages (opt-in).
    pub timeline: Option<&'a Timeline>,
}

/// The calls of a request in execution order.
#[derive(Debug, Default)]
pub struct Timeline {
    pub calls: Vec<TlEvent>,
    /// Some calls were left out (cap on calls per request).
    pub truncated: bool,
}

/// One call: start relative to the first call, duration, nesting depth, function
/// text as in `stacks`, and the line in the caller that made it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TlEvent {
    pub start_ns: u64,
    pub dur_ns: u64,
    pub depth: u32,
    pub name: String,
    pub line: u32,
}

/// Declaration site of a user function: the `Class::method` text used in stacks,
/// the file and the line where it starts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Symbol {
    pub name: String,
    pub file: String,
    pub line: u32,
}

/// Memory at the end of the request (`request.mem`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MemInfo {
    /// `memory_get_peak_usage(false)`.
    pub peak: i64,
    /// `memory_get_peak_usage(true)`: what `memory_limit` is checked against.
    pub peak_real: i64,
    /// `memory_get_usage(false)` at the end.
    pub usage: i64,
    /// `memory_limit` in bytes, -1 = unlimited.
    pub limit: i64,
    /// Process resident set size, when known (Linux).
    pub rss: Option<u64>,
}

impl MemInfo {
    fn to_json(self) -> String {
        let mut s = format!(
            "{{\"peak_bytes\":{},\"peak_real_bytes\":{},\"usage_bytes\":{},\"limit_bytes\":{}",
            self.peak, self.peak_real, self.usage, self.limit
        );
        if let Some(r) = self.rss {
            s.push_str(&format!(",\"rss_bytes\":{r}"));
        }
        s.push('}');
        s
    }
}

/// The fatal error a request ended on (`request.error`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ErrInfo {
    pub kind: &'static str,
    pub message: String,
    pub file: Option<String>,
    pub line: i32,
}

/// Name of a fatal error level (`E_ERROR` = 1, `E_CORE_ERROR` = 16, `E_COMPILE_ERROR` = 64).
pub fn error_kind(t: i32) -> &'static str {
    match t {
        t if t & 1 != 0 => "E_ERROR",
        t if t & 16 != 0 => "E_CORE_ERROR",
        _ => "E_COMPILE_ERROR",
    }
}

impl ErrInfo {
    fn to_json(&self) -> String {
        let mut end = self.message.len().min(512);
        while !self.message.is_char_boundary(end) {
            end -= 1;
        }
        let mut s = format!(
            "{{\"type\":\"{}\",\"message\":\"{}\"",
            self.kind,
            escape(&self.message[..end])
        );
        if let Some(f) = &self.file {
            s.push_str(&format!(
                ",\"file\":\"{}\",\"line\":{}",
                escape(f),
                self.line
            ));
        }
        s.push('}');
        s
    }
}

/// Smallest message size accepted, so a header always fits.
pub const MIN_MAX: usize = 512;

thread_local! {
    static UDP: RefCell<Option<(String, UdpSocket)>> = const { RefCell::new(None) };
    static TCP: RefCell<TcpState> = const { RefCell::new(TcpState { conn: None, failed_at: None }) };
}

struct TcpState {
    conn: Option<(String, TcpStream)>,
    failed_at: Option<Instant>,
}

/// Name of the machine, for the `host` field.
pub fn hostname() -> &'static str {
    static HOST: OnceLock<String> = OnceLock::new();
    HOST.get_or_init(|| {
        std::env::var("HOSTNAME")
            .ok()
            .filter(|h| !h.is_empty())
            .or_else(|| {
                std::fs::read_to_string("/etc/hostname")
                    .ok()
                    .map(|s| s.trim().to_owned())
                    .filter(|h| !h.is_empty())
            })
            .unwrap_or_else(|| "unknown".to_owned())
    })
}

pub fn now_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis())
}

fn header(m: &Meta, ts_ms: u128) -> String {
    format!(
        "{{\"v\":1,\"type\":\"stacks\",\"app\":\"{}\",\"host\":\"{}\",\"pid\":{},\"req\":{},\"ts_ms\":{},\"unit\":\"ns\",\"samples\":[",
        escape(m.app),
        escape(m.host),
        m.pid,
        m.req,
        ts_ms
    )
}

/// Keeps a stack inside `budget` bytes of JSON by cutting frames from the root side.
fn fit(stack: &str, budget: usize) -> String {
    let e = escape(stack);
    if e.len() <= budget {
        return e;
    }
    // Cut the raw text (not the escaped one) so no escape sequence is split.
    let keep = budget.saturating_sub(3);
    let (mut len, mut cut) = (0, stack.len());
    for (i, c) in stack.char_indices().rev() {
        let l = escape(c.encode_utf8(&mut [0; 4])).len();
        if len + l > keep {
            break;
        }
        len += l;
        cut = i;
    }
    format!("...{}", escape(&stack[cut..]))
}

/// Splits the stacks into `stacks` messages of at most `max` bytes.
pub fn pack(m: &Meta, folded: &[(String, u64)], max: usize, ts_ms: u128) -> Vec<String> {
    let head = header(m, ts_ms);
    let tail = "]}";
    let budget = max.saturating_sub(head.len() + tail.len() + 32);
    let mut out = Vec::new();
    let mut cur = head.clone();
    let mut first = true;
    for (stack, ns) in folded {
        let item = format!("[\"{}\",{}]", fit(stack, budget), ns);
        if !first && cur.len() + item.len() + 1 + tail.len() > max {
            cur.push_str(tail);
            out.push(std::mem::replace(&mut cur, head.clone()));
            first = true;
        }
        if !first {
            cur.push(',');
        }
        cur.push_str(&item);
        first = false;
    }
    if !first {
        cur.push_str(tail);
        out.push(cur);
    }
    out
}

/// The `stacks` messages of a request followed by its `request` summary.
pub fn messages(m: &Meta, folded: &[(String, u64)], max: usize, ts_ms: u128) -> Vec<String> {
    let mut msgs = pack(m, folded, max, ts_ms);
    let n = msgs.len();
    let sql_msgs = m
        .sql
        .map_or_else(Vec::new, |c| sql_messages(m, c, max, ts_ms));
    let io_msgs =
        m.io.map_or_else(Vec::new, |c| io_messages(m, c, max, ts_ms));
    let tl_msgs = m
        .timeline
        .map_or_else(Vec::new, |t| timeline_messages(m, t, max, ts_ms));
    let build = |http: bool, error: bool, detail: bool| {
        let mut extra = String::new();
        if let (true, Some(c)) = (detail, m.sql.filter(|c| !c.is_empty())) {
            extra.push_str(&format!(
                ",\"sql\":{{\"calls\":{},\"time_ns\":{},\"messages\":{}}}",
                c.total_calls(),
                c.total_ns(),
                sql_msgs.len()
            ));
        }
        if let (true, Some(c)) = (detail, m.io.filter(|c| !c.is_empty())) {
            let t = c.total();
            extra.push_str(&format!(
                ",\"io\":{{{},\"messages\":{}}}",
                io_json(&t),
                io_msgs.len()
            ));
        }
        if let (true, Some(t)) = (detail, m.timeline) {
            extra.push_str(&format!(
                ",\"timeline\":{{\"calls\":{},\"messages\":{},\"truncated\":{}}}",
                t.calls.len(),
                tl_msgs.len(),
                t.truncated
            ));
        }
        if let (true, Some(h)) = (http, m.http) {
            extra.push_str(&format!(",\"http\":{}", h.to_json()));
        }
        if let Some(mem) = m.mem {
            extra.push_str(&format!(",\"mem\":{}", mem.to_json()));
        }
        if let (true, Some(e)) = (error, m.error) {
            extra.push_str(&format!(",\"error\":{}", e.to_json()));
        }
        if m.truncated {
            extra.push_str(",\"truncated\":true");
        }
        format!(
            "{{\"v\":1,\"type\":\"request\",\"app\":\"{}\",\"host\":\"{}\",\"pid\":{},\"req\":{},\"ts_ms\":{},\"wall_ns\":{},\"datagrams\":{}{}}}",
            escape(m.app),
            escape(m.host),
            m.pid,
            m.req,
            ts_ms,
            m.wall_ns,
            n,
            extra
        )
    };
    // The request message must fit one datagram: optional blocks go first, http before error.
    let mut req = build(true, true, true);
    if req.len() > max {
        req = build(false, true, true);
    }
    if req.len() > max {
        req = build(false, false, true);
    }
    if req.len() > max {
        req = build(false, false, false);
    }
    msgs.extend(symbol_messages(m, max, ts_ms));
    msgs.extend(tl_msgs);
    msgs.extend(sql_msgs);
    msgs.extend(io_msgs);
    msgs.push(req);
    msgs
}

/// Longest SQL text sent per query; the full normalised text stays in `sql.<script>.json`.
const SQL_CAP: usize = 1024;
/// Call sites listed per query.
const CALLERS_CAP: usize = 3;
/// Longest function name or path sent.
const NAME_CAP: usize = 256;

/// `s` cut to at most `n` bytes on a char boundary, with `...` appended when cut.
fn cut(s: &str, n: usize) -> String {
    if s.len() <= n {
        return s.to_owned();
    }
    let mut end = n.saturating_sub(3);
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}...", &s[..end])
}

fn io_json(s: &IoStats) -> String {
    format!(
        "\"calls\":{},\"errors\":{},\"time_ns\":{},\"bytes_read\":{},\"bytes_written\":{}",
        s.calls, s.errors, s.time_ns, s.bytes_read, s.bytes_written
    )
}

fn head_of(m: &Meta, ty: &str, key: &str, ts_ms: u128) -> String {
    format!(
        "{{\"v\":1,\"type\":\"{ty}\",\"app\":\"{}\",\"host\":\"{}\",\"pid\":{},\"req\":{},\"ts_ms\":{},\"{key}\":[",
        escape(m.app),
        escape(m.host),
        m.pid,
        m.req,
        ts_ms
    )
}

/// Packs ready-made JSON items into messages of at most `max` bytes.
fn pack_items(head: &str, items: &[String], max: usize) -> Vec<String> {
    let tail = "]}";
    let mut out = Vec::new();
    let mut cur = head.to_owned();
    let mut first = true;
    for item in items {
        if !first && cur.len() + item.len() + 1 + tail.len() > max {
            cur.push_str(tail);
            out.push(std::mem::replace(&mut cur, head.to_owned()));
            first = true;
        }
        if !first {
            cur.push(',');
        }
        cur.push_str(item);
        first = false;
    }
    if !first {
        cur.push_str(tail);
        out.push(cur);
    }
    out
}

/// Builds an item with `make(cap)` and halves `cap` until it fits `budget`.
fn fitted(budget: usize, start: usize, make: impl Fn(usize) -> String) -> String {
    let mut cap = start;
    loop {
        let item = make(cap);
        if item.len() <= budget || cap <= 16 {
            return item;
        }
        cap /= 2;
    }
}

/// `symbols` messages: declaration file and line of the functions in the stacks.
fn symbol_messages(m: &Meta, max: usize, ts_ms: u128) -> Vec<String> {
    if m.symbols.is_empty() {
        return Vec::new();
    }
    let head = head_of(m, "symbols", "fns", ts_ms);
    let budget = max.saturating_sub(head.len() + 8);
    let items: Vec<String> = m
        .symbols
        .iter()
        .map(|s| {
            fitted(budget, NAME_CAP, |cap| {
                format!(
                    "{{\"n\":\"{}\",\"f\":\"{}\",\"l\":{}}}",
                    escape(&s.name),
                    escape(&cut(&s.file, cap.max(16))),
                    s.line
                )
            })
        })
        .collect();
    pack_items(&head, &items, max)
}

/// `timeline` messages: the calls in execution order. Each message is self-contained: it
/// carries its own function-name table (`fns`) and each call is
/// `[start_ns, dur_ns, depth, fn_index, line]`. A request spans as many messages as needed,
/// in order, and every message says where its first call starts.
fn timeline_messages(m: &Meta, t: &Timeline, max: usize, ts_ms: u128) -> Vec<String> {
    if t.calls.is_empty() {
        return Vec::new();
    }
    let head = head_of(m, "timeline", "calls", ts_ms);
    let mut out = Vec::new();
    let mut names: Vec<&str> = Vec::new();
    let mut items: Vec<String> = Vec::new();
    let mut size = 0usize;
    // Fixed part of the tail: `],"fns":[...]}` plus the `unit` field, counted exactly below.
    let flush = |names: &mut Vec<&str>, items: &mut Vec<String>, out: &mut Vec<String>| {
        if items.is_empty() {
            return;
        }
        let fns: Vec<String> = names
            .iter()
            .map(|n| format!("\"{}\"", escape(&cut(n, NAME_CAP))))
            .collect();
        out.push(format!(
            "{head}{}],\"fns\":[{}],\"unit\":\"ns\"}}",
            items.join(","),
            fns.join(",")
        ));
        names.clear();
        items.clear();
    };
    let tail_base = "],\"fns\":[],\"unit\":\"ns\"}".len();
    for c in &t.calls {
        let name = cut(&c.name, NAME_CAP);
        let known = names.iter().position(|n| *n == c.name.as_str());
        let extra_name = if known.is_some() {
            0
        } else {
            escape(&name).len() + 3
        };
        let idx = known.unwrap_or(names.len());
        let item = format!(
            "[{},{},{},{},{}]",
            c.start_ns, c.dur_ns, c.depth, idx, c.line
        );
        let projected = head.len() + tail_base + size + item.len() + 1 + extra_name;
        if !items.is_empty() && projected > max {
            flush(&mut names, &mut items, &mut out);
            size = 0;
            // Re-index against the empty table of the new message.
            let item = format!("[{},{},{},0,{}]", c.start_ns, c.dur_ns, c.depth, c.line);
            size += item.len() + 1 + escape(&name).len() + 3;
            names.push(&c.name);
            items.push(item);
            continue;
        }
        size += item.len() + 1 + extra_name;
        if known.is_none() {
            names.push(&c.name);
        }
        items.push(item);
    }
    flush(&mut names, &mut items, &mut out);
    out
}

/// `sql` messages: one entry per distinct query, in order of first appearance.
fn sql_messages(m: &Meta, c: &SqlCollector, max: usize, ts_ms: u128) -> Vec<String> {
    if c.is_empty() {
        return Vec::new();
    }
    let head = head_of(m, "sql", "queries", ts_ms);
    let budget = max.saturating_sub(head.len() + 8);
    let items: Vec<String> = c
        .queries()
        .map(|(kind, sql, s)| {
            fitted(budget, SQL_CAP, |cap| {
                let mut callers: Vec<_> = s.callers.iter().collect();
                callers.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
                let callers = callers
                    .into_iter()
                    .take(if cap < SQL_CAP { 1 } else { CALLERS_CAP })
                    .map(|((f, l), n)| {
                        format!(
                            "{{\"function\":\"{}\",\"line\":{l},\"count\":{n}}}",
                            escape(&cut(f, cap.min(NAME_CAP)))
                        )
                    })
                    .collect::<Vec<_>>()
                    .join(",");
                format!(
                    "{{\"kind\":\"{}\",\"sql\":\"{}\",\"count\":{},\"errors\":{},\"total_ns\":{},\"max_ns\":{},\"rows\":{},\"repeated\":{},\"callers\":[{}]}}",
                    kind.as_str(),
                    escape(&cut(sql, cap)),
                    s.count,
                    s.errors,
                    s.total_ns,
                    s.max_ns,
                    s.rows.map_or("null".to_owned(), |r| r.to_string()),
                    s.repeated(m.repeat),
                    callers
                )
            })
        })
        .collect();
    pack_items(&head, &items, max)
}

/// `io` messages: one entry per function (`function`) and per path (`path`, top by time).
fn io_messages(m: &Meta, c: &IoCollector, max: usize, ts_ms: u128) -> Vec<String> {
    if c.is_empty() {
        return Vec::new();
    }
    let head = head_of(m, "io", "ops", ts_ms);
    let budget = max.saturating_sub(head.len() + 8);
    let mut items: Vec<String> = c
        .functions()
        .map(|(f, s)| {
            fitted(budget, NAME_CAP, |cap| {
                format!(
                    "{{\"function\":\"{}\",{}}}",
                    escape(&cut(f, cap)),
                    io_json(s)
                )
            })
        })
        .collect();
    items.extend(c.top_paths(REPORT_PATHS).into_iter().map(|(p, s)| {
        fitted(budget, NAME_CAP, |cap| {
            format!("{{\"path\":\"{}\",{}}}", escape(&cut(p, cap)), io_json(s))
        })
    }));
    pack_items(&head, &items, max)
}

/// Hands the messages to the transport. Never blocks for long and never fails the request.
pub fn send(target: &Target, dir: &Path, stem: &str, msgs: &[String]) -> SendStats {
    match target {
        Target::Udp(addr) => send_udp(addr, msgs),
        Target::Tcp(addr) => send_tcp(addr, msgs),
        Target::File => send_file(dir, stem, msgs),
    }
}

fn send_udp(addr: &str, msgs: &[String]) -> SendStats {
    let mut st = SendStats::default();
    UDP.with(|s| {
        let mut s = s.borrow_mut();
        if s.as_ref().map(|(t, _)| t.as_str()) != Some(addr) {
            *s = UdpSocket::bind("0.0.0.0:0")
                .and_then(|u| u.set_nonblocking(true).map(|()| u))
                .and_then(|u| u.connect(addr).map(|()| u))
                .ok()
                .map(|u| (addr.to_owned(), u));
        }
        let Some((_, sock)) = s.as_ref() else {
            st.dropped = msgs.len() as u32;
            return;
        };
        for p in msgs {
            match sock.send(p.as_bytes()) {
                Ok(n) => {
                    st.sent += 1;
                    st.bytes += n as u64;
                }
                Err(_) => st.dropped += 1,
            }
        }
    });
    st
}

fn connect_tcp(addr: &str) -> Option<TcpStream> {
    let sa = addr.to_socket_addrs().ok()?.next()?;
    let c = TcpStream::connect_timeout(&sa, TCP_CONNECT_TIMEOUT).ok()?;
    c.set_write_timeout(Some(TCP_WRITE_TIMEOUT)).ok()?;
    c.set_nodelay(true).ok()?;
    Some(c)
}

fn send_tcp(addr: &str, msgs: &[String]) -> SendStats {
    let mut st = SendStats::default();
    TCP.with(|s| {
        let mut s = s.borrow_mut();
        if s.conn.as_ref().map(|(t, _)| t.as_str()) != Some(addr) {
            s.conn = None;
        }
        if s.conn.is_none() {
            if s.failed_at.is_some_and(|t| t.elapsed() < TCP_RETRY_AFTER) {
                st.dropped = msgs.len() as u32;
                return;
            }
            match connect_tcp(addr) {
                Some(c) => {
                    s.conn = Some((addr.to_owned(), c));
                    s.failed_at = None;
                }
                None => {
                    s.failed_at = Some(Instant::now());
                    st.dropped = msgs.len() as u32;
                    return;
                }
            }
        }
        let mut buf = String::with_capacity(msgs.iter().map(|m| m.len() + 1).sum());
        for m in msgs {
            buf.push_str(m);
            buf.push('\n');
        }
        let ok = s
            .conn
            .as_mut()
            .is_some_and(|(_, c)| c.write_all(buf.as_bytes()).is_ok());
        if ok {
            st.sent = msgs.len() as u32;
            st.bytes = buf.len() as u64;
        } else {
            // How much arrived is unknown, so the batch is not re-sent (it would double count).
            s.conn = None;
            s.failed_at = Some(Instant::now());
            st.dropped = msgs.len() as u32;
        }
    });
    st
}

fn send_file(dir: &Path, stem: &str, msgs: &[String]) -> SendStats {
    let mut buf = String::new();
    for m in msgs {
        buf.push_str(m);
        buf.push('\n');
    }
    let path = dir.join(format!("stacks.{stem}.ndjson"));
    match std::fs::write(&path, &buf) {
        Ok(()) => SendStats {
            sent: msgs.len() as u32,
            dropped: 0,
            bytes: buf.len() as u64,
        },
        Err(_) => SendStats {
            sent: 0,
            dropped: msgs.len() as u32,
            bytes: 0,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};
    use std::net::{TcpListener, UdpSocket};

    fn meta() -> Meta<'static> {
        Meta {
            app: "app",
            host: "h",
            pid: 1,
            req: 7,
            wall_ns: 9,
            http: None,
            mem: None,
            error: None,
            truncated: false,
            sql: None,
            io: None,
            repeat: 5,
            symbols: &[],
            timeline: None,
        }
    }

    #[test]
    fn timeline_messages_fit_keep_order_and_resolve_names() {
        let calls: Vec<TlEvent> = (0..300u64)
            .map(|i| TlEvent {
                start_ns: i * 1000,
                dur_ns: 900,
                depth: (i % 3) as u32,
                name: format!("App\\\\Svc{}::run", i % 40),
                line: 10 + i as u32,
            })
            .collect();
        let tl = Timeline {
            calls: calls.clone(),
            truncated: true,
        };
        let mut m = meta();
        m.timeline = Some(&tl);
        let msgs = messages(&m, &many(1), 1400, 1);
        assert!(msgs.iter().all(|x| x.len() <= 1400));
        let parts: Vec<&String> = msgs
            .iter()
            .filter(|x| x.contains("\"type\":\"timeline\""))
            .collect();
        assert!(parts.len() > 2);
        // Decode: every call keeps its start and its name through the per-message table.
        let mut got = Vec::new();
        for p in &parts {
            let calls_s =
                &p[p.find("\"calls\":[").unwrap() + 9..p.find("],\"fns\":[").unwrap() + 1];
            let fns_s = &p[p.find("\"fns\":[").unwrap() + 7..p.find("],\"unit\"").unwrap() + 1];
            let fns: Vec<String> = fns_s
                .trim_matches(|c| c == '[' || c == ']')
                .split("\",\"")
                .map(|x| x.trim_matches('"').replace("\\\\\\\\", "\\\\"))
                .collect();
            for it in calls_s
                .trim_start_matches('[')
                .trim_end_matches(']')
                .split("],[")
            {
                let f: Vec<u64> = it
                    .trim_matches(|c| c == '[' || c == ']')
                    .split(',')
                    .map(|x| x.parse().unwrap())
                    .collect();
                got.push((f[0], fns[f[3] as usize].clone()));
            }
        }
        assert_eq!(got.len(), 300);
        assert_eq!(got[0], (0, "App\\\\Svc0::run".to_owned()));
        assert!(
            got.windows(2).all(|w| w[0].0 < w[1].0),
            "execution order is kept across messages"
        );
        let req = msgs.last().unwrap();
        assert!(
            req.contains(&format!(
                "\"timeline\":{{\"calls\":300,\"messages\":{},\"truncated\":true}}",
                parts.len()
            )),
            "{req}"
        );
        assert!(messages(&meta(), &many(1), 1400, 1)
            .iter()
            .all(|x| !x.contains("timeline")));
    }

    #[test]
    fn symbols_fit_the_datagram_and_name_the_declaration() {
        let syms: Vec<Symbol> = (0..200)
            .map(|i| Symbol {
                name: format!("App\\Svc{i}::run"),
                file: format!("/var/www/src/App/Svc{i}.php"),
                line: 10 + i,
            })
            .collect();
        let mut m = meta();
        m.symbols = &syms;
        let msgs = messages(&m, &many(1), 1400, 1);
        let sym: Vec<&String> = msgs
            .iter()
            .filter(|x| x.contains("\"type\":\"symbols\""))
            .collect();
        assert!(sym.len() > 1, "200 symbols need several datagrams");
        assert!(msgs.iter().all(|x| x.len() <= 1400));
        assert!(sym[0]
            .contains("{\"n\":\"App\\\\Svc0::run\",\"f\":\"/var/www/src/App/Svc0.php\",\"l\":10}"));
        let total: usize = sym.iter().map(|x| x.matches("\"n\":").count()).sum();
        assert_eq!(total, 200);
        assert!(msgs.last().unwrap().contains("\"type\":\"request\""));
        // Nothing new: no message.
        assert!(messages(&meta(), &many(1), 1400, 1)
            .iter()
            .all(|x| !x.contains("symbols")));
    }

    fn many(n: u64) -> Vec<(String, u64)> {
        (0..n)
            .map(|i| {
                (
                    format!("{{main}};ctrl::run;svc::step{i};repo::find"),
                    1000 + i,
                )
            })
            .collect()
    }

    /// Sum of the `[stack,ns]` pairs of a `stacks` message, without a JSON parser.
    fn sum_samples(msg: &str) -> u64 {
        let body = &msg[msg.find("\"samples\":[").unwrap() + 11..msg.len() - 2];
        body.split("],[")
            .map(|p| p.trim_matches(|c| c == '[' || c == ']'))
            .map(|p| p.rsplit(',').next().unwrap().parse::<u64>().unwrap())
            .sum()
    }

    #[test]
    fn targets_parse() {
        assert_eq!(Target::parse("file"), Some(Target::File));
        assert_eq!(
            Target::parse("udp://127.0.0.1:9000"),
            Some(Target::Udp("127.0.0.1:9000".into()))
        );
        assert_eq!(
            Target::parse(" tcp://vector:9000 "),
            Some(Target::Tcp("vector:9000".into()))
        );
        assert_eq!(
            Target::parse("vector:9000"),
            Some(Target::Udp("vector:9000".into()))
        );
        for bad in [
            "",
            "tcp://",
            "tcp://host",
            "http://h:80",
            "udp://h:99999",
            ":9000",
        ] {
            assert_eq!(Target::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn messages_respect_the_limit_and_keep_every_sample() {
        let folded = many(500);
        let want: u64 = folded.iter().map(|(_, n)| n).sum();
        let msgs = messages(&meta(), &folded, 1400, 42);
        assert!(msgs.iter().all(|p| p.len() <= 1400));
        let (req, stacks) = msgs.split_last().unwrap();
        assert!(stacks.len() > 1);
        assert!(stacks
            .iter()
            .all(|p| p.starts_with("{\"v\":1,\"type\":\"stacks\"")));
        assert_eq!(stacks.iter().map(|p| sum_samples(p)).sum::<u64>(), want);
        // every stacks message of the request carries the same timestamp
        assert!(stacks.iter().all(|p| p.contains("\"ts_ms\":42,")));
        assert!(req.contains("\"type\":\"request\""));
        assert!(req.contains(&format!("\"datagrams\":{}", stacks.len())));
    }

    #[test]
    fn oversized_stack_is_cut_from_the_root_side() {
        let deep = (0..400)
            .map(|i| format!("f{i}"))
            .collect::<Vec<_>>()
            .join(";");
        let d = pack(&meta(), &[(deep, 5)], 1400, 0);
        assert_eq!(d.len(), 1);
        assert!(d[0].len() <= 1400);
        assert!(d[0].contains("...") && d[0].contains("f399"));
    }

    #[test]
    fn cutting_never_splits_an_escape_sequence() {
        // a stack made of quotes: every char is two bytes once escaped
        let stack = "\"".repeat(2000);
        let d = pack(&meta(), &[(stack, 5)], 1400, 0);
        assert_eq!(d.len(), 1);
        assert!(d[0].len() <= 1400);
        let body = &d[0][d[0].find("\"samples\":[[\"...").unwrap() + 16..];
        // after the marker only complete \" pairs remain
        let inner = &body[..body.find("\",5]").unwrap()];
        assert!(inner.len() % 2 == 0 && inner.matches("\\\"").count() * 2 == inner.len());
    }

    #[test]
    fn names_are_escaped() {
        let d = pack(&meta(), &[("a\"b;c".into(), 1)], 1400, 0);
        assert!(d[0].contains("a\\\"b;c"));
    }

    #[test]
    fn udp_delivers_every_datagram_to_a_receiver() {
        let rx = UdpSocket::bind("127.0.0.1:0").unwrap();
        rx.set_read_timeout(Some(Duration::from_millis(500)))
            .unwrap();
        let addr = rx.local_addr().unwrap().to_string();
        let folded = many(60);
        let want: u64 = folded.iter().map(|(_, n)| n).sum();
        let msgs = messages(&meta(), &folded, 1400, 1);
        let st = send(&Target::Udp(addr), Path::new("."), "x", &msgs);
        assert_eq!((st.sent as usize, st.dropped), (msgs.len(), 0));
        let mut got = 0u64;
        let mut n = 0;
        let mut buf = [0u8; 2048];
        while let Ok(len) = rx.recv(&mut buf) {
            let s = std::str::from_utf8(&buf[..len]).unwrap();
            if s.contains("\"type\":\"stacks\"") {
                got += sum_samples(s);
            }
            n += 1;
            if n == msgs.len() {
                break;
            }
        }
        assert_eq!(n, msgs.len());
        assert_eq!(got, want);
    }

    #[test]
    fn tcp_delivers_lines_in_order_and_reuses_the_connection() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap().to_string();
        let folded = many(40);
        let want: u64 = folded.iter().map(|(_, n)| n).sum();
        let target = Target::Tcp(addr);
        let a = messages(&meta(), &folded, 1400, 1);
        let b = messages(&meta(), &folded, 1400, 2);
        let (sa, sb) = (
            send(&target, Path::new("."), "x", &a),
            send(&target, Path::new("."), "x", &b),
        );
        assert_eq!((sa.dropped, sb.dropped), (0, 0));
        // one connection carried both requests
        let (conn, _) = l.accept().unwrap();
        conn.set_read_timeout(Some(Duration::from_millis(500)))
            .unwrap();
        let mut lines = Vec::new();
        for line in BufReader::new(conn).lines() {
            match line {
                Ok(l) => lines.push(l),
                Err(_) => break,
            }
            if lines.len() == a.len() + b.len() {
                break;
            }
        }
        assert_eq!(lines.len(), a.len() + b.len());
        let stacks: Vec<&String> = lines
            .iter()
            .filter(|l| l.contains("\"type\":\"stacks\""))
            .collect();
        assert_eq!(stacks.iter().map(|l| sum_samples(l)).sum::<u64>(), want * 2);
        assert!(lines[a.len() - 1].contains("\"type\":\"request\""));
    }

    #[test]
    fn tcp_to_a_closed_port_drops_without_blocking() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap().to_string();
        drop(l);
        let msgs = messages(&meta(), &many(5), 1400, 1);
        let t0 = Instant::now();
        let st = send(&Target::Tcp(addr.clone()), Path::new("."), "x", &msgs);
        assert_eq!((st.sent, st.dropped as usize), (0, msgs.len()));
        // a second attempt inside the retry window does not even try to connect
        let t1 = Instant::now();
        let st = send(&Target::Tcp(addr), Path::new("."), "x", &msgs);
        assert_eq!(st.sent, 0);
        assert!(t1.elapsed() < Duration::from_millis(20));
        assert!(t0.elapsed() < Duration::from_secs(1));
    }

    #[test]
    fn file_target_writes_one_line_per_message() {
        let dir = std::env::temp_dir().join(format!("pp_stream_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let folded = many(30);
        let want: u64 = folded.iter().map(|(_, n)| n).sum();
        let msgs = messages(&meta(), &folded, 16384, 1);
        let st = send(&Target::File, &dir, "t.1.0", &msgs);
        assert_eq!(st.dropped, 0);
        let text = std::fs::read_to_string(dir.join("stacks.t.1.0.ndjson")).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), msgs.len());
        let got: u64 = lines
            .iter()
            .filter(|l| l.contains("\"type\":\"stacks\""))
            .map(|l| sum_samples(l))
            .sum();
        assert_eq!(got, want);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn request_carries_mem_and_fatal_and_drops_optional_blocks_to_fit() {
        let err = ErrInfo {
            kind: "E_ERROR",
            message: "Allowed memory size of 134217728 bytes exhausted".into(),
            file: Some("/app/x.php".into()),
            line: 7,
        };
        let mut m = meta();
        m.mem = Some(MemInfo {
            peak: 1,
            peak_real: 2,
            usage: 3,
            limit: -1,
            rss: Some(4),
        });
        m.error = Some(&err);
        let r = messages(&m, &[("a".into(), 1)], 1400, 5).pop().unwrap();
        assert!(r.contains("\"mem\":{\"peak_bytes\":1,\"peak_real_bytes\":2,\"usage_bytes\":3,\"limit_bytes\":-1,\"rss_bytes\":4}"));
        assert!(r.contains("\"error\":{\"type\":\"E_ERROR\",\"message\":\"Allowed memory size"));
        assert!(r.contains("\"file\":\"/app/x.php\",\"line\":7"));
        // Too small for the error block: it is dropped, mem stays.
        let r = messages(&m, &[("a".into(), 1)], 300, 5).pop().unwrap();
        assert!(r.contains("\"mem\"") && !r.contains("\"error\""));
        assert_eq!(error_kind(1), "E_ERROR");
        assert_eq!(error_kind(64), "E_COMPILE_ERROR");
    }

    #[test]
    fn sql_and_io_travel_in_their_own_messages_and_fit() {
        use crate::io::IoKind;
        use crate::sql::{SqlEvent, SqlKind};
        let mut sql = SqlCollector::new();
        for i in 0..40 {
            sql.record(SqlEvent {
                kind: SqlKind::Query,
                sql: format!(
                    "SELECT * FROM t{i} WHERE note = '{}'",
                    "x\u{e9}\n".repeat(900)
                ),
                duration_ns: 10,
                rows: None,
                ok: i % 2 == 0,
                caller: "Repo::find".into(),
                call_line: 3,
            });
        }
        for _ in 0..6 {
            sql.record(SqlEvent {
                kind: SqlKind::Query,
                sql: "SELECT 1".into(),
                duration_ns: 5,
                rows: None,
                ok: true,
                caller: "Loop::run".into(),
                call_line: 8,
            });
        }
        let mut io = IoCollector::new();
        io.record(
            "file_get_contents",
            IoKind::Read,
            Some("/etc/hosts"),
            50,
            12,
            true,
        );
        io.record(
            "curl_exec",
            IoKind::Read,
            Some("https://api.test/v1"),
            70,
            0,
            false,
        );
        let mut m = meta();
        m.sql = Some(&sql);
        m.io = Some(&io);
        let msgs = messages(&m, &[("a".into(), 1)], 1400, 5);
        assert!(
            msgs.iter().all(|x| x.len() <= 1400),
            "every message fits a datagram"
        );
        let sqls: Vec<_> = msgs
            .iter()
            .filter(|x| x.contains("\"type\":\"sql\""))
            .collect();
        let ios: Vec<_> = msgs
            .iter()
            .filter(|x| x.contains("\"type\":\"io\""))
            .collect();
        assert!(sqls.len() > 1 && ios.len() == 1);
        assert!(sqls.iter().any(|x| x.contains("\"repeated\":true")));
        let req = msgs.last().unwrap();
        assert!(req.contains(&format!(
            "\"sql\":{{\"calls\":46,\"time_ns\":{},\"messages\":{}}}",
            sql.total_ns(),
            sqls.len()
        )));
        assert!(req.contains("\"io\":{\"calls\":2,\"errors\":1,\"time_ns\":120,\"bytes_read\":12,\"bytes_written\":0,\"messages\":1}"));
        assert!(
            ios[0].contains("{\"function\":\"curl_exec\"")
                && ios[0].contains("{\"path\":\"https://api.test/v1\"")
        );
        // Without data there are no messages and no blocks.
        let empty = SqlCollector::new();
        m.sql = Some(&empty);
        m.io = None;
        let msgs = messages(&m, &[("a".into(), 1)], 1400, 5);
        assert_eq!(msgs.len(), 2);
        assert!(!msgs[1].contains("\"sql\""));
    }
}

//! File and stream I/O aggregation. Pure Rust, no Zend types.

use std::collections::{BTreeMap, HashMap};

/// Distinct paths tracked per request; further paths are only counted.
pub const MAX_PATHS: usize = 500;
/// Paths written to the report.
pub const REPORT_PATHS: usize = 100;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IoKind {
    Read,
    Write,
    Meta,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bytes {
    None,
    /// Length of the returned string.
    StringLen,
    /// The returned integer.
    Int,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IoOp {
    pub kind: IoKind,
    /// The first argument is a path or URL.
    pub path_arg: bool,
    pub bytes: Bytes,
}

const fn op(kind: IoKind, path_arg: bool, bytes: Bytes) -> Option<IoOp> {
    Some(IoOp {
        kind,
        path_arg,
        bytes,
    })
}

/// Maps a PHP function name to the I/O operation it performs.
pub fn classify(name: &str) -> Option<IoOp> {
    use Bytes::*;
    use IoKind::*;
    match name {
        "file_get_contents" => op(Read, true, StringLen),
        "readfile" => op(Read, true, Int),
        "file" | "parse_ini_file" => op(Read, true, None),
        "fread" | "fgets" | "fgetc" | "stream_get_contents" | "stream_get_line" => {
            op(Read, false, StringLen)
        }
        "file_put_contents" => op(Write, true, Int),
        "fwrite" | "fputs" | "fputcsv" => op(Write, false, Int),
        "fopen" | "opendir" | "scandir" | "glob" | "stat" | "unlink" | "rename" | "copy"
        | "mkdir" | "rmdir" | "touch" | "file_exists" | "is_file" | "is_dir" | "is_readable"
        | "is_writable" | "filesize" | "filemtime" => op(Meta, true, None),
        "fclose" | "fflush" => op(Meta, false, None),
        // The URL comes from the handle (see `curl_role`), not from an argument.
        "curl_exec" => op(Read, false, StringLen),
        _ => Option::None,
    }
}

/// What a cURL function contributes to the URL of the next `curl_exec`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CurlRole {
    /// `curl_init([$url])`: returns the handle.
    Init,
    /// `curl_setopt($ch, $opt, $value)`.
    SetOpt,
    /// `curl_setopt_array($ch, $options)`.
    SetOptArray,
}

/// `CURLOPT_URL`.
pub const CURLOPT_URL: i64 = 10002;

/// Maps a cURL function name to the role it plays in tracking a request URL.
pub fn curl_role(name: &str) -> Option<CurlRole> {
    match name {
        "curl_init" => Some(CurlRole::Init),
        "curl_setopt" => Some(CurlRole::SetOpt),
        "curl_setopt_array" => Some(CurlRole::SetOptArray),
        _ => None,
    }
}

/// Removes credentials and query strings from URLs; local paths are unchanged.
pub fn sanitize_path(p: &str) -> String {
    let Some(scheme_end) = p.find("://") else {
        return p.to_owned();
    };
    let (scheme, rest) = p.split_at(scheme_end + 3);
    let rest = rest.split(['?', '#']).next().unwrap_or("");
    let rest = match rest.find('/') {
        Some(slash) => {
            let (authority, path) = rest.split_at(slash);
            format!("{}{}", authority.rsplit('@').next().unwrap_or(""), path)
        }
        None => rest.rsplit('@').next().unwrap_or("").to_owned(),
    };
    format!("{scheme}{rest}")
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct IoStats {
    pub calls: u64,
    pub errors: u64,
    pub time_ns: u64,
    pub bytes_read: u64,
    pub bytes_written: u64,
}

impl IoStats {
    fn add(&mut self, dur: u64, kind: IoKind, bytes: u64, ok: bool) {
        self.calls += 1;
        if !ok {
            self.errors += 1;
        }
        self.time_ns = self.time_ns.saturating_add(dur);
        match kind {
            IoKind::Read => self.bytes_read = self.bytes_read.saturating_add(bytes),
            IoKind::Write => self.bytes_written = self.bytes_written.saturating_add(bytes),
            IoKind::Meta => {}
        }
    }
}

#[derive(Default)]
pub struct IoCollector {
    by_function: BTreeMap<String, IoStats>,
    by_path: HashMap<String, IoStats>,
    pub paths_dropped: u64,
}

impl IoCollector {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn record(
        &mut self,
        function: &str,
        kind: IoKind,
        path: Option<&str>,
        duration_ns: u64,
        bytes: u64,
        ok: bool,
    ) {
        self.by_function
            .entry(function.to_owned())
            .or_default()
            .add(duration_ns, kind, bytes, ok);
        if let Some(p) = path {
            let p = sanitize_path(p);
            if let Some(s) = self.by_path.get_mut(&p) {
                s.add(duration_ns, kind, bytes, ok);
            } else if self.by_path.len() < MAX_PATHS {
                self.by_path
                    .entry(p)
                    .or_default()
                    .add(duration_ns, kind, bytes, ok);
            } else {
                self.paths_dropped += 1;
            }
        }
    }

    pub fn is_empty(&self) -> bool {
        self.by_function.is_empty()
    }

    pub fn functions(&self) -> impl Iterator<Item = (&str, &IoStats)> {
        self.by_function.iter().map(|(k, v)| (k.as_str(), v))
    }

    pub fn total(&self) -> IoStats {
        let mut t = IoStats::default();
        for s in self.by_function.values() {
            t.calls += s.calls;
            t.errors += s.errors;
            t.time_ns = t.time_ns.saturating_add(s.time_ns);
            t.bytes_read = t.bytes_read.saturating_add(s.bytes_read);
            t.bytes_written = t.bytes_written.saturating_add(s.bytes_written);
        }
        t
    }

    /// Paths ordered by time spent (then path, for stable output).
    pub fn top_paths(&self, n: usize) -> Vec<(&str, &IoStats)> {
        let mut v: Vec<_> = self.by_path.iter().map(|(k, s)| (k.as_str(), s)).collect();
        v.sort_by(|a, b| b.1.time_ns.cmp(&a.1.time_ns).then(a.0.cmp(b.0)));
        v.truncate(n);
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classification() {
        let g = classify("file_get_contents").unwrap();
        assert_eq!(
            (g.kind, g.path_arg, g.bytes),
            (IoKind::Read, true, Bytes::StringLen)
        );
        let w = classify("fwrite").unwrap();
        assert_eq!(
            (w.kind, w.path_arg, w.bytes),
            (IoKind::Write, false, Bytes::Int)
        );
        assert_eq!(classify("fopen").unwrap().kind, IoKind::Meta);
        assert!(classify("strlen").is_none());
        assert!(classify("PDO::query").is_none());
    }

    #[test]
    fn sanitize_urls() {
        assert_eq!(sanitize_path("/var/www/a.php"), "/var/www/a.php");
        assert_eq!(
            sanitize_path("relative/x.txt?not-a-url"),
            "relative/x.txt?not-a-url"
        );
        assert_eq!(
            sanitize_path("https://user:pw@api.example.com/v1/items?token=abc#frag"),
            "https://api.example.com/v1/items"
        );
        assert_eq!(sanitize_path("http://u@host?x=1"), "http://host");
        assert_eq!(sanitize_path("php://memory"), "php://memory");
    }

    #[test]
    fn aggregation_by_function_and_path() {
        let mut c = IoCollector::new();
        c.record("file_get_contents", IoKind::Read, Some("/a"), 10, 100, true);
        c.record("file_get_contents", IoKind::Read, Some("/a"), 30, 50, true);
        c.record("fwrite", IoKind::Write, None, 5, 7, true);
        c.record("fopen", IoKind::Meta, Some("/b"), 1, 999, false);

        let f: BTreeMap<_, _> = c.functions().map(|(k, v)| (k.to_owned(), *v)).collect();
        assert_eq!(f["file_get_contents"].calls, 2);
        assert_eq!(f["file_get_contents"].bytes_read, 150);
        assert_eq!(f["fwrite"].bytes_written, 7);
        // Metadata operations never add bytes.
        assert_eq!(f["fopen"].bytes_read + f["fopen"].bytes_written, 0);
        assert_eq!(f["fopen"].errors, 1);

        let t = c.total();
        assert_eq!(
            (t.calls, t.time_ns, t.bytes_read, t.bytes_written),
            (4, 46, 150, 7)
        );

        let top = c.top_paths(10);
        assert_eq!(top[0].0, "/a");
        assert_eq!(top[0].1.time_ns, 40);
        assert_eq!(top.len(), 2);
    }

    #[test]
    fn path_table_is_bounded() {
        let mut c = IoCollector::new();
        for i in 0..(MAX_PATHS + 10) {
            c.record("fopen", IoKind::Meta, Some(&format!("/p/{i}")), 1, 0, true);
        }
        assert_eq!(c.top_paths(usize::MAX).len(), MAX_PATHS);
        assert_eq!(c.paths_dropped, 10);
        // Known paths keep aggregating after the cap.
        c.record("fopen", IoKind::Meta, Some("/p/0"), 1, 0, true);
        assert_eq!(c.paths_dropped, 10);
    }

    #[test]
    fn top_paths_orders_by_time() {
        let mut c = IoCollector::new();
        c.record("fopen", IoKind::Meta, Some("/slow"), 100, 0, true);
        c.record("fopen", IoKind::Meta, Some("/fast"), 1, 0, true);
        c.record("fopen", IoKind::Meta, Some("/mid"), 50, 0, true);
        let order: Vec<_> = c.top_paths(2).iter().map(|p| p.0.to_owned()).collect();
        assert_eq!(order, ["/slow", "/mid"]);
    }
}

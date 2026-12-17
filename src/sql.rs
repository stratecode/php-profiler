//! SQL capture: normalisation and aggregation. Pure Rust, no Zend types.

use std::collections::{BTreeMap, HashMap};

/// Longest SQL text kept per query (bytes, cut at a char boundary).
pub const MAX_SQL_LEN: usize = 4096;
/// Longest SQL text used in call-tree node names.
pub const MAX_NODE_LEN: usize = 160;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum SqlKind {
    Query,
    Exec,
    Prepare,
    Execute,
}

impl SqlKind {
    pub fn as_str(self) -> &'static str {
        match self {
            SqlKind::Query => "query",
            SqlKind::Exec => "exec",
            SqlKind::Prepare => "prepare",
            SqlKind::Execute => "execute",
        }
    }
}

/// Maps a PHP method name to the kind of SQL call it represents.
pub fn classify(name: &str) -> Option<SqlKind> {
    match name {
        "PDO::query" => Some(SqlKind::Query),
        "PDO::exec" => Some(SqlKind::Exec),
        "PDO::prepare" => Some(SqlKind::Prepare),
        "PDOStatement::execute" => Some(SqlKind::Execute),
        _ => None,
    }
}

fn is_ident(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '$'
}

fn truncate(mut s: String, max: usize) -> String {
    if s.len() > max {
        let mut cut = max;
        while !s.is_char_boundary(cut) {
            cut -= 1;
        }
        s.truncate(cut);
        s.push('…');
    }
    s
}

/// Normalises SQL so that equal queries with different literals aggregate together.
///
/// - String and numeric literals become `?` unless `keep_literals`
/// - comments are removed, whitespace is collapsed
/// - `IN (?, ?, ?)` becomes `IN (?)`
/// - quoted identifiers (`"x"`, `` `x` ``) are kept as they are
///
/// Limitation: a double-quoted string in MySQL's default mode is treated as an
/// identifier, so its content is not redacted.
pub fn normalize(sql: &str, keep_literals: bool) -> String {
    let chars: Vec<char> = sql.chars().collect();
    let mut out = String::with_capacity(sql.len());
    let mut i = 0;
    let mut pending_space = false;

    let push = |out: &mut String, pending_space: &mut bool, s: &str| {
        if *pending_space && !out.is_empty() {
            out.push(' ');
        }
        *pending_space = false;
        out.push_str(s);
    };

    while i < chars.len() {
        let c = chars[i];
        match c {
            c if c.is_whitespace() => {
                pending_space = true;
                i += 1;
            }
            '-' if chars.get(i + 1) == Some(&'-') => {
                while i < chars.len() && chars[i] != '\n' {
                    i += 1;
                }
                pending_space = true;
            }
            '/' if chars.get(i + 1) == Some(&'*') => {
                i += 2;
                while i < chars.len() && !(chars[i] == '*' && chars.get(i + 1) == Some(&'/')) {
                    i += 1;
                }
                i = (i + 2).min(chars.len());
                pending_space = true;
            }
            '\'' => {
                let start = i;
                i += 1;
                while i < chars.len() {
                    if chars[i] == '\\' {
                        i += 2;
                        continue;
                    }
                    if chars[i] == '\'' {
                        if chars.get(i + 1) == Some(&'\'') {
                            i += 2;
                            continue;
                        }
                        i += 1;
                        break;
                    }
                    i += 1;
                }
                let end = i.min(chars.len());
                if keep_literals {
                    let lit: String = chars[start..end].iter().collect();
                    push(&mut out, &mut pending_space, &lit);
                } else {
                    push(&mut out, &mut pending_space, "?");
                }
            }
            '"' | '`' => {
                let quote = c;
                let start = i;
                i += 1;
                while i < chars.len() {
                    if chars[i] == quote {
                        if chars.get(i + 1) == Some(&quote) {
                            i += 2;
                            continue;
                        }
                        i += 1;
                        break;
                    }
                    i += 1;
                }
                let lit: String = chars[start..i.min(chars.len())].iter().collect();
                push(&mut out, &mut pending_space, &lit);
            }
            d if d.is_ascii_digit()
                && (pending_space || !out.chars().last().is_some_and(is_ident)) =>
            {
                let start = i;
                if d == '0' && matches!(chars.get(i + 1), Some('x' | 'X')) {
                    i += 2;
                    while i < chars.len() && chars[i].is_ascii_hexdigit() {
                        i += 1;
                    }
                } else {
                    while i < chars.len() && chars[i].is_ascii_digit() {
                        i += 1;
                    }
                    if chars.get(i) == Some(&'.')
                        && chars.get(i + 1).is_some_and(|c| c.is_ascii_digit())
                    {
                        i += 1;
                        while i < chars.len() && chars[i].is_ascii_digit() {
                            i += 1;
                        }
                    }
                    if matches!(chars.get(i), Some('e' | 'E')) {
                        let mut j = i + 1;
                        if matches!(chars.get(j), Some('+' | '-')) {
                            j += 1;
                        }
                        if chars.get(j).is_some_and(|c| c.is_ascii_digit()) {
                            while j < chars.len() && chars[j].is_ascii_digit() {
                                j += 1;
                            }
                            i = j;
                        }
                    }
                }
                if keep_literals {
                    let lit: String = chars[start..i].iter().collect();
                    push(&mut out, &mut pending_space, &lit);
                } else {
                    push(&mut out, &mut pending_space, "?");
                }
            }
            _ => {
                let mut buf = [0u8; 4];
                push(&mut out, &mut pending_space, c.encode_utf8(&mut buf));
                i += 1;
            }
        }
    }
    let out = if keep_literals {
        out
    } else {
        collapse_in_lists(&out)
    };
    truncate(out, MAX_SQL_LEN)
}

/// `IN (?, ?, ?)` -> `IN (?)`. Only touches lists made exclusively of `?` and commas.
fn collapse_in_lists(s: &str) -> String {
    let lower = s.to_ascii_lowercase();
    let mut out = String::with_capacity(s.len());
    let mut pos = 0;
    while let Some(rel) = lower[pos..].find("in (") {
        let at = pos + rel;
        let before_ok = at == 0 || !is_ident(s[..at].chars().last().unwrap_or(' '));
        let open = at + 4;
        match s[open..].find(')') {
            Some(close_rel) if before_ok => {
                let inner = &s[open..open + close_rel];
                if !inner.is_empty()
                    && inner.chars().all(|c| c == '?' || c == ',' || c == ' ')
                    && inner.contains('?')
                {
                    out.push_str(&s[pos..open]);
                    out.push('?');
                    pos = open + close_rel;
                    continue;
                }
                out.push_str(&s[pos..open]);
                pos = open;
            }
            _ => {
                out.push_str(&s[pos..open]);
                pos = open;
            }
        }
    }
    out.push_str(&s[pos..]);
    out
}

/// Short form used for call-tree node names.
pub fn node_label(kind: SqlKind, sql: &str) -> String {
    let prefix = if kind == SqlKind::Prepare {
        "SQL prepare: "
    } else {
        "SQL: "
    };
    format!("{prefix}{}", truncate(sql.to_owned(), MAX_NODE_LEN))
}

/// One executed SQL call.
#[derive(Clone, Debug)]
pub struct SqlEvent {
    pub kind: SqlKind,
    /// Already normalised.
    pub sql: String,
    pub duration_ns: u64,
    /// Rows affected, known for `exec()` only.
    pub rows: Option<i64>,
    pub ok: bool,
    /// Name of the function that made the call.
    pub caller: String,
    pub call_line: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SqlStats {
    pub count: u64,
    pub errors: u64,
    pub total_ns: u64,
    pub max_ns: u64,
    pub rows: Option<i64>,
    /// (function, line) -> calls
    pub callers: BTreeMap<(String, u32), u64>,
}

impl SqlStats {
    /// True if some call site made at least `threshold` calls.
    pub fn repeated(&self, threshold: u32) -> bool {
        threshold > 0 && self.callers.values().any(|&n| n >= u64::from(threshold))
    }
}

#[derive(Default)]
pub struct SqlCollector {
    order: Vec<(SqlKind, String)>,
    index: HashMap<(SqlKind, String), usize>,
    stats: Vec<SqlStats>,
}

impl SqlCollector {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn record(&mut self, ev: SqlEvent) {
        let key = (ev.kind, ev.sql);
        let idx = match self.index.get(&key) {
            Some(&i) => i,
            None => {
                let i = self.order.len();
                self.order.push(key.clone());
                self.index.insert(key, i);
                self.stats.push(SqlStats::default());
                i
            }
        };
        let s = &mut self.stats[idx];
        s.count += 1;
        if !ev.ok {
            s.errors += 1;
        }
        s.total_ns = s.total_ns.saturating_add(ev.duration_ns);
        s.max_ns = s.max_ns.max(ev.duration_ns);
        if let Some(r) = ev.rows {
            s.rows = Some(s.rows.unwrap_or(0).saturating_add(r));
        }
        *s.callers.entry((ev.caller, ev.call_line)).or_default() += 1;
    }

    pub fn is_empty(&self) -> bool {
        self.order.is_empty()
    }

    /// Queries in order of first appearance.
    pub fn queries(&self) -> impl Iterator<Item = (SqlKind, &str, &SqlStats)> {
        self.order
            .iter()
            .zip(self.stats.iter())
            .map(|((k, sql), st)| (*k, sql.as_str(), st))
    }

    pub fn total_calls(&self) -> u64 {
        self.stats.iter().map(|s| s.count).sum()
    }

    pub fn total_ns(&self) -> u64 {
        self.stats.iter().map(|s| s.total_ns).sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn n(s: &str) -> String {
        normalize(s, false)
    }

    #[test]
    fn literals_are_redacted() {
        assert_eq!(
            n("SELECT * FROM users WHERE id = 42 AND name = 'bob' AND score > 3.5e-2"),
            "SELECT * FROM users WHERE id = ? AND name = ? AND score > ?"
        );
    }

    #[test]
    fn string_escapes_do_not_leak() {
        assert_eq!(n(r"SELECT 'it''s', 'a\'b', 'x'"), "SELECT ?, ?, ?");
        assert_eq!(n("SELECT 'unterminated secret"), "SELECT ?");
    }

    #[test]
    fn identifiers_and_placeholders_are_kept() {
        assert_eq!(
            n(r#"SELECT "col1", `t2`.x FROM t1 WHERE a = :a AND b = ? AND c = $1"#),
            r#"SELECT "col1", `t2`.x FROM t1 WHERE a = :a AND b = ? AND c = $1"#
        );
        assert_eq!(
            n("SELECT col2 FROM t3 WHERE x4 = 5"),
            "SELECT col2 FROM t3 WHERE x4 = ?"
        );
    }

    #[test]
    fn comments_and_whitespace_are_collapsed() {
        assert_eq!(
            n("SELECT  1 -- user=alice\n  FROM /* tenant 7 */   dual\n"),
            "SELECT ? FROM dual"
        );
    }

    #[test]
    fn in_lists_collapse() {
        assert_eq!(
            n("SELECT 1 WHERE id IN (1, 2, 3)"),
            "SELECT ? WHERE id IN (?)"
        );
        assert_eq!(
            n("select 1 where id in (?,?,?)"),
            "select ? where id in (?)"
        );
        assert_eq!(
            n("SELECT * FROM t WHERE a IN (SELECT b FROM u)"),
            "SELECT * FROM t WHERE a IN (SELECT b FROM u)"
        );
        assert_eq!(
            n("SELECT 1 WHERE domain (1,2)"),
            "SELECT ? WHERE domain (?,?)"
        );
    }

    #[test]
    fn hex_numbers_are_literals() {
        assert_eq!(n("SELECT 0xFF, 10"), "SELECT ?, ?");
    }

    #[test]
    fn keep_literals_keeps_text_but_still_trims() {
        assert_eq!(
            normalize("SELECT  'a'  FROM t -- c\n WHERE id = 7", true),
            "SELECT 'a' FROM t WHERE id = 7"
        );
    }

    #[test]
    fn long_sql_is_truncated_on_a_char_boundary() {
        let s = format!("SELECT {}", "é".repeat(5000));
        let out = normalize(&s, true);
        assert!(out.len() <= MAX_SQL_LEN + '…'.len_utf8());
        assert!(out.ends_with('…'));
    }

    #[test]
    fn empty_and_whitespace_only() {
        assert_eq!(n(""), "");
        assert_eq!(n("   \n\t "), "");
    }

    #[test]
    fn classify_names() {
        assert_eq!(classify("PDO::query"), Some(SqlKind::Query));
        assert_eq!(classify("PDO::exec"), Some(SqlKind::Exec));
        assert_eq!(classify("PDO::prepare"), Some(SqlKind::Prepare));
        assert_eq!(classify("PDOStatement::execute"), Some(SqlKind::Execute));
        assert_eq!(classify("PDOStatement::fetch"), None);
        assert_eq!(classify("query"), None);
    }

    fn ev(kind: SqlKind, sql: &str, ns: u64, caller: &str, line: u32) -> SqlEvent {
        SqlEvent {
            kind,
            sql: sql.into(),
            duration_ns: ns,
            rows: None,
            ok: true,
            caller: caller.into(),
            call_line: line,
        }
    }

    #[test]
    fn aggregation_and_repeat_detection() {
        let mut c = SqlCollector::new();
        for _ in 0..6 {
            c.record(ev(SqlKind::Query, "SELECT ? FROM a", 10, "Repo::load", 12));
        }
        c.record(ev(SqlKind::Query, "SELECT ? FROM a", 30, "Repo::other", 40));
        let mut e = ev(SqlKind::Exec, "DELETE FROM a", 5, "main", 1);
        e.rows = Some(3);
        e.ok = false;
        c.record(e.clone());
        c.record(e);

        let q: Vec<_> = c.queries().collect();
        assert_eq!(q.len(), 2);
        let (_, sql, s) = q[0];
        assert_eq!(sql, "SELECT ? FROM a");
        assert_eq!((s.count, s.total_ns, s.max_ns), (7, 90, 30));
        assert!(s.repeated(5));
        assert!(!s.repeated(7));
        assert!(!s.repeated(0));
        let (_, _, d) = q[1];
        assert_eq!((d.count, d.errors, d.rows), (2, 2, Some(6)));
        assert!(!d.repeated(5));
        assert_eq!(c.total_calls(), 9);
        assert_eq!(c.total_ns(), 100);
    }

    #[test]
    fn same_sql_different_kind_is_separate() {
        let mut c = SqlCollector::new();
        c.record(ev(SqlKind::Prepare, "SELECT ?", 1, "f", 1));
        c.record(ev(SqlKind::Execute, "SELECT ?", 1, "f", 2));
        assert_eq!(c.queries().count(), 2);
    }

    #[test]
    fn node_label_is_bounded() {
        let l = node_label(SqlKind::Query, &"x".repeat(1000));
        assert!(l.starts_with("SQL: "));
        assert!(l.chars().count() < 200);
        assert!(node_label(SqlKind::Prepare, "SELECT ?").starts_with("SQL prepare: "));
    }
}

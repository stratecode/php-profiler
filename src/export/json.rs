//! JSON summary of the SQL calls of a request. Hand-written to avoid a
//! dependency for a handful of strings and numbers.

use crate::sql::SqlCollector;
use std::fmt::Write;

pub fn escape(s: &str) -> String {
    let mut o = String::with_capacity(s.len() + 2);
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            '\r' => o.push_str("\\r"),
            '\t' => o.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(o, "\\u{:04x}", c as u32);
            }
            c => o.push(c),
        }
    }
    o
}

pub fn render_sql(c: &SqlCollector, script: &str, version: &str, threshold: u32) -> String {
    let mut o = String::new();
    let _ = write!(
        o,
        "{{\n  \"version\": 1,\n  \"creator\": \"php_profiler {}\",\n  \"script\": \"{}\",\n",
        escape(version),
        escape(script)
    );
    let _ = write!(
        o,
        "  \"totals\": {{\"calls\": {}, \"time_ns\": {}}},\n  \"repeat_threshold\": {},\n  \"queries\": [",
        c.total_calls(),
        c.total_ns(),
        threshold
    );
    for (i, (kind, sql, s)) in c.queries().enumerate() {
        let _ = write!(o, "{}\n    {{", if i == 0 { "" } else { "," });
        let _ = write!(
            o,
            "\"kind\": \"{}\", \"sql\": \"{}\", \"count\": {}, \"errors\": {}, \"total_ns\": {}, \"max_ns\": {}, \"rows\": {}, \"repeated\": {}, \"callers\": [",
            kind.as_str(),
            escape(sql),
            s.count,
            s.errors,
            s.total_ns,
            s.max_ns,
            s.rows.map_or("null".to_owned(), |r| r.to_string()),
            s.repeated(threshold)
        );
        for (j, ((f, line), n)) in s.callers.iter().enumerate() {
            let _ = write!(
                o,
                "{}{{\"function\": \"{}\", \"line\": {}, \"count\": {}}}",
                if j == 0 { "" } else { ", " },
                escape(f),
                line,
                n
            );
        }
        o.push_str("]}");
    }
    o.push_str("\n  ]\n}\n");
    o
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sql::{SqlEvent, SqlKind};

    #[test]
    fn escapes_special_characters() {
        assert_eq!(escape("a\"b\\c\nd\te\u{1}"), "a\\\"b\\\\c\\nd\\te\\u0001");
        assert_eq!(escape("ñ→"), "ñ→");
    }

    #[test]
    fn renders_expected_document() {
        let mut c = SqlCollector::new();
        c.record(SqlEvent {
            kind: SqlKind::Exec,
            sql: "DELETE FROM \"t\"".into(),
            duration_ns: 7,
            rows: Some(2),
            ok: true,
            caller: "Repo::purge".into(),
            call_line: 9,
        });
        let got = render_sql(&c, "/app/a.php", "0.0.0", 5);
        let expected = r#"{
  "version": 1,
  "creator": "php_profiler 0.0.0",
  "script": "/app/a.php",
  "totals": {"calls": 1, "time_ns": 7},
  "repeat_threshold": 5,
  "queries": [
    {"kind": "exec", "sql": "DELETE FROM \"t\"", "count": 1, "errors": 0, "total_ns": 7, "max_ns": 7, "rows": 2, "repeated": false, "callers": [{"function": "Repo::purge", "line": 9, "count": 1}]}
  ]
}
"#;
        assert_eq!(got, expected);
    }

    #[test]
    fn empty_collector_is_valid_json_shape() {
        let c = SqlCollector::new();
        let got = render_sql(&c, "x", "0", 5);
        assert!(got.contains("\"queries\": [\n  ]"));
    }
}

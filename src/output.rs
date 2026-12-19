use std::io::{self, Write};

use serde::Serialize;
use serde_json::Value;

use crate::redact::{redact_header_values, redact_headers, redact_secrets};

#[derive(Debug, Clone, PartialEq)]
pub enum Cell {
    Str(String),
    Num(f64),
    Int(i64),
    Null,
    /// A nested array or object, printed as compact JSON. Kept as a value so that masking
    /// works on its strings and keys, before it becomes one line of text.
    Json(Value),
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Table {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<Cell>>,
    /// In TSV, rendered as the first item of the footer line.
    /// Quiet mode (`-q`) must clear both `totals` and `footer`.
    pub totals: Option<Vec<Cell>>,
    pub footer: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Tsv,
    Json,
    Raw,
}

impl Mode {
    pub fn from_flags(json: bool, raw: bool) -> Mode {
        match (json, raw) {
            (_, true) => Mode::Raw,
            (true, false) => Mode::Json,
            (false, false) => Mode::Tsv,
        }
    }
}

/// Largest magnitude below which every integer is exactly representable in an f64.
const MAX_EXACT_INT: f64 = 9_007_199_254_740_992.0;

fn as_whole(v: f64) -> Option<i64> {
    (v.fract() == 0.0 && v.abs() < MAX_EXACT_INT).then_some(v as i64)
}

impl Cell {
    /// A JSON value as a cell: integers stay exact (beyond `i64` as their decimal text), nested
    /// arrays and objects are printed as compact JSON.
    pub fn from_json(v: &Value) -> Cell {
        match v {
            Value::Null => Cell::Null,
            Value::Bool(b) => Cell::Str(b.to_string()),
            Value::Number(n) => match n.as_i64() {
                Some(i) => Cell::Int(i),
                None if n.is_u64() => Cell::Str(n.to_string()),
                None => n
                    .as_f64()
                    .map_or_else(|| Cell::Str(n.to_string()), Cell::Num),
            },
            Value::String(s) => Cell::Str(s.clone()),
            nested => Cell::Json(nested.clone()),
        }
    }

    fn tsv(&self) -> String {
        match self {
            Cell::Str(s) => escape_tsv(&redact_headers(s)),
            Cell::Int(i) => i.to_string(),
            Cell::Num(v) if !v.is_finite() => String::new(),
            // Rust's f64 Display never uses exponent notation; whole values print without `.0`.
            Cell::Num(v) => as_whole(*v).map_or_else(|| v.to_string(), |i| i.to_string()),
            Cell::Null => String::new(),
            Cell::Json(v) => escape_tsv(&compact_masked(v)),
        }
    }

    fn json(&self) -> Value {
        match self {
            Cell::Str(s) => Value::String(redact_headers(s)),
            Cell::Int(i) => Value::from(*i),
            Cell::Num(v) => match as_whole(*v) {
                Some(i) => Value::from(i),
                // from_f64 is None for NaN and infinities.
                None => serde_json::Number::from_f64(*v).map_or(Value::Null, Value::Number),
            },
            Cell::Null => Value::Null,
            Cell::Json(v) => Value::String(compact_masked(v)),
        }
    }
}

/// `v` as compact JSON, its strings and keys masked first: masking the finished line would cut
/// it at the first header value.
fn compact_masked(v: &Value) -> String {
    let mut masked = v.clone();
    redact_header_values(&mut masked);
    masked.to_string()
}

/// Backslash is escaped too, so `\t` in the output always means an escaped tab.
fn escape_tsv(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            c => out.push(c),
        }
    }
    out
}

fn tsv_line(cells: impl Iterator<Item = String>) -> String {
    let mut line = cells.collect::<Vec<_>>().join("\t");
    line.push('\n');
    line
}

#[derive(Serialize)]
struct JsonTable {
    columns: Vec<String>,
    rows: Vec<Vec<Value>>,
    totals: Option<Vec<Value>>,
    meta: JsonMeta,
}

#[derive(Serialize)]
struct JsonMeta {
    footer: Vec<String>,
}

fn json_cells(cells: &[Cell]) -> Vec<Value> {
    cells.iter().map(Cell::json).collect()
}

/// Writes a table as TSV or as one columnar JSON object.
///
/// TSV: header line, one line per row, then one `# ` footer line when there is anything to say:
/// `totals: a, b, …` first (if `totals` is set), then the `footer` items, joined by ` | `.
/// Header, string cells and footer items escape backslash as `\\`, tab as `\t`, LF as `\n` and
/// CR as `\r`, so every backslash in the output starts an escape. Quiet mode clears `totals` and
/// `footer` before calling this.
///
/// `Mode::Raw` renders a table as JSON; raw API bodies go through `render_raw`.
///
/// `Authorization:` header values are masked inside each string cell, before the cell is
/// serialized: masking the finished text would cut a JSON string's closing quote or a row's
/// later columns.
pub fn render(table: &Table, mode: Mode, out: &mut dyn Write) -> io::Result<()> {
    match mode {
        Mode::Tsv => {
            let mut text = tsv_line(table.columns.iter().map(|c| escape_tsv(&redact_headers(c))));
            for row in &table.rows {
                text.push_str(&tsv_line(row.iter().map(Cell::tsv)));
            }
            let mut footer = Vec::new();
            if let Some(totals) = &table.totals {
                let values: Vec<String> = totals.iter().map(Cell::tsv).collect();
                footer.push(format!("totals: {}", values.join(", ")));
            }
            footer.extend(
                table
                    .footer
                    .iter()
                    .map(|item| escape_tsv(&redact_headers(item))),
            );
            if !footer.is_empty() {
                text.push_str(&format!("# {}\n", footer.join(" | ")));
            }
            out.write_all(text.as_bytes())
        }
        Mode::Json | Mode::Raw => {
            let doc = JsonTable {
                columns: table.columns.iter().map(|c| redact_headers(c)).collect(),
                rows: table.rows.iter().map(|r| json_cells(r)).collect(),
                totals: table.totals.as_deref().map(json_cells),
                meta: JsonMeta {
                    footer: table.footer.iter().map(|f| redact_headers(f)).collect(),
                },
            };
            serde_json::to_writer(&mut *out, &doc)?;
            out.write_all(b"\n")
        }
    }
}

/// Pretty-prints an API body after the secrets filter; `Authorization:` header values are
/// masked inside each string value.
pub fn render_raw(v: &Value, out: &mut dyn Write) -> io::Result<()> {
    let mut filtered = v.clone();
    redact_secrets(&mut filtered);
    redact_header_values(&mut filtered);
    serde_json::to_writer_pretty(&mut *out, &filtered)?;
    out.write_all(b"\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn tsv(table: &Table) -> String {
        let mut buf = Vec::new();
        render(table, Mode::Tsv, &mut buf).unwrap();
        String::from_utf8(buf).unwrap()
    }

    fn table(columns: &[&str], rows: Vec<Vec<Cell>>) -> Table {
        Table {
            columns: columns.iter().map(|c| c.to_string()).collect(),
            rows,
            ..Table::default()
        }
    }

    #[test]
    fn tsv_escapes_tabs_and_newlines() {
        let t = table(
            &["name", "value"],
            vec![vec![Cell::Str("a\tb\nc\rd\\t".into()), Cell::Null]],
        );
        assert_eq!(tsv(&t), "name\tvalue\na\\tb\\nc\\rd\\\\t\t\n");
    }

    #[test]
    fn tsv_footer_single_line() {
        let mut t = table(
            &["event", "users"],
            vec![vec![Cell::Str("Video_Load".into()), Cell::Int(5)]],
        );
        assert_eq!(tsv(&t), "event\tusers\nVideo_Load\t5\n");

        t.totals = Some(vec![Cell::Null, Cell::Num(5.0)]);
        t.footer = vec!["rows 1 of 1".into(), "line\nbreak".into()];
        let out = tsv(&t);
        assert_eq!(
            out,
            "event\tusers\nVideo_Load\t5\n# totals: , 5 | rows 1 of 1 | line\\nbreak\n"
        );
        assert_eq!(out.lines().filter(|l| l.starts_with('#')).count(), 1);
    }

    #[test]
    fn json_columnar_shape() {
        let mut t = table(
            &["event", "users", "share"],
            vec![vec![
                Cell::Str("Purchase_".into()),
                Cell::Int(3),
                Cell::Num(0.5),
            ]],
        );
        let mut buf = Vec::new();
        render(&t, Mode::Json, &mut buf).unwrap();
        let text = String::from_utf8(buf).unwrap();
        assert!(
            text.ends_with("}\n") && text.matches('\n').count() == 1,
            "{text}"
        );
        assert_eq!(
            serde_json::from_str::<Value>(&text).unwrap(),
            json!({"columns":["event","users","share"],"rows":[["Purchase_",3,0.5]],
                "totals":null,"meta":{"footer":[]}})
        );

        t.totals = Some(vec![Cell::Null, Cell::Num(3.0), Cell::Num(f64::NAN)]);
        t.footer = vec!["rows 1 of 1".into()];
        let mut buf = Vec::new();
        render(&t, Mode::Json, &mut buf).unwrap();
        assert_eq!(
            serde_json::from_slice::<Value>(&buf).unwrap(),
            json!({"columns":["event","users","share"],"rows":[["Purchase_",3,0.5]],
                "totals":[null,3,null],"meta":{"footer":["rows 1 of 1"]}})
        );
    }

    #[test]
    fn integer_floats_render_without_fraction() {
        let t = table(
            &["a", "b", "c", "d", "e", "f"],
            vec![vec![
                Cell::Num(42.0),
                Cell::Num(-0.0),
                Cell::Num(1.25),
                Cell::Num(1e20),
                Cell::Num(f64::INFINITY),
                Cell::Int(-7),
            ]],
        );
        assert_eq!(
            tsv(&t),
            "a\tb\tc\td\te\tf\n42\t0\t1.25\t100000000000000000000\t\t-7\n"
        );

        let mut buf = Vec::new();
        render(&t, Mode::Json, &mut buf).unwrap();
        let text = String::from_utf8(buf).unwrap();
        assert!(text.contains("[[42,0,1.25,1e+20,null,-7]]"), "{text}");
    }

    #[test]
    fn cell_from_json() {
        let cases = [
            (json!(null), Cell::Null),
            (json!(true), Cell::Str("true".into())),
            (json!(-7), Cell::Int(-7)),
            (json!(u64::MAX), Cell::Str("18446744073709551615".into())),
            (json!(1.5), Cell::Num(1.5)),
            (json!("x"), Cell::Str("x".into())),
            (json!({"a":[1]}), Cell::Json(json!({"a":[1]}))),
        ];
        for (value, cell) in cases {
            assert_eq!(Cell::from_json(&value), cell, "{value}");
        }
    }

    #[test]
    fn mode_from_flags() {
        assert_eq!(Mode::from_flags(false, false), Mode::Tsv);
        assert_eq!(Mode::from_flags(true, false), Mode::Json);
        assert_eq!(Mode::from_flags(false, true), Mode::Raw);
    }

    #[test]
    fn header_values_are_masked_per_cell() {
        let t = Table {
            columns: vec!["name".into(), "count".into()],
            rows: vec![
                vec![
                    Cell::Str("Authorization: Bearer something".into()),
                    Cell::Int(5),
                ],
                vec![Cell::Str("Second".into()), Cell::Int(7)],
            ],
            totals: None,
            footer: vec!["rows 2".into()],
        };
        assert_eq!(
            tsv(&t),
            "name\tcount\nAuthorization: <redacted>\t5\nSecond\t7\n# rows 2\n"
        );
        let mut buf = Vec::new();
        render(&t, Mode::Json, &mut buf).unwrap();
        let doc: Value = serde_json::from_slice(&buf).unwrap();
        assert_eq!(
            doc["rows"],
            json!([["Authorization: <redacted>", 5], ["Second", 7]])
        );

        // A nested cell keeps what follows the masked value.
        let nested = Table {
            columns: vec!["meta".into()],
            rows: vec![vec![Cell::from_json(
                &json!({"note":"Authorization: Bearer synthetic","count":3}),
            )]],
            ..Table::default()
        };
        let compact = r#"{"note":"Authorization: <redacted>","count":3}"#;
        assert_eq!(tsv(&nested), format!("meta\n{compact}\n"));
        let mut buf = Vec::new();
        render(&nested, Mode::Json, &mut buf).unwrap();
        let doc: Value = serde_json::from_slice(&buf).unwrap();
        assert_eq!(doc["rows"], json!([[compact]]));

        let mut buf = Vec::new();
        let body =
            json!({"a":"x\nAuthorization: OAuth abc\ny","b":[{"c":"authorization:zz"}],"d":2});
        render_raw(&body, &mut buf).unwrap();
        let doc: Value = serde_json::from_slice(&buf).unwrap();
        assert_eq!(
            doc,
            json!({"a":"x\nAuthorization: <redacted>\ny","b":[{"c":"authorization:<redacted>"}],"d":2})
        );
    }

    #[test]
    fn render_raw_filters_secrets_and_pretty_prints() {
        let mut buf = Vec::new();
        render_raw(&json!({"id":1234567,"import_token":"t"}), &mut buf).unwrap();
        let text = String::from_utf8(buf).unwrap();
        assert_eq!(
            text,
            "{\n  \"id\": 1234567,\n  \"import_token\": \"<redacted>\"\n}\n"
        );
    }
}

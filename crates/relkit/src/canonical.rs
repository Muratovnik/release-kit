//! The two JSON encodings of the release store, both taken from the reference byte for
//! byte: the canonical text every fingerprint that crosses a process boundary is taken
//! over (a release plan's `plan_sha256`, a directory publication's identity), and the
//! pretty text a receipt is written in.
//!
//! The canonical text is `json.dumps(value, sort_keys=True, separators=(",", ":"),
//! ensure_ascii=True)`: keys sorted by code point, which is the order of Rust strings,
//! no whitespace between items, every character outside printable ASCII escaped as
//! `\uXXXX` (one beyond the Basic Multilingual Plane as its surrogate pair), and numbers
//! as Python writes them. A receipt written by either implementation keeps its
//! fingerprint when the other reads it. The pretty text is `json.dump(value, indent=2,
//! sort_keys=True)` and a newline: the same, laid out one item a line.

use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::output::{write_number, write_string};

/// The canonical text of `value`.
pub fn dumps(value: &Value) -> String {
    let mut text = String::new();
    write(value, None, 0, &mut text);
    text
}

/// The text of a receipt holding `value`: indented by two, keys sorted, ASCII only and
/// ending in a newline.
pub fn pretty(value: &Value) -> String {
    let mut text = String::new();
    write(value, Some(2), 0, &mut text);
    text.push('\n');
    text
}

/// The SHA-256 of [`dumps`] in lowercase hexadecimal.
pub fn fingerprint(value: &Value) -> String {
    Sha256::digest(dumps(value).as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// Write `value` at nesting `depth`; with an `indent`, each item of a non-empty
/// container starts a line indented by `indent` per level, as Python's encoder does.
fn write(value: &Value, indent: Option<usize>, depth: usize, text: &mut String) {
    let newline = |text: &mut String, depth: usize| {
        if let Some(width) = indent {
            text.push('\n');
            text.extend(std::iter::repeat_n(' ', width * depth));
        }
    };
    match value {
        Value::Null => text.push_str("null"),
        Value::Bool(flag) => text.push_str(if *flag { "true" } else { "false" }),
        Value::Number(number) => write_number(text, number),
        Value::String(string) => write_string(text, string),
        Value::Array(items) if items.is_empty() => text.push_str("[]"),
        Value::Array(items) => {
            text.push('[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    text.push(',');
                }
                newline(text, depth + 1);
                write(item, indent, depth + 1, text);
            }
            newline(text, depth);
            text.push(']');
        }
        Value::Object(fields) if fields.is_empty() => text.push_str("{}"),
        Value::Object(fields) => {
            let mut names: Vec<&String> = fields.keys().collect();
            names.sort();
            text.push('{');
            for (index, name) in names.into_iter().enumerate() {
                if index > 0 {
                    text.push(',');
                }
                newline(text, depth + 1);
                write_string(text, name);
                text.push_str(if indent.is_some() { ": " } else { ":" });
                write(&fields[name], indent, depth + 1, text);
            }
            newline(text, depth);
            text.push('}');
        }
    }
}

// The conformance suite's own writer, compiled into these tests only: the suite seeds
// receipts with it, so the two must agree on every value a plan can hold.
#[cfg(test)]
#[path = "../../conformance/src/pyjson.rs"]
mod suite;

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// Plans as receipts hold them, and the characters that are escaped differently by
    /// a careless writer: non-ASCII inside and beyond the Basic Multilingual Plane, the
    /// short escapes, other control characters, DEL, a slash, keys out of order at
    /// several depths, empty containers and integers at both ends of their range.
    fn samples() -> Vec<Value> {
        vec![
            json!({
                "plan": {
                    "tag": "v1.0.0",
                    "settings": {"assets": [], "checks": [["make", "check"]], "timeout": 1800},
                    "notes": "## [1.0.0]\n\n- Caf\u{e9} \u{1f600} \"quoted\" docs/guide.md",
                    "previous": null,
                    "workflow_jobs": {"declared": {}, "unverified": [], "optional": []},
                },
                "\u{e9}": [true, false, null, -1, 0, i64::MIN, u64::MAX],
            }),
            json!("D:\\work\\project\\.cache\\releases"),
            json!([
                "\u{8}\u{c}\n\r\t\u{1}\u{1f}\u{7f}\u{80}\u{2028}\u{ffff}\u{10ffff}",
                "<&>'"
            ]),
            json!({"z": {"b": {"d": 1, "c": 2}, "a": []}, "Z": "", "": {}}),
            json!(7),
        ]
    }

    #[test]
    fn the_canonical_text_is_the_one_the_suite_writes() {
        for value in samples() {
            let expected = suite::canonical(&value).expect("the suite writes integers");
            assert_eq!(dumps(&value), expected, "{value}");
            assert_eq!(
                fingerprint(&value),
                suite::fingerprint(&value).expect("the suite writes integers"),
                "{value}"
            );
        }
    }

    #[test]
    fn the_receipt_text_is_the_one_the_suite_writes() {
        for value in samples() {
            let expected = suite::pretty(&value).expect("the suite writes integers");
            assert_eq!(pretty(&value), expected, "{value}");
        }
    }

    /// `json.dump({"b": [1, {}], "a": []}, indent=2, sort_keys=True)` and a newline.
    #[test]
    fn the_receipt_text_has_one_item_a_line_and_a_final_newline() {
        assert_eq!(
            pretty(&json!({"b": [1, {}], "a": []})),
            "{\n  \"a\": [],\n  \"b\": [\n    1,\n    {}\n  ]\n}\n"
        );
    }

    #[test]
    fn the_text_has_no_whitespace_sorted_keys_and_ascii_only() {
        let value = json!({"b": [1, {"y": 2, "x": "\u{e9}"}], "a": "\u{1f600}"});
        let u = '\\';
        assert_eq!(
            dumps(&value),
            format!("{{\"a\":\"{u}ud83d{u}ude00\",\"b\":[1,{{\"x\":\"{u}u00e9\",\"y\":2}}]}}")
        );
    }

    /// The suite refuses floats; relkit reads them in a manifest written by hand and
    /// spells them as Python's `repr` does.
    #[test]
    fn a_float_is_written_as_python_writes_it() {
        assert_eq!(
            dumps(&json!([1.0, 0.5, 1e20, 1e-7])),
            "[1.0,0.5,1e+20,1e-07]"
        );
    }

    /// The digest of `{}` as `hashlib.sha256(b"{}").hexdigest()` gives it.
    #[test]
    fn the_fingerprint_is_the_sha256_of_the_text() {
        assert_eq!(
            fingerprint(&json!({})),
            "44136fa355b3678a1146ad16f7e8649e94fb4fc21fe77e8310c060f61caaff8a"
        );
    }
}

//! The result envelope and JSON written as the reference writes it.
//!
//! The envelope's fields and their order are the contract of `docs/cli-json.md`. Its
//! text is what Python's `json.dumps` writes with its defaults: `", "` and `": "`
//! between items, keys in insertion order, every character outside printable ASCII
//! escaped (astral characters as a surrogate pair), and floats as Python's `repr`.

use std::fmt::Write as _;

use serde_json::{Map, Number, Value};

/// The envelope's schema; consumers check it before reading anything else.
pub const SCHEMA_VERSION: u32 = 1;

/// The release-kit version this build reports.
pub const VERSION: &str = env!("RELKIT_VERSION");

/// The status word of the envelope for an exit code.
pub fn status(exit_code: u8) -> &'static str {
    match exit_code {
        0 => "ok",
        1 => "failed",
        2 => "refused",
        _ => "pending",
    }
}

/// What a command reports besides its exit code, gathered while it runs.
#[derive(Debug, Default)]
pub struct Report {
    pub data: Map<String, Value>,
    pub errors: Vec<Value>,
    pub warnings: Vec<Value>,
    pub next_action: Option<Vec<String>>,
}

impl Report {
    /// Record an error by its stable code and a message for a person.
    pub fn error(&mut self, code: &str, message: impl Into<String>) {
        let mut error = Map::new();
        error.insert("code".into(), code.into());
        error.insert("message".into(), message.into().into());
        self.errors.push(Value::Object(error));
    }

    /// The envelope for `command` run in `root`; a failure without an error of its own
    /// gets one, so a consumer never sees a failed status with no reason.
    pub fn envelope(mut self, command: &[&str], root: Option<&str>, exit_code: u8) -> Value {
        if exit_code != 0 && self.errors.is_empty() {
            self.error(
                "command_failed",
                "Command did not complete successfully; see stderr",
            );
        }
        let mut envelope = Map::new();
        envelope.insert("schema_version".into(), SCHEMA_VERSION.into());
        envelope.insert("tool_version".into(), VERSION.into());
        envelope.insert("command".into(), command.into());
        envelope.insert("root".into(), root.into());
        envelope.insert("status".into(), status(exit_code).into());
        envelope.insert("exit_code".into(), exit_code.into());
        envelope.insert("data".into(), Value::Object(self.data));
        envelope.insert("errors".into(), Value::Array(self.errors));
        envelope.insert("warnings".into(), Value::Array(self.warnings));
        envelope.insert("next_action".into(), self.next_action.into());
        Value::Object(envelope)
    }
}

/// `value` as Python's `json.dumps(value)` writes it.
pub fn dumps(value: &Value) -> String {
    let mut text = String::new();
    write_value(&mut text, value);
    text
}

fn write_value(text: &mut String, value: &Value) {
    match value {
        Value::Null => text.push_str("null"),
        Value::Bool(true) => text.push_str("true"),
        Value::Bool(false) => text.push_str("false"),
        Value::Number(number) => write_number(text, number),
        Value::String(string) => write_string(text, string),
        Value::Array(items) => {
            text.push('[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    text.push_str(", ");
                }
                write_value(text, item);
            }
            text.push(']');
        }
        Value::Object(fields) => {
            text.push('{');
            for (index, (name, field)) in fields.iter().enumerate() {
                if index > 0 {
                    text.push_str(", ");
                }
                write_string(text, name);
                text.push_str(": ");
                write_value(text, field);
            }
            text.push('}');
        }
    }
}

fn write_number(text: &mut String, number: &Number) {
    if let Some(integer) = number.as_u64() {
        let _ = write!(text, "{integer}");
    } else if let Some(integer) = number.as_i64() {
        let _ = write!(text, "{integer}");
    } else if let Some(float) = number.as_f64() {
        text.push_str(&float_repr(float));
    }
}

/// Python's `repr` of a float: the shortest digits that read back as the same value,
/// positional while the decimal point falls within 16 digits of the first one, and in
/// exponent form with a signed exponent of at least two digits otherwise.
fn float_repr(value: f64) -> String {
    if value.is_nan() {
        return "NaN".into();
    }
    if value.is_infinite() {
        return if value > 0.0 { "Infinity" } else { "-Infinity" }.into();
    }
    // Rust's `{:e}` writes the same shortest round-trip digits as `d.ddde<exponent>`.
    let scientific = format!("{:e}", value.abs());
    let (mantissa, exponent) = scientific
        .split_once('e')
        .expect("an exponent in the {:e} form");
    let digits: String = mantissa.chars().filter(|c| *c != '.').collect();
    let exponent: i32 = exponent.parse().expect("a decimal exponent");
    // Where the decimal point falls, counted from the left of the digits.
    let point = exponent + 1;
    let sign = if value.is_sign_negative() { "-" } else { "" };
    let count = digits.len() as i32;
    let body = if point <= -4 || point > 16 {
        let (first, rest) = digits.split_at(1);
        let fraction = if rest.is_empty() {
            String::new()
        } else {
            format!(".{rest}")
        };
        let exponent_sign = if exponent < 0 { '-' } else { '+' };
        format!("{first}{fraction}e{exponent_sign}{:02}", exponent.abs())
    } else if point <= 0 {
        format!("0.{}{digits}", "0".repeat(point.unsigned_abs() as usize))
    } else if point < count {
        let (whole, fraction) = digits.split_at(point as usize);
        format!("{whole}.{fraction}")
    } else {
        format!("{digits}{}.0", "0".repeat((point - count) as usize))
    };
    format!("{sign}{body}")
}

fn write_string(text: &mut String, string: &str) {
    text.push('"');
    for character in string.chars() {
        match character {
            '"' => text.push_str("\\\""),
            '\\' => text.push_str("\\\\"),
            '\n' => text.push_str("\\n"),
            '\r' => text.push_str("\\r"),
            '\t' => text.push_str("\\t"),
            '\u{8}' => text.push_str("\\b"),
            '\u{c}' => text.push_str("\\f"),
            ' '..='~' => text.push(character),
            _ => {
                let mut units = [0u16; 2];
                for unit in character.encode_utf16(&mut units) {
                    let _ = write!(text, "\\u{unit:04x}");
                }
            }
        }
    }
    text.push('"');
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    // Every expected text below is what CPython 3.15.2 printed for `json.dumps` of the
    // same value; the script that produced them builds each value literally.

    #[test]
    fn scalars_and_integers_at_both_ends_of_their_range() {
        let value = json!([null, true, false, 0, -1, u64::MAX, i64::MIN]);
        assert_eq!(
            dumps(&value),
            r#"[null, true, false, 0, -1, 18446744073709551615, -9223372036854775808]"#
        );
    }

    #[test]
    fn floats_are_written_as_python_repr() {
        let value = json!([
            0.0,
            -0.0,
            1.0,
            0.1,
            0.5,
            2.5,
            123.456,
            1e15,
            1234567890123456.0,
            1e16,
            1.5e16,
            1e22,
            0.0001,
            0.00012,
            1e-05,
            1.5e-07,
            5e-324,
            1.7976931348623157e308,
            12.0,
            6.02214,
            100.0,
            1e100
        ]);
        assert_eq!(
            dumps(&value),
            r#"[0.0, -0.0, 1.0, 0.1, 0.5, 2.5, 123.456, 1000000000000000.0, 1234567890123456.0, 1e+16, 1.5e+16, 1e+22, 0.0001, 0.00012, 1e-05, 1.5e-07, 5e-324, 1.7976931348623157e+308, 12.0, 6.02214, 100.0, 1e+100]"#
        );
    }

    #[test]
    fn strings_escape_everything_outside_printable_ascii() {
        let value = json!([
            "",
            "plain /slash/",
            "quote \" and backslash \\",
            "\u{8}\u{c}\n\r\t",
            "\u{0}\u{1}\u{1f}\u{7f}",
            "caf\u{e9} \u{20ac} \u{800} \u{ffff}",
            "\u{1f600} \u{10000} \u{10ffff}"
        ]);
        assert_eq!(
            dumps(&value),
            r#"["", "plain /slash/", "quote \" and backslash \\", "\b\f\n\r\t", "\u0000\u0001\u001f\u007f", "caf\u00e9 \u20ac \u0800 \uffff", "\ud83d\ude00 \ud800\udc00 \udbff\udfff"]"#
        );
    }

    #[test]
    fn objects_keep_insertion_order_and_python_separators() {
        let value = json!({"b": [], "a": {}, "z": [1, {"y": null, "x": [true]}], "": "empty key"});
        assert_eq!(
            dumps(&value),
            r#"{"b": [], "a": {}, "z": [1, {"y": null, "x": [true]}], "": "empty key"}"#
        );
    }

    #[test]
    fn the_envelope_has_the_contract_fields_in_order() {
        let mut report = Report::default();
        report.data.insert(
            "engines".into(),
            json!({"betterleaks": "1.8.1", "lychee": "0.24.2"}),
        );
        let text = dumps(&report.envelope(&["version"], None, 0));
        let expected = r#"{"schema_version": 1, "tool_version": "0.37.0", "command": ["version"], "root": null, "status": "ok", "exit_code": 0, "data": {"engines": {"betterleaks": "1.8.1", "lychee": "0.24.2"}}, "errors": [], "warnings": [], "next_action": null}"#;
        // The version is the declared one, whatever it is when the test runs.
        assert_eq!(text, expected.replace("0.37.0", VERSION));
    }

    #[test]
    fn a_failure_without_an_error_gets_the_generic_one() {
        let value = Report::default().envelope(&["audit"], Some("/repository"), 1);
        assert_eq!(value["status"], "failed");
        assert_eq!(value["errors"][0]["code"], "command_failed");

        let mut report = Report::default();
        report.error("invalid_arguments", "unexpected argument");
        let value = report.envelope(&[], None, 2);
        assert_eq!(value["status"], "refused");
        assert_eq!(value["errors"].as_array().map(Vec::len), Some(1));
    }
}

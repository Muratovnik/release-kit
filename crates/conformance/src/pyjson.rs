//! JSON written as release-kit 0.37.x wrote it, so the suite can seed a receipt in the
//! form a release store holds.
//!
//! 0.37.x fingerprinted a release plan as the SHA-256 of
//! `json.dumps(value, sort_keys=True, separators=(",", ":"), ensure_ascii=True)` and
//! wrote a receipt with `json.dump(value, indent=2, sort_keys=True)` and a newline.
//! Both sort keys by code point, which is the order of Rust strings, and escape every
//! character outside printable ASCII as `\uXXXX`, a character beyond the Basic
//! Multilingual Plane as its surrogate pair. A float is refused: Python and Rust spell
//! some floats differently, and no receipt holds one.

use serde_json::Value;

use crate::sha256;

/// The canonical text a plan's fingerprint is taken over.
pub fn canonical(value: &Value) -> Result<String, String> {
    let mut text = String::new();
    write(value, None, 0, &mut text)?;
    Ok(text)
}

/// The SHA-256 of [`canonical`], in lowercase hexadecimal: a receipt's `plan_sha256`.
pub fn fingerprint(value: &Value) -> Result<String, String> {
    Ok(sha256::hex_digest(canonical(value)?.as_bytes()))
}

/// The bytes of a receipt as 0.37.x wrote it: indented by two, keys sorted,
/// ASCII only, and a final newline.
pub fn pretty(value: &Value) -> Result<String, String> {
    let mut text = String::new();
    write(value, Some(2), 0, &mut text)?;
    text.push('\n');
    Ok(text)
}

fn write(
    value: &Value,
    indent: Option<usize>,
    depth: usize,
    out: &mut String,
) -> Result<(), String> {
    let newline = |out: &mut String, depth: usize| {
        if let Some(width) = indent {
            out.push('\n');
            out.extend(std::iter::repeat_n(' ', width * depth));
        }
    };
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(flag) => out.push_str(if *flag { "true" } else { "false" }),
        Value::Number(number) if number.is_i64() || number.is_u64() => {
            out.push_str(&number.to_string());
        }
        Value::Number(number) => {
            return Err(format!(
                "the float {number} has no spelling both implementations share"
            ));
        }
        Value::String(text) => string(text, out),
        Value::Array(items) if items.is_empty() => out.push_str("[]"),
        Value::Array(items) => {
            out.push('[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                newline(out, depth + 1);
                write(item, indent, depth + 1, out)?;
            }
            newline(out, depth);
            out.push(']');
        }
        Value::Object(fields) if fields.is_empty() => out.push_str("{}"),
        Value::Object(fields) => {
            let mut names: Vec<&String> = fields.keys().collect();
            names.sort();
            out.push('{');
            for (index, name) in names.into_iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                newline(out, depth + 1);
                string(name, out);
                out.push_str(if indent.is_some() { ": " } else { ":" });
                write(&fields[name], indent, depth + 1, out)?;
            }
            newline(out, depth);
            out.push('}');
        }
    }
    Ok(())
}

/// A string as Python's `ensure_ascii` encoder writes it.
fn string(text: &str, out: &mut String) {
    out.push('"');
    for character in text.chars() {
        match character {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            ' '..='~' => out.push(character),
            _ => {
                let mut units = [0u16; 2];
                for unit in character.encode_utf16(&mut units) {
                    out.push_str(&format!("\\u{unit:04x}"));
                }
            }
        }
    }
    out.push('"');
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A value with every kind the encoders spell: unsorted keys at two depths,
    /// characters inside and beyond the Basic Multilingual Plane, the short escapes,
    /// other control characters, DEL and empty containers.
    fn sample() -> Value {
        serde_json::json!({
            "b": [1, -2, true, false, null, [], {}],
            "a": {"z": "caf\u{e9} \u{1f600} \u{2028}", "y": "q\"b\\s/\n\r\t\u{8}\u{c}\u{1}\u{7f}<&>"},
            "\u{e9}": 0,
        })
    }

    /// The expected texts and digest were printed by CPython 3.13 with the calls of
    /// release-kit 0.37.x on the same value, so they are an oracle independent of this
    /// module.
    #[test]
    fn canonical_text_and_fingerprint_equal_the_references() {
        let u = '\\';
        let expected = format!(
            "{{\"a\":{{\"y\":\"q{u}\"b{u}{u}s/{u}n{u}r{u}t{u}b{u}f{u}u0001{u}u007f<&>\",\
             \"z\":\"caf{u}u00e9 {u}ud83d{u}ude00 {u}u2028\"}},\
             \"b\":[1,-2,true,false,null,[],{{}}],\"{u}u00e9\":0}}"
        );
        assert_eq!(canonical(&sample()).unwrap(), expected);
        assert_eq!(
            fingerprint(&sample()).unwrap(),
            "da4c1795c675ef392029c9946c8331677562580e83c663dc665cd87c2dcc64fb"
        );
    }

    #[test]
    fn a_receipt_is_written_indented_by_two_with_a_final_newline() {
        let u = '\\';
        let expected = format!(
            "{{\n  \"a\": {{\n    \"y\": \"q{u}\"b{u}{u}s/{u}n{u}r{u}t{u}b{u}f{u}u0001{u}u007f<&>\",\n    \
             \"z\": \"caf{u}u00e9 {u}ud83d{u}ude00 {u}u2028\"\n  }},\n  \"b\": [\n    1,\n    -2,\n    \
             true,\n    false,\n    null,\n    [],\n    {{}}\n  ],\n  \"{u}u00e9\": 0\n}}\n"
        );
        assert_eq!(pretty(&sample()).unwrap(), expected);
    }

    #[test]
    fn a_float_is_refused() {
        assert!(canonical(&serde_json::json!({"timeout": 1.5})).is_err());
    }
}

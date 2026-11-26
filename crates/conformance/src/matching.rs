//! Placeholders, normalisation of the command's output, and the JSON pattern match.
//!
//! A case names machine-specific values by placeholder, `${name}` or `${name:argument}`.
//! In the command's input they are expanded; in its output the scratch paths are
//! replaced by their placeholders, so one expectation holds on every machine.

use serde_json::Value;

/// Resolves one placeholder by name and argument: its value, `None` to leave it for the
/// output side, or an error for a name it does not know.
pub type Resolve<'a> = dyn FnMut(&str, Option<&str>) -> Result<Option<String>, String> + 'a;

/// Expand every `${...}` in `text` with `resolve`, which refuses names it does not know.
pub fn expand(text: &str, resolve: &mut Resolve) -> Result<String, String> {
    let mut result = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("${") {
        result.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        let end = after
            .find('}')
            .ok_or_else(|| format!("unterminated placeholder in {text:?}"))?;
        let token = &after[..end];
        let (name, argument) = match token.split_once(':') {
            Some((name, argument)) => (name, Some(argument)),
            None => (token, None),
        };
        match resolve(name, argument)? {
            Some(value) => result.push_str(&value),
            // Left for the output side, which writes the same placeholder.
            None => result.push_str(&rest[start..start + 2 + end + 1]),
        }
        rest = &after[end + 1..];
    }
    result.push_str(rest);
    Ok(result)
}

/// Replaces scratch paths in output with their placeholders.
pub struct Normaliser {
    /// Placeholder and path spellings, longest path first so a nested path wins.
    paths: Vec<(String, String)>,
}

impl Normaliser {
    pub fn new(paths: &[(&str, &std::path::Path)]) -> Normaliser {
        let mut spellings = Vec::new();
        for (name, path) in paths {
            let native = path.to_string_lossy().into_owned();
            let forward = native.replace('\\', "/");
            spellings.push((format!("${{{name}}}"), native.clone()));
            if forward != native {
                spellings.push((format!("${{{name}}}"), forward));
            }
        }
        spellings.sort_by_key(|(_, path)| std::cmp::Reverse(path.len()));
        Normaliser { paths: spellings }
    }

    /// Replace each scratch path by its placeholder and write the path that continues
    /// it with `/`, so `C:\...\repository\notes.md` reads `${root}/notes.md`.
    pub fn text(&self, text: &str) -> String {
        // ASCII case folding keeps byte offsets; Windows paths compare without case.
        let fold = |value: &str| {
            if cfg!(windows) {
                value.to_ascii_lowercase()
            } else {
                value.to_owned()
            }
        };
        let folded = fold(text);
        let mut result = String::with_capacity(text.len());
        let mut position = 0;
        while position < text.len() {
            let found = self
                .paths
                .iter()
                .find(|(_, path)| folded[position..].starts_with(&fold(path)));
            match found {
                Some((placeholder, path)) => {
                    result.push_str(placeholder);
                    position += path.len();
                    while let Some(character) = text[position..].chars().next() {
                        if character.is_whitespace() || "\"'`,;()[]".contains(character) {
                            break;
                        }
                        result.push(if character == '\\' { '/' } else { character });
                        position += character.len_utf8();
                    }
                }
                None => {
                    let character = text[position..].chars().next().expect("inside the text");
                    result.push(character);
                    position += character.len_utf8();
                }
            }
        }
        result
    }

    /// Normalise every string in a JSON value.
    pub fn json(&self, value: &mut Value) {
        match value {
            Value::String(text) => *text = self.text(text),
            Value::Array(items) => items.iter_mut().for_each(|item| self.json(item)),
            Value::Object(fields) => fields.values_mut().for_each(|field| self.json(field)),
            _ => {}
        }
    }
}

/// The wildcard string that matches any value, `null` included.
pub const ANY: &str = "${any}";

/// The first element of an array pattern whose other elements match in any order.
pub const ANY_ORDER: &str = "<any order>";

/// Match `actual` against the pattern `expected` and describe every difference.
///
/// An object pattern names the fields that must be present and match; other fields are
/// allowed, as `docs/cli-json.md` tells consumers to tolerate them. An array pattern
/// matches an array of the same length element by element; one that starts with
/// [`ANY_ORDER`] matches an array of its other elements' length in any order, as the
/// contract leaves the order of findings open. Other values must be equal.
pub fn json(expected: &Value, actual: &Value, at: &str, differences: &mut Vec<String>) {
    match (expected, actual) {
        (Value::String(pattern), _) if pattern == ANY => {}
        (Value::Array(patterns), Value::Array(items))
            if patterns.first().and_then(Value::as_str) == Some(ANY_ORDER) =>
        {
            any_order(&patterns[1..], items, at, differences);
        }
        (Value::Object(fields), Value::Object(present)) => {
            for (name, pattern) in fields {
                let path = format!("{at}.{name}");
                match present.get(name) {
                    Some(value) => json(pattern, value, &path, differences),
                    None => differences.push(format!("{path}: missing, expected {pattern}")),
                }
            }
        }
        (Value::Array(patterns), Value::Array(items)) => {
            if patterns.len() != items.len() {
                differences.push(format!(
                    "{at}: expected {} item(s), got {}: {actual}",
                    patterns.len(),
                    items.len()
                ));
                return;
            }
            for (index, (pattern, item)) in patterns.iter().zip(items).enumerate() {
                json(pattern, item, &format!("{at}[{index}]"), differences);
            }
        }
        _ if expected == actual => {}
        _ => differences.push(format!("{at}: expected {expected}, got {actual}")),
    }
}

/// Pair each pattern with the first unpaired item it matches. Patterns in a case are
/// distinct findings, so a first match is the match; overlapping patterns would need
/// an order that makes a greedy pairing succeed.
fn any_order(patterns: &[Value], items: &[Value], at: &str, differences: &mut Vec<String>) {
    if patterns.len() != items.len() {
        differences.push(format!(
            "{at}: expected {} item(s) in any order, got {}: {}",
            patterns.len(),
            items.len(),
            Value::Array(items.to_vec())
        ));
        return;
    }
    let mut paired = vec![false; items.len()];
    for pattern in patterns {
        let found = (0..items.len()).find(|&index| {
            let mut found = Vec::new();
            !paired[index] && {
                json(pattern, &items[index], at, &mut found);
                found.is_empty()
            }
        });
        match found {
            Some(index) => paired[index] = true,
            None => differences.push(format!(
                "{at}: no item matches {pattern} among {}",
                Value::Array(items.to_vec())
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json as value;
    use std::path::Path;

    fn differences(expected: Value, actual: Value) -> Vec<String> {
        let mut found = Vec::new();
        json(&expected, &actual, "$", &mut found);
        found
    }

    #[test]
    fn an_object_pattern_allows_fields_it_does_not_name() {
        let actual = value!({"status": "ok", "tool_version": "9.9.9"});
        assert!(differences(value!({"status": "ok"}), actual).is_empty());
    }

    #[test]
    fn a_named_field_that_differs_or_is_missing_is_reported() {
        let actual = value!({"status": "ok", "data": {}});
        let found = differences(
            value!({"status": "failed", "data": {"scope": "worktree"}}),
            actual,
        );
        // Fields are visited in the pattern's key order, which serde_json keeps sorted.
        assert_eq!(
            found,
            vec![
                "$.data.scope: missing, expected \"worktree\"".to_owned(),
                "$.status: expected \"failed\", got \"ok\"".to_owned(),
            ]
        );
    }

    #[test]
    fn an_array_pattern_needs_the_same_length_and_null_is_not_absent() {
        assert_eq!(differences(value!([1]), value!([1, 2])).len(), 1);
        assert_eq!(
            differences(
                value!({"engines": {"lychee": null}}),
                value!({"engines": {}})
            )
            .len(),
            1
        );
        assert!(differences(value!({"lychee": ANY}), value!({"lychee": null})).is_empty());
    }

    #[test]
    fn an_any_order_pattern_pairs_every_item_once() {
        let actual = value!([{"path": "b", "kind": "x"}, {"path": "a", "kind": "x"}]);
        let pattern = value!([ANY_ORDER, {"path": "a"}, {"path": "b"}]);
        assert!(differences(pattern, actual.clone()).is_empty());
        let twice = value!([ANY_ORDER, {"path": "a"}, {"path": "a"}]);
        assert_eq!(differences(twice, actual.clone()).len(), 1);
        let short = value!([ANY_ORDER, {"path": "a"}]);
        assert_eq!(differences(short, actual).len(), 1);
    }

    #[test]
    fn scratch_paths_become_placeholders_with_forward_slashes() {
        let base = if cfg!(windows) {
            "C:\\Temp\\case"
        } else {
            "/tmp/case"
        };
        let root = format!("{base}{}repository", std::path::MAIN_SEPARATOR);
        let normaliser =
            Normaliser::new(&[("scratch", Path::new(base)), ("root", Path::new(&root))]);
        let separator = std::path::MAIN_SEPARATOR;
        let text = format!(
            "finding in {root}{separator}docs{separator}a.md: private-value; scratch {base}"
        );
        assert_eq!(
            normaliser.text(&text),
            "finding in ${root}/docs/a.md: private-value; scratch ${scratch}"
        );
    }

    #[test]
    fn expansion_refuses_an_unknown_placeholder_and_keeps_deferred_ones() {
        let mut resolve = |name: &str, _: Option<&str>| match name {
            "zero" => Ok(Some("0".repeat(4))),
            "root" => Ok(None),
            other => Err(format!("unknown placeholder {other}")),
        };
        assert_eq!(
            expand("a ${zero} ${root}", &mut resolve).unwrap(),
            "a 0000 ${root}"
        );
        assert!(expand("${nope}", &mut resolve).is_err());
    }
}

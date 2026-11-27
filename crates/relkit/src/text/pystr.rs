//! The `str` methods of Python whose results reach a finding.
//!
//! Python's whitespace is not Rust's: `str.isspace()` also holds for U+001C to U+001F,
//! and its line boundaries include U+000B, U+000C, U+001C to U+001E, U+0085, U+2028 and
//! U+2029. A rule that split or trimmed with Rust's definitions would see other words and
//! other lines than the reference.

use std::borrow::Cow;

use super::classes::is_space;

/// Whether `str.splitlines()` ends a line at this character.
pub fn is_line_boundary(character: char) -> bool {
    matches!(
        character,
        '\n' | '\r'
            | '\u{b}'
            | '\u{c}'
            | '\u{1c}'
            | '\u{1d}'
            | '\u{1e}'
            | '\u{85}'
            | '\u{2028}'
            | '\u{2029}'
    )
}

/// `str.splitlines()`: lines without their endings; `\r\n` is one boundary, and a
/// final boundary opens no empty line.
pub fn splitlines(text: &str) -> Vec<&str> {
    let mut lines = Vec::new();
    let mut start = 0;
    let mut characters = text.char_indices().peekable();
    while let Some((index, character)) = characters.next() {
        if !is_line_boundary(character) {
            continue;
        }
        lines.push(&text[start..index]);
        start = index + character.len_utf8();
        if character == '\r' && characters.peek().is_some_and(|&(_, next)| next == '\n') {
            characters.next();
            start += 1;
        }
    }
    if start < text.len() {
        lines.push(&text[start..]);
    }
    lines
}

/// `str.split()` without arguments: the runs between Python whitespace.
pub fn split_whitespace(text: &str) -> Vec<&str> {
    text.split(is_space)
        .filter(|word| !word.is_empty())
        .collect()
}

/// `str.strip()` without arguments.
pub fn strip(text: &str) -> &str {
    text.trim_matches(is_space)
}

/// `str.lstrip()` without arguments.
pub fn lstrip(text: &str) -> &str {
    text.trim_start_matches(is_space)
}

/// `str.rstrip()` without arguments.
pub fn rstrip(text: &str) -> &str {
    text.trim_end_matches(is_space)
}

/// `str.strip(characters)`.
pub fn strip_chars<'a>(text: &'a str, characters: &str) -> &'a str {
    text.trim_matches(|c| characters.contains(c))
}

/// `str.lstrip(characters)`.
pub fn lstrip_chars<'a>(text: &'a str, characters: &str) -> &'a str {
    text.trim_start_matches(|c| characters.contains(c))
}

/// `str.rstrip(characters)`.
pub fn rstrip_chars<'a>(text: &'a str, characters: &str) -> &'a str {
    text.trim_end_matches(|c| characters.contains(c))
}

/// `re.sub(r"\s+", " ", text)`: every run of Python whitespace as one space.
pub fn collapse_whitespace(text: &str) -> Cow<'_, str> {
    replace_whitespace(text, Some(' '))
}

/// `re.sub(r"\s+", "", text)`: the text without Python whitespace.
pub fn remove_whitespace(text: &str) -> Cow<'_, str> {
    replace_whitespace(text, None)
}

fn replace_whitespace(text: &str, replacement: Option<char>) -> Cow<'_, str> {
    // A text whose only whitespace is single spaces is its own collapsed form.
    let unchanged = match replacement {
        Some(' ') => {
            let mut previous_space = false;
            text.chars().all(|c| {
                let space = is_space(c);
                let fine = !space || (c == ' ' && !previous_space);
                previous_space = space;
                fine
            })
        }
        _ => !text.chars().any(is_space),
    };
    if unchanged {
        return Cow::Borrowed(text);
    }
    let mut result = String::with_capacity(text.len());
    let mut in_space = false;
    for character in text.chars() {
        if is_space(character) {
            if !in_space && let Some(replacement) = replacement {
                result.push(replacement);
            }
            in_space = true;
        } else {
            result.push(character);
            in_space = false;
        }
    }
    Cow::Owned(result)
}

/// Python's `repr` of a string.
pub fn repr(text: &str) -> String {
    use icu_properties::props::GeneralCategory;
    let categories = icu_properties::CodePointMapData::<GeneralCategory>::new();
    let quote = if text.contains('\'') && !text.contains('"') {
        '"'
    } else {
        '\''
    };
    let mut answer = String::with_capacity(text.len() + 2);
    answer.push(quote);
    for character in text.chars() {
        match character {
            '\\' => answer.push_str("\\\\"),
            '\t' => answer.push_str("\\t"),
            '\n' => answer.push_str("\\n"),
            '\r' => answer.push_str("\\r"),
            _ if character == quote => {
                answer.push('\\');
                answer.push(character);
            }
            ' ' => answer.push(' '),
            _ => {
                let printable = !matches!(
                    categories.get(character),
                    GeneralCategory::Control
                        | GeneralCategory::Format
                        | GeneralCategory::Surrogate
                        | GeneralCategory::PrivateUse
                        | GeneralCategory::Unassigned
                        | GeneralCategory::LineSeparator
                        | GeneralCategory::ParagraphSeparator
                        | GeneralCategory::SpaceSeparator
                );
                let code = u32::from(character);
                match (printable, code) {
                    (true, _) => answer.push(character),
                    (false, ..0x100) => answer.push_str(&format!("\\x{code:02x}")),
                    (false, ..0x10000) => answer.push_str(&format!("\\u{code:04x}")),
                    (false, _) => answer.push_str(&format!("\\U{code:08x}")),
                }
            }
        }
    }
    answer.push(quote);
    answer
}

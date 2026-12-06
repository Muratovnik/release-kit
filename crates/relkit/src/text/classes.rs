//! The character classes of Python's `re` module, generated from Python 3.15.2.
//!
//! Python's classes are not the Unicode classes of the `regex` crate: Python's `\w`
//! matches `²` and `½` and no combining mark, its `\s` matches U+001C to U+001F, and its
//! case-insensitive `i` matches U+0130 and U+0131. The builtin rules are defined by what
//! Python matches, so they are built from these tables (see `rules`).

use std::cmp::Ordering;
use std::fmt::Write;

use super::python_classes::{self, Table};

fn contains(table: Table, character: char) -> bool {
    table
        .binary_search_by(|&(lo, hi)| {
            if hi < character {
                Ordering::Less
            } else if lo > character {
                Ordering::Greater
            } else {
                Ordering::Equal
            }
        })
        .is_ok()
}

/// Whether Python's `\w` matches: `str.isalnum()` or `_`.
pub fn is_word(character: char) -> bool {
    contains(python_classes::WORD, character)
}

/// Whether Python's `\d` matches: `str.isdecimal()`.
pub fn is_digit(character: char) -> bool {
    contains(python_classes::DIGIT, character)
}

/// Whether Python's `\s` matches, which is also `str.isspace()`.
pub fn is_space(character: char) -> bool {
    contains(python_classes::SPACE, character)
}

/// One class of the builtin patterns, by its spelling there: `\w`, `(?i)[A-Z]`, `(?i)k`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Class {
    table: Table,
}

impl Class {
    /// The class spelled so in a builtin pattern; `None` names a class the generator
    /// does not compute, which the generator `tools/python_tables.py` of tag `v1.0.0`
    /// must then add.
    pub(crate) fn named(spelling: &str) -> Option<Class> {
        python_classes::CLASSES
            .iter()
            .find(|(name, _)| *name == spelling)
            .map(|&(_, table)| Class { table })
    }

    pub(crate) fn contains(self, character: char) -> bool {
        contains(self.table, character)
    }

    /// The class in the syntax of the `regex` crate, every member written as a code
    /// point so no member is read as syntax.
    pub(crate) fn to_regex(self) -> String {
        let mut syntax = String::with_capacity(self.table.len() * 20 + 2);
        syntax.push('[');
        for &(lo, hi) in self.table {
            let _ = write!(syntax, "\\x{{{:x}}}", u32::from(lo));
            if hi != lo {
                let _ = write!(syntax, "-\\x{{{:x}}}", u32::from(hi));
            }
        }
        if self.table.is_empty() {
            // An empty class matches nothing; the crate spells that as a negated
            // class of everything.
            syntax.push_str("^\\x{0}-\\x{10ffff}");
        }
        syntax.push(']');
        syntax
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every edge of every table, through the syntax the patterns are built from: a
    /// range written wrong shifts an edge by one character, and this sees it.
    #[test]
    fn each_class_in_regex_syntax_matches_exactly_its_table() {
        assert!(
            python_classes::CLASSES.len() > 40,
            "every class is generated"
        );
        for &(spelling, table) in python_classes::CLASSES {
            let class = Class { table };
            let regex = regex::Regex::new(&format!("^{}$", class.to_regex())).unwrap();
            let mut probed = 0;
            for &(lo, hi) in table {
                let edges = [
                    u32::from(lo).checked_sub(1),
                    Some(lo.into()),
                    Some(hi.into()),
                ];
                for point in edges.into_iter().flatten().chain([u32::from(hi) + 1]) {
                    let Some(character) = char::from_u32(point) else {
                        continue;
                    };
                    let expected = contains(table, character);
                    assert_eq!(
                        regex.is_match(character.encode_utf8(&mut [0; 4])),
                        expected,
                        "{spelling} at U+{point:04X}"
                    );
                    probed += 1;
                }
            }
            assert!(probed >= table.len() * 3, "{spelling}: edges probed");
        }
    }

    #[test]
    fn the_classes_differ_from_the_regex_crate_where_python_does() {
        // Python's \w takes the numbers and leaves the combining marks out.
        assert!(is_word('²') && is_word('½') && !is_word('\u{301}'));
        assert!(is_space('\u{1c}') && is_space('\u{85}') && !is_space('\u{200b}'));
        assert!(is_digit('\u{660}') && !is_digit('²'));
        let i = Class::named("(?i)i").unwrap();
        assert!(i.contains('\u{130}') && i.contains('\u{131}') && i.contains('I'));
        assert!(Class::named("(?i)k").unwrap().contains('\u{212a}'));
    }
}

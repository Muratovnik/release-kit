//! The builtin patterns, rewritten for the `regex` crate so they match what the Python
//! reference matches.
//!
//! Each pattern is written in Python's syntax, as `exposure/rules.py` writes it, with two
//! rewrites the crate needs, because it has no look-around:
//!
//! - A look-behind or `\b` that opens a pattern becomes a test of the character before a
//!   match (`not_after`). Every `\b` that opens one stands before a word character, so it
//!   means "not after a word character".
//! - A `\b` after the last word character becomes a consumed `(?:\W|\Z)`, a look-ahead at
//!   the end becomes a consumed alternative, and the one `\b` inside a pattern, between
//!   `[^\n]*` and a word, becomes `(?:[^\n]*[^\w\n])?`. These patterns are only searched
//!   for, never read for their extent, so consuming changes nothing.
//!
//! Then every class, every `\w`, `\d`, `\s` and `\W` and, in a case-insensitive pattern,
//! every letter becomes the class Python 3.15.2 gives it (`text::classes`): Python's
//! classes are not the crate's, and its case-insensitive `i` also matches U+0130 and
//! U+0131.

use std::sync::LazyLock;

use regex::{Captures, Regex};

use crate::text::classes::Class;

/// One builtin pattern.
#[derive(Debug)]
pub struct Pattern {
    name: &'static str,
    regex: Regex,
    /// Characters a match may not follow; the rewrite of an opening look-behind or `\b`.
    not_after: Option<Class>,
}

impl Pattern {
    fn new(name: &'static str, not_after: Option<&str>, source: &str) -> Pattern {
        let not_after = not_after.map(|spelling| class(name, spelling));
        let syntax = translate(name, source);
        let regex =
            Regex::new(&syntax).unwrap_or_else(|error| panic!("builtin pattern {name}: {error}"));
        Pattern {
            name,
            regex,
            not_after,
        }
    }

    /// The name `exposure/rules.py` gives the pattern.
    pub fn name(&self) -> &'static str {
        self.name
    }

    fn allowed_at(&self, text: &str, start: usize) -> bool {
        match (self.not_after, text[..start].chars().next_back()) {
            (Some(class), Some(before)) => !class.contains(before),
            _ => true,
        }
    }

    /// `pattern.search(text) is not None`. It asks only where a match starts, which the
    /// crate answers without resolving groups.
    pub fn search(&self, text: &str) -> bool {
        let mut position = 0;
        while let Some(found) = self.regex.find_at(text, position) {
            if self.allowed_at(text, found.start()) {
                return true;
            }
            position = next_boundary(text, found.start());
            if position > text.len() {
                break;
            }
        }
        false
    }

    /// `pattern.finditer(text)`: the leftmost match from where the last one ended, each
    /// with the extent and groups Python's backtracking gives it, which is the extent the
    /// crate's leftmost-first search gives for the same start.
    pub fn captures_iter<'t>(&'t self, text: &'t str) -> impl Iterator<Item = Captures<'t>> + 't {
        let mut position = 0;
        std::iter::from_fn(move || {
            while position <= text.len() {
                let captures = self.regex.captures_at(text, position)?;
                let whole = captures.get(0).expect("group 0");
                if self.allowed_at(text, whole.start()) {
                    position = if whole.end() > whole.start() {
                        whole.end()
                    } else {
                        next_boundary(text, whole.end())
                    };
                    return Some(captures);
                }
                position = next_boundary(text, whole.start());
            }
            None
        })
    }
}

fn next_boundary(text: &str, index: usize) -> usize {
    text[index..]
        .chars()
        .next()
        .map_or(text.len() + 1, |c| index + c.len_utf8())
}

fn class(name: &str, spelling: &str) -> Class {
    Class::named(spelling).unwrap_or_else(|| {
        panic!("builtin pattern {name}: class {spelling} is not generated; add it to tools/python_tables.py of tag v1.0.0")
    })
}

/// A pattern in Python's syntax, in the syntax of the `regex` crate with Python's
/// classes. Only what the builtin patterns use is accepted; anything else is a
/// programming error the tests reach at once.
fn translate(name: &str, source: &str) -> String {
    let (ignore_case, multiline, body) = match source {
        _ if source.starts_with("(?im)") => (true, true, &source[5..]),
        _ if source.starts_with("(?i)") => (true, false, &source[4..]),
        _ => (false, false, source),
    };
    let prefix = if ignore_case { "(?i)" } else { "" };
    let mut syntax = String::from(if multiline { "(?m)" } else { "" });
    let characters: Vec<char> = body.chars().collect();
    let mut index = 0;
    while index < characters.len() {
        let character = characters[index];
        index += 1;
        match character {
            '\\' => {
                let escaped = characters[index];
                index += 1;
                match escaped {
                    'w' | 'd' | 's' | 'W' => {
                        syntax.push_str(&class(name, &format!("\\{escaped}")).to_regex());
                    }
                    'A' => syntax.push_str("\\A"),
                    'Z' => syntax.push_str("\\z"),
                    'n' => syntax.push_str("\\n"),
                    _ if escaped.is_ascii_punctuation() => {
                        syntax.push('\\');
                        syntax.push(escaped);
                    }
                    _ => panic!("builtin pattern {name}: unsupported escape \\{escaped}"),
                }
            }
            '[' => {
                let start = index - 1;
                if characters.get(index) == Some(&'^') {
                    index += 1;
                }
                if characters.get(index) == Some(&']') {
                    index += 1;
                }
                while characters[index] != ']' {
                    index += if characters[index] == '\\' { 2 } else { 1 };
                }
                index += 1;
                let spelling: String = characters[start..index].iter().collect();
                syntax.push_str(&class(name, &format!("{prefix}{spelling}")).to_regex());
            }
            '(' if characters.get(index) == Some(&'?') => {
                assert_eq!(
                    characters.get(index + 1),
                    Some(&':'),
                    "builtin pattern {name}: only non-capturing groups; look-around is rewritten"
                );
                syntax.push_str("(?:");
                index += 2;
            }
            '$' if !multiline => panic!("builtin pattern {name}: write \\Z for the end"),
            _ if ignore_case && character.is_ascii_alphabetic() => {
                let spelling = format!("(?i){}", character.to_ascii_lowercase());
                syntax.push_str(&class(name, &spelling).to_regex());
            }
            _ => syntax.push(character),
        }
    }
    syntax
}

/// The part of the two attribution patterns and the identity test that names a tool
/// (`AI_VENDOR`).
pub(super) const AI_VENDOR: &str = r"(?:(?:anthropic\s+)?claude|(?:openai\s+)?(?:codex|chatgpt)|(?:github\s+)?copilot|(?:google\s+)?gemini|cursor|windsurf|devin|(?:ai|coding)\s+agent)";
/// A comment marker a line may open with (`COMMENT_PREFIX`).
const COMMENT_PREFIX: &str = r"(?:[#;]|//|/\*+|\*|<!--)?\s*";
/// A word ends here: the rewrite of `\b` after a word character.
const WORD_END: &str = r"(?:\W|\Z)";
/// The rewrite of an opening `\b` before a word character.
const AFTER_NON_WORD: Option<&str> = Some(r"\w");

/// Every builtin pattern of `exposure/rules.py`, by its name there.
pub struct Builtins {
    pub windows_user_root: Pattern,
    pub unc_user_root: Pattern,
    pub windows_compat_user_root: Pattern,
    pub posix_user_root: Pattern,
    pub file_uri_user_root: Pattern,
    pub root_home: Pattern,
    pub file_uri_root_home: Pattern,
    pub variable_anchored_path: Pattern,
    pub file_relative_path: Pattern,
    pub internal_planning: [Pattern; 3],
    pub ai_attribution: [Pattern; 2],
    pub ai_identity: Pattern,
    pub machine_observation: [Pattern; 2],
}

impl Builtins {
    fn new() -> Builtins {
        let user = r#"([^\\/\s"'<>:]+)"#;
        let posix_user = r#"([^/\s"'<>:]+)"#;
        // `(?=$|[\s"')])` at the end of a root home: Python's `$` also stands before a
        // final line feed, which `\s` consumes.
        let root_end = r#"(?:/|\Z|[\s"')])"#;
        Builtins {
            windows_user_root: Pattern::new(
                "WINDOWS_USER_ROOT",
                AFTER_NON_WORD,
                &format!(r"(?i)[A-Z]:[\\/]+(?:Users|Documents and Settings)[\\/]+{user}"),
            ),
            unc_user_root: Pattern::new(
                "UNC_USER_ROOT",
                Some("(?i)[A-Za-z0-9:]"),
                &format!(
                    r#"(?i)[\\/]{{2,}}[^\\/\s"'<>:]+[\\/]+(?:(?:[A-Z]\$)[\\/]+)?(?:Users|Documents and Settings)[\\/]+{user}"#
                ),
            ),
            windows_compat_user_root: Pattern::new(
                "WINDOWS_COMPAT_USER_ROOT",
                Some("(?i)[A-Za-z0-9/]"),
                &format!(
                    r"(?i)/(?:mnt|cygdrive)/[a-z]/(?:Users|Documents and Settings)/{posix_user}"
                ),
            ),
            posix_user_root: Pattern::new(
                "POSIX_USER_ROOT",
                Some("(?i)[A-Za-z0-9/]"),
                &format!(r"(?i)/(?:Users|home|var/home)/{posix_user}"),
            ),
            file_uri_user_root: Pattern::new(
                "FILE_URI_USER_ROOT",
                AFTER_NON_WORD,
                &format!(r#"(?i)file:(?://[^/\s"'<>:]+)?/+(?:Users|home|var/home)/{posix_user}"#),
            ),
            root_home: Pattern::new(
                "ROOT_HOME",
                Some("(?i)[A-Za-z0-9/]"),
                &format!("(?i)/root{root_end}"),
            ),
            file_uri_root_home: Pattern::new(
                "FILE_URI_ROOT_HOME",
                AFTER_NON_WORD,
                &format!(r#"(?i)file:(?://[^/\s"'<>:]+)?/+root{root_end}"#),
            ),
            variable_anchored_path: Pattern::new(
                "VARIABLE_ANCHORED_PATH",
                None,
                r"\$\{[A-Z_][A-Z0-9_]*\}/((?:\.\./)+[A-Za-z0-9_.\-/]*)",
            ),
            file_relative_path: Pattern::new(
                "FILE_RELATIVE_PATH",
                None,
                r#"(?:^|["'\s=])((?:\.\./)+[A-Za-z0-9_.\-/]*)"#,
            ),
            internal_planning: [
                Pattern::new(
                    "INTERNAL_PLANNING_PATTERNS[0]",
                    None,
                    r"(?im)^\s*card\s*:\s*\d+(?:\s*,\s*\d+)*\s*$",
                ),
                Pattern::new(
                    "INTERNAL_PLANNING_PATTERNS[1]",
                    AFTER_NON_WORD,
                    &format!(r"(?i)card\s*#\s*\d+{WORD_END}"),
                ),
                Pattern::new(
                    "INTERNAL_PLANNING_PATTERNS[2]",
                    None,
                    r"(?i)<!--\s*kb:[^>]+-->",
                ),
            ],
            ai_attribution: [
                Pattern::new(
                    "AI_ATTRIBUTION_PATTERNS[0]",
                    None,
                    &format!(
                        r"(?im)^\s*{COMMENT_PREFIX}(?:co-authored-by|generated-by|reviewed-by|tested-by):(?:[^\n]*[^\w\n])?{AI_VENDOR}{WORD_END}"
                    ),
                ),
                Pattern::new(
                    "AI_ATTRIBUTION_PATTERNS[1]",
                    None,
                    &format!(
                        r"(?im)^\s*{COMMENT_PREFIX}(?:this\s+(?:file|code|change|commit|pull\s+request)\s+(?:was|is)\s+)?(?:generated|written|reviewed|tested|created|ai[- ]assisted)\s+(?:with|by|using)\s+{AI_VENDOR}{WORD_END}"
                    ),
                ),
            ],
            ai_identity: Pattern::new(
                "AI_IDENTITY",
                AFTER_NON_WORD,
                &format!("(?i){AI_VENDOR}{WORD_END}"),
            ),
            machine_observation: [
                Pattern::new(
                    "MACHINE_OBSERVATION_PATTERNS[0]",
                    AFTER_NON_WORD,
                    &format!(r"(?i)on\s+(?:this|my|our)\s+workstation{WORD_END}"),
                ),
                Pattern::new(
                    "MACHINE_OBSERVATION_PATTERNS[1]",
                    AFTER_NON_WORD,
                    &format!(
                        r"(?i)(?:the|this|my|our)\s+(?:real\s+)?(?:installation|workstation)\s+(?:has|had|contains?|uses?|reports?|shows?|includes?){WORD_END}"
                    ),
                ),
            ],
        }
    }

    fn all(&self) -> impl Iterator<Item = &Pattern> {
        [
            &self.windows_user_root,
            &self.unc_user_root,
            &self.windows_compat_user_root,
            &self.posix_user_root,
            &self.file_uri_user_root,
            &self.root_home,
            &self.file_uri_root_home,
            &self.variable_anchored_path,
            &self.file_relative_path,
            &self.ai_identity,
        ]
        .into_iter()
        .chain(&self.internal_planning)
        .chain(&self.ai_attribution)
        .chain(&self.machine_observation)
    }
}

static BUILTINS: LazyLock<Builtins> = LazyLock::new(Builtins::new);

/// The builtin patterns, compiled on first use.
pub fn builtins() -> &'static Builtins {
    &BUILTINS
}

/// A builtin pattern by the name `exposure/rules.py` gives it, such as `ROOT_HOME` or
/// `AI_ATTRIBUTION_PATTERNS[1]`.
pub fn builtin(name: &str) -> Option<&'static Pattern> {
    builtins().all().find(|pattern| pattern.name == name)
}

/// Literals every match of a pattern must contain, checked before it runs (`_Gate`).
///
/// Each group is a set of alternatives of which at least one must occur, and every group
/// must be satisfied. A gate only rules out: the reference skips a pattern its gate
/// rejects, so the port does too, and the two give the same result even where a gate
/// would be wrong.
pub(crate) struct Gate(pub(crate) &'static [&'static [&'static str]]);

impl Gate {
    pub(crate) fn admits(&self, haystack: &str) -> bool {
        self.0
            .iter()
            .all(|group| group.iter().any(|needle| haystack.contains(needle)))
    }
}

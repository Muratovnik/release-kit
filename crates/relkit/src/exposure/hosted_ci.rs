//! The public-only hosted CI check (`hosted_ci.py`).
//!
//! A private repository whose owner does not pay for hosted runners gets a red run on
//! every push: the host creates the run and then refuses to start its jobs. Under
//! `hosted_ci = "public-only"` every job of a workflow the host loads must skip itself
//! unless its event proves the repository public, so it is skipped instead of refused
//! and starts again, unchanged, once the repository is public.
//!
//! The guard has two conjuncts because neither is enough alone: a scheduled run carries
//! no repository in its event, and the host's expressions compare loosely, so a bare
//! `!github.event.repository.private` holds there. Requiring the repository object
//! first lets a job start only when its event proves the repository public.
//!
//! Workflows are read line by line, as the reference reads them, not by a YAML parser:
//! only the block layout Actions workflows use is understood, and anything else is
//! reported as unreadable, so an unfamiliar spelling can fail the check but never pass
//! it. The reading follows Python's string semantics (`text::pystr`), so a line and its
//! whitespace are what the reference sees.

use std::borrow::Cow;
use std::collections::HashSet;

use crate::config::HostedCi;
use crate::text::classes::is_space;
use crate::text::decode::decode_text;
use crate::text::paths::PurePosixPath;
use crate::text::pystr::{remove_whitespace, rstrip, splitlines, strip};
use crate::text::unicode::{casefold, lower};

pub const HOSTED_CI: &str = "hosted-ci";

/// The guard's conjuncts, without whitespace and case-folded.
const GUARD_CONJUNCTS: [&str; 2] = [
    "github.event.repository",
    "!github.event.repository.private",
];

const UNREADABLE_JOBS: &str = "jobs cannot be read as a block mapping";

/// The `hosted-ci` detail of one file, when the mode applies to it and a job of it can
/// start in a private repository: each problem, joined with `; `.
pub fn finding(relative: &str, payload: &[u8], mode: Option<HostedCi>) -> Option<String> {
    if mode != Some(HostedCi::PublicOnly) || !is_workflow(relative) {
        return None;
    }
    let problems = unguarded_jobs(&decode_text(payload));
    (!problems.is_empty()).then(|| problems.join("; "))
}

/// Whether the host would load this path as a workflow; it reads no subdirectory.
pub fn is_workflow(relative: &str) -> bool {
    let path = PurePosixPath::new(relative);
    let parts = path.parts();
    parts.len() == 3
        && parts[..2] == [".github", "workflows"]
        && matches!(&*lower(path.suffix()), ".yml" | ".yaml")
}

/// Problems that would let a job start, or be requested, in a private repository.
pub fn unguarded_jobs(text: &str) -> Vec<String> {
    let lines = splitlines(text.trim_start_matches('\u{feff}'));
    let Some(top) = lines.iter().position(|line| {
        is_content(line) && indent(line) == 0 && key(line).is_some_and(|(key, _)| key == "jobs")
    }) else {
        return Vec::new();
    };
    if key(lines[top]).is_some_and(|(_, value)| !value.is_empty()) {
        return vec![UNREADABLE_JOBS.to_owned()];
    }
    let (body, _) = block(&lines, top + 1, 0);
    let Some(first) = body.iter().find(|line| is_content(line)) else {
        return Vec::new();
    };
    let job_indent = indent(first);
    let mut problems = Vec::new();
    let mut index = 0;
    while index < body.len() {
        let line = body[index];
        index += 1;
        if !is_content(line) {
            continue;
        }
        let entry = if indent(line) == job_indent {
            key(line)
        } else {
            None
        };
        let Some((job, value)) = entry else {
            return vec![UNREADABLE_JOBS.to_owned()];
        };
        let (job_lines, end) = block(body, index, job_indent);
        index = end;
        // A job written inline, or with no properties, is not read.
        let property = job_lines.iter().find(|line| is_content(line));
        let Some(property) = property.filter(|_| value.is_empty() || is_anchor(&value)) else {
            problems.push(format!("job '{job}' cannot be read as a block mapping"));
            continue;
        };
        match condition(job_lines, indent(property)) {
            (None, true) => problems.push(format!(
                "job '{job}' takes its keys from a merge and cannot be verified"
            )),
            (Some(condition), _) if is_guarded(&condition) => {}
            _ => problems.push(format!("job '{job}' can start in a private repository")),
        }
    }
    problems
}

/// Whether a job-level `if` lets the job start only in a proven public repository.
pub fn is_guarded(condition: &str) -> bool {
    let expression = strip(condition);
    let expression = unwrapped(expression).unwrap_or(expression);
    let Some(conjuncts) = conjuncts(expression) else {
        return false;
    };
    let normalized: HashSet<String> = conjuncts
        .iter()
        .map(|item| casefold(&remove_whitespace(item)).into_owned())
        .collect();
    GUARD_CONJUNCTS
        .iter()
        .all(|conjunct| normalized.contains(*conjunct))
}

/// The expression inside `${{ ... }}` (`_WRAPPED`).
fn unwrapped(expression: &str) -> Option<&str> {
    expression.strip_prefix("${{")?.strip_suffix("}}")
}

/// The job's own `if` and whether a merge key could supply another one; a later `if`
/// replaces an earlier one.
fn condition(job: &[&str], indent_of_keys: usize) -> (Option<String>, bool) {
    let mut condition = None;
    let mut merged = false;
    let mut index = 0;
    while index < job.len() {
        let line = job[index];
        index += 1;
        if !is_content(line) || indent(line) != indent_of_keys {
            continue;
        }
        let Some((key, value)) = key(line) else {
            continue;
        };
        if key == "<<" {
            merged = true;
        }
        if key != "if" {
            continue;
        }
        let (continuation, end) = block(job, index, indent_of_keys);
        index = end;
        let mut pieces: Vec<&str> = if is_block_scalar(&value) {
            Vec::new()
        } else {
            vec![value.as_str()]
        };
        pieces.extend(
            continuation
                .iter()
                .filter(|item| is_content(item))
                .map(|item| strip(item)),
        );
        let joined = pieces
            .into_iter()
            .filter(|piece| !piece.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        condition = Some(unquote(&joined).into_owned());
    }
    (condition, merged)
}

/// The top-level operands of `&&`, or nothing when an `||` outside parentheses makes the
/// whole unprovable. A parenthesised operand that is itself a conjunction is flattened.
fn conjuncts(expression: &str) -> Option<Vec<String>> {
    let characters: Vec<char> = expression.chars().collect();
    let mut parts: Vec<String> = Vec::new();
    let mut depth = 0i64;
    let mut quoted = false;
    let mut start = 0;
    let mut index = 0;
    while index < characters.len() {
        let character = characters[index];
        let next = characters.get(index + 1).copied();
        if quoted {
            if character == '\'' {
                quoted = false;
            }
        } else if character == '\'' {
            quoted = true;
        } else if character == '(' {
            depth += 1;
        } else if character == ')' {
            depth -= 1;
        } else if depth == 0 && character == '|' && next == Some('|') {
            return None;
        } else if depth == 0 && character == '&' && next == Some('&') {
            parts.push(characters[start..index].iter().collect());
            start = index + 2;
            index += 1;
        }
        index += 1;
    }
    parts.push(characters[start..].iter().collect());
    let mut flattened = Vec::new();
    for part in parts.iter().map(|part| strip(part)) {
        let inner = part
            .strip_prefix('(')
            .and_then(|rest| rest.strip_suffix(')'))
            .filter(|inner| balanced(inner));
        match inner {
            Some(inner) => match conjuncts(inner) {
                Some(inner) => flattened.extend(inner),
                None => flattened.push(part.to_owned()),
            },
            None => flattened.push(part.to_owned()),
        }
    }
    Some(flattened)
}

fn balanced(expression: &str) -> bool {
    let mut depth = 0i64;
    for character in expression.chars() {
        match character {
            '(' => depth += 1,
            ')' => depth -= 1,
            _ => {}
        }
        if depth < 0 {
            return false;
        }
    }
    depth == 0
}

/// The lines indented deeper than `indent_of_block` from `start`, blank and comment
/// lines included, and where they end.
fn block<'l>(lines: &'l [&'l str], start: usize, indent_of_block: usize) -> (&'l [&'l str], usize) {
    let start = start.min(lines.len());
    let mut end = start;
    while end < lines.len() && (!is_content(lines[end]) || indent(lines[end]) > indent_of_block) {
        end += 1;
    }
    (&lines[start..end], end)
}

/// The leading spaces of a line; a tab does not indent.
fn indent(line: &str) -> usize {
    line.len() - line.trim_start_matches(' ').len()
}

/// Whether a line carries anything but whitespace or a comment.
fn is_content(line: &str) -> bool {
    let stripped = strip(line);
    !stripped.is_empty() && !stripped.starts_with('#')
}

/// A line's mapping key, unquoted, and its value without a trailing comment (`_KEY`):
/// a quoted key, or a bare one up to the first `:`, then whitespace before any value.
fn key(line: &str) -> Option<(String, String)> {
    let line = strip(line);
    let first = line.chars().next()?;
    let (raw_key, after_key) = match first {
        '"' | '\'' => {
            let close = 1 + line[1..].find(first)?;
            let after = line[close + 1..].trim_start_matches(is_space);
            (&line[..=close], after.strip_prefix(':')?)
        }
        '#' => return None,
        first if is_space(first) => return None,
        first => {
            let rest = &line[first.len_utf8()..];
            let colon = first.len_utf8() + rest.find([':', '#'])?;
            if line[colon..].starts_with('#') {
                return None;
            }
            (line[..colon].trim_end_matches(is_space), &line[colon + 1..])
        }
    };
    let value = if after_key.is_empty() {
        ""
    } else {
        let value = after_key.trim_start_matches(is_space);
        if value.len() == after_key.len() {
            return None;
        }
        value
    };
    Some((
        unquote(raw_key).into_owned(),
        strip_comment(value).to_owned(),
    ))
}

/// A value without a `#` comment that starts it or follows a space or tab outside
/// quotes, and without trailing whitespace.
fn strip_comment(value: &str) -> &str {
    let mut quote: Option<char> = None;
    let mut previous: Option<char> = None;
    for (index, character) in value.char_indices() {
        match quote {
            Some(open) => {
                if character == open {
                    quote = None;
                }
            }
            None if character == '\'' || character == '"' => quote = Some(character),
            None if character == '#'
                && previous.is_none_or(|before| matches!(before, ' ' | '\t')) =>
            {
                return rstrip(&value[..index]);
            }
            None => {}
        }
        previous = Some(character);
    }
    rstrip(value)
}

/// A scalar without its quotes: single quotes double an inner `'`, double quotes are
/// taken as they stand.
fn unquote(value: &str) -> Cow<'_, str> {
    let mut characters = value.chars();
    match (characters.next(), characters.next_back()) {
        (Some('\''), Some('\'')) => Cow::Owned(value[1..value.len() - 1].replace("''", "'")),
        (Some('"'), Some('"')) => Cow::Borrowed(&value[1..value.len() - 1]),
        _ => Cow::Borrowed(value),
    }
}

/// A block scalar indicator such as `|`, `>-` or `|+2` (`_BLOCK_SCALAR`).
fn is_block_scalar(value: &str) -> bool {
    let mut rest = value;
    let Some(after) = rest.strip_prefix(['|', '>']) else {
        return false;
    };
    rest = after.strip_prefix(['+', '-']).unwrap_or(after);
    rest = rest
        .strip_prefix(|character: char| character.is_ascii_digit())
        .unwrap_or(rest);
    rest.is_empty()
}

/// An anchor such as `&base` (`_ANCHOR`).
fn is_anchor(value: &str) -> bool {
    value
        .strip_prefix('&')
        .is_some_and(|name| !name.is_empty() && !name.chars().any(is_space))
}

#[cfg(test)]
mod tests;

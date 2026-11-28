//! Read the entry a changelog already carries for a version, and hold it to the
//! project's changelog profile.
//!
//! The release notes a project publishes are the entry a person wrote and committed, not
//! a fresh render of the commit log, so this reads and never generates. The entry is
//! returned as the changelog spells it, its line endings included; only the checks look
//! at a view in which comments and code are blanked, so a heading or a commit link there
//! neither starts an entry nor counts.
//!
//! Each step reproduces the reference's `release/changelog.py`, whose regular
//! expressions use Python's whitespace (`text::classes::is_space`) and Python's line
//! boundaries (`str.splitlines`); the functions below name the expression they stand for.

use std::fmt;

use crate::config::ChangelogProfile;
use crate::text::classes::{is_digit, is_space};
use crate::text::pystr::{self, is_line_boundary};
use crate::text::unicode::nfkc;

/// The selected entry breaks the profile's rules, at a one-based line of the changelog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Invalid {
    pub line: usize,
    pub message: String,
}

impl Invalid {
    fn new(line: usize, message: impl Into<String>) -> Invalid {
        Invalid {
            line,
            message: message.into(),
        }
    }
}

impl fmt::Display for Invalid {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for Invalid {}

/// A tag and a changelog heading differ by a leading `v` before a digit and nothing else.
pub fn normalize(version: &str) -> &str {
    let mut characters = version.chars();
    match (characters.next(), characters.next()) {
        (Some('v' | 'V'), Some(second)) if is_digit(second) => &version[1..],
        _ => version,
    }
}

/// Whether `version`, without a leading `v`, is a SemVer 2.0.0 version.
pub fn is_version(version: &str) -> bool {
    crate::config::is_version(version)
}

/// The entry `changelog` carries for `version`, held to `profile`; `None` when no
/// heading outside code and comments names the version.
///
/// Both profiles refuse a second entry for the version and an entry with no content;
/// `conventional-changelog` also holds the heading, its sections and each change's
/// commit link to that layout. The entry runs from its heading to the next level-two
/// heading, without the line endings at its end.
pub fn entry_for<'a>(
    changelog: &'a str,
    version: &str,
    profile: ChangelogProfile,
    first_version: Option<&str>,
) -> Result<Option<&'a str>, Invalid> {
    let version = normalize(version);
    let raw = line_starts(changelog);
    let visible = visible(changelog);
    let lines = pystr::splitlines(&visible);
    let headings: Vec<(usize, &str)> = lines
        .iter()
        .enumerate()
        .filter_map(|(index, line)| heading_label(line).map(|label| (index, label)))
        .collect();
    let mut matches = headings
        .iter()
        .filter(|(_, label)| normalize(label) == version)
        .map(|(index, _)| *index);
    let Some(start) = matches.next() else {
        return Ok(None);
    };
    if let Some(second) = matches.next() {
        return Err(Invalid::new(
            second + 1,
            format!("duplicate entry for {version}"),
        ));
    }
    let end = headings
        .iter()
        .map(|(index, _)| *index)
        .find(|index| *index > start)
        .unwrap_or(lines.len());
    if !has_content(&lines[start + 1..end]) {
        return Err(Invalid::new(
            start + 1,
            format!("empty entry for {version}"),
        ));
    }
    if profile == ChangelogProfile::ConventionalChangelog {
        conventional(
            &lines,
            start,
            end,
            version,
            first_version.unwrap_or_default(),
        )?;
    }
    // The blanked view has as many lines as the changelog unless a line boundary other
    // than a newline sits inside a comment or code; the reference slices the
    // changelog's own lines by the view's numbers all the same.
    let offset = |line: usize| raw.get(line).copied().unwrap_or(changelog.len());
    let entry = changelog
        .get(offset(start)..offset(end).max(offset(start)))
        .unwrap_or_default();
    Ok(Some(entry.trim_end_matches(['\r', '\n'])))
}

/// Whether any level-two heading outside code and comments names `version`.
pub fn has_entry(changelog: &str, version: &str) -> bool {
    let version = normalize(version);
    pystr::splitlines(&visible(changelog))
        .into_iter()
        .any(|line| heading_label(line).map(normalize) == Some(version))
}

/// The zero-based line of the first heading outside code and comments that names a
/// version; `Unreleased` names none.
pub fn first_entry_line(changelog: &str) -> Option<usize> {
    pystr::splitlines(&visible(changelog))
        .into_iter()
        .position(|line| heading_label(line).is_some_and(|label| is_version(normalize(label))))
}

/// Where each line of `text` starts, as `str.splitlines(keepends=True)` cuts it.
pub(crate) fn line_starts(text: &str) -> Vec<usize> {
    let mut starts = Vec::new();
    let mut start = 0;
    let mut characters = text.char_indices().peekable();
    while let Some((index, character)) = characters.next() {
        if !is_line_boundary(character) {
            continue;
        }
        starts.push(start);
        start = index + character.len_utf8();
        if character == '\r' && characters.peek().is_some_and(|&(_, next)| next == '\n') {
            characters.next();
            start += 1;
        }
    }
    if start < text.len() {
        starts.push(start);
    }
    starts
}

/// What a token of the blanking scan found at one position.
enum Token {
    /// A fence of `length` `marker` characters opening a code block; its line ends at `end`.
    Fence {
        marker: u8,
        length: usize,
        end: usize,
    },
    /// An indented code line, up to `end`.
    Indented { end: usize },
    /// `<!--`.
    Comment,
    /// A run of `length` backticks that may open a code span.
    Ticks { length: usize },
}

/// `text` with comments and code blanked: every character of them but `\r` and `\n`
/// becomes a space, so the lines stay where they were (`changelog._visible_lines`).
///
/// The scan takes the tokens in order, so a comment marker inside code, or backticks
/// inside a comment, cannot hide what follows. A code span may wrap within a paragraph
/// but cannot consume a blank line, a heading or a fence.
fn visible(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut result = String::with_capacity(text.len());
    let mut position = 0;
    while let Some((start, token)) = next_token(bytes, position) {
        result.push_str(&text[position..start]);
        let end = match token {
            Token::Fence {
                marker,
                length,
                end,
            } => closing_fence(bytes, end, marker, length).unwrap_or(bytes.len()),
            Token::Indented { end } => end,
            Token::Comment => match text[start + 4..].find("-->") {
                Some(found) => start + 4 + found + 3,
                None => bytes.len(),
            },
            Token::Ticks { length } => {
                let opened = start + length;
                let limit = span_boundary(bytes, opened).unwrap_or(bytes.len());
                match closing_ticks(bytes, opened, limit, length) {
                    Some(end) => end,
                    None => {
                        // An unclosed run is text; the scan goes on after it.
                        result.push_str(&text[start..opened]);
                        position = opened;
                        continue;
                    }
                }
            }
        };
        result.extend(text[start..end].chars().map(|character| match character {
            '\r' | '\n' => character,
            _ => ' ',
        }));
        position = end;
    }
    result.push_str(&text[position..]);
    result
}

fn at_line_start(bytes: &[u8], position: usize) -> bool {
    position == 0 || bytes[position - 1] == b'\n'
}

/// The end of the line that `position` is on: the first `\r` or `\n`, or the text's end.
fn line_end(bytes: &[u8], position: usize) -> usize {
    bytes[position..]
        .iter()
        .position(|byte| matches!(byte, b'\r' | b'\n'))
        .map_or(bytes.len(), |found| position + found)
}

/// How many `byte`s run from `position`, up to `limit`.
fn run(bytes: &[u8], position: usize, limit: usize, byte: u8) -> usize {
    bytes[position..limit]
        .iter()
        .take_while(|&&found| found == byte)
        .count()
}

/// Past up to three spaces at `position`.
fn indent(bytes: &[u8], position: usize) -> usize {
    position + run(bytes, position, bytes.len().min(position + 3), b' ')
}

/// The first token at or after `position`, and where it starts: the leftmost match of
/// ``^ {0,3}(`{3,}|~{3,})[^\r\n]*|^(?: {4}|\t)[^\r\n]*|<!--|(?<!`)`+(?!`)``, its
/// alternatives tried in that order.
fn next_token(bytes: &[u8], position: usize) -> Option<(usize, Token)> {
    (position..bytes.len()).find_map(|at| token_at(bytes, at).map(|token| (at, token)))
}

fn token_at(bytes: &[u8], at: usize) -> Option<Token> {
    if at_line_start(bytes, at) {
        let marker_at = indent(bytes, at);
        if let Some(&marker @ (b'`' | b'~')) = bytes.get(marker_at) {
            let length = run(bytes, marker_at, bytes.len(), marker);
            if length >= 3 {
                return Some(Token::Fence {
                    marker,
                    length,
                    end: line_end(bytes, marker_at),
                });
            }
        }
        if bytes[at..].starts_with(b"    ") || bytes[at] == b'\t' {
            return Some(Token::Indented {
                end: line_end(bytes, at),
            });
        }
    }
    if bytes[at..].starts_with(b"<!--") {
        return Some(Token::Comment);
    }
    if bytes[at] == b'`' && (at == 0 || bytes[at - 1] != b'`') {
        return Some(Token::Ticks {
            length: run(bytes, at, bytes.len(), b'`'),
        });
    }
    None
}

/// The end of the fence that closes one of `length` `marker`s opened before `from`:
/// ``^ {0,3}<marker>{length,}[ \t]*\r?$``, the end before the closing line's `\n`.
fn closing_fence(bytes: &[u8], from: usize, marker: u8, length: usize) -> Option<usize> {
    (from..bytes.len())
        .filter(|&at| at_line_start(bytes, at))
        .find_map(|at| {
            let marker_at = indent(bytes, at);
            let count = run(bytes, marker_at, bytes.len(), marker);
            if count < length {
                return None;
            }
            let mut end = marker_at + count;
            end += bytes[end..]
                .iter()
                .take_while(|byte| matches!(byte, b' ' | b'\t'))
                .count();
            if bytes.get(end) == Some(&b'\r') {
                end += 1;
            }
            matches!(bytes.get(end), None | Some(b'\n')).then_some(end)
        })
}

/// Where a code span opened before `from` must close by: the first blank line
/// (`\r?\n[ \t]*\r?\n`) or a line opening a heading or a fence
/// (``^ {0,3}(?:#{1,6}[ \t]|`{3,}|~{3,})``).
fn span_boundary(bytes: &[u8], from: usize) -> Option<usize> {
    (from..bytes.len()).find(|&at| blank_line_at(bytes, at) || block_start_at(bytes, at))
}

fn blank_line_at(bytes: &[u8], at: usize) -> bool {
    let Some(mut next) = newline_at(bytes, at) else {
        return false;
    };
    next += bytes[next..]
        .iter()
        .take_while(|byte| matches!(byte, b' ' | b'\t'))
        .count();
    newline_at(bytes, next).is_some()
}

/// Past a `\r?\n` at `at`.
fn newline_at(bytes: &[u8], at: usize) -> Option<usize> {
    match bytes.get(at..) {
        Some([b'\r', b'\n', ..]) => Some(at + 2),
        Some([b'\n', ..]) => Some(at + 1),
        _ => None,
    }
}

fn block_start_at(bytes: &[u8], at: usize) -> bool {
    if !at_line_start(bytes, at) {
        return false;
    }
    let marker_at = indent(bytes, at);
    match bytes.get(marker_at) {
        Some(b'#') => {
            let hashes = run(bytes, marker_at, bytes.len(), b'#');
            hashes <= 6 && matches!(bytes.get(marker_at + hashes), Some(b' ' | b'\t'))
        }
        Some(&marker @ (b'`' | b'~')) => run(bytes, marker_at, bytes.len(), marker) >= 3,
        _ => false,
    }
}

/// The end of a run of exactly `length` backticks in `from..limit` that closes a code
/// span: ``(?<!`)`{length}(?!`)`` searched with `limit` as the end of the text.
fn closing_ticks(bytes: &[u8], from: usize, limit: usize, length: usize) -> Option<usize> {
    let mut at = from;
    while at < limit {
        if bytes[at] != b'`' {
            at += 1;
            continue;
        }
        let count = run(bytes, at, limit, b'`');
        if bytes[at - 1] != b'`' && count == length {
            return Some(at + length);
        }
        at += count;
    }
    None
}

/// The version a level-two heading names: `^ {0,3}##[ \t]+(?:\[([^\]]+)\]|([^\s]+))`.
pub(crate) fn heading_label(line: &str) -> Option<&str> {
    let after = line.get(indent(line.as_bytes(), 0)..)?.strip_prefix("##")?;
    let label = after.trim_start_matches([' ', '\t']);
    if label.len() == after.len() {
        return None;
    }
    if let Some(bracketed) = label.strip_prefix('[')
        && let Some(close) = bracketed.find(']')
        && close > 0
    {
        return Some(&bracketed[..close]);
    }
    let word = label.find(is_space).map_or(label, |end| &label[..end]);
    (!word.is_empty()).then_some(word)
}

/// Whether any line says something: not blank, and not only a heading marker, an empty
/// bullet, a rule or a link reference definition
/// (`^\s*(?:#{1,6}(?:\s|$)|[-*+]\s*$|[-*_]{3,}\s*$|\[[^]]+\]:)`).
fn has_content(lines: &[&str]) -> bool {
    lines.iter().any(|line| {
        let text = pystr::lstrip(line);
        if text.is_empty() {
            return false;
        }
        let blank_after = |rest: &str| rest.chars().all(is_space);
        let hashes = text.len() - text.trim_start_matches('#').len();
        let heading_marker =
            (1..=6).contains(&hashes) && text[hashes..].chars().next().is_none_or(is_space);
        let empty_bullet = text.starts_with(['-', '*', '+']) && blank_after(&text[1..]);
        let rule_length = text.len() - text.trim_start_matches(['-', '*', '_']).len();
        let rule = rule_length >= 3 && blank_after(&text[rule_length..]);
        let reference = text.strip_prefix('[').is_some_and(|rest| {
            rest.find(']')
                .is_some_and(|close| close > 0 && rest[close + 1..].starts_with(':'))
        });
        !(heading_marker || empty_bullet || rule || reference)
    })
}

/// What a `conventional-changelog` section heading means.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Section {
    Highlights,
    Features,
    Fixes,
    Performance,
    Reverts,
    Breaking,
}

impl Section {
    fn named(title: &str) -> Option<Section> {
        Some(match title {
            "Highlights" => Section::Highlights,
            "Features" => Section::Features,
            "Bug Fixes" => Section::Fixes,
            "Performance Improvements" => Section::Performance,
            "Reverts" => Section::Reverts,
            "BREAKING CHANGES" | "Breaking Changes" => Section::Breaking,
            _ => return None,
        })
    }

    /// A section of prose: its content needs no change bullets and no commit links.
    fn editorial(self) -> bool {
        matches!(self, Section::Highlights | Section::Breaking)
    }
}

/// The parts of `## [SemVer](compare URL) (YYYY-MM-DD)`, written
/// `^## \[([^\]]+)\](?:\(([^\s)]+)\))? \(([0-9]{4}-[0-9]{2}-[0-9]{2})\)[ \t]*$`.
fn conventional_heading(line: &str) -> Option<(&str, Option<&str>, &str)> {
    let rest = line.strip_prefix("## [")?;
    let close = rest.find(']').filter(|&close| close > 0)?;
    let label = &rest[..close];
    let mut rest = &rest[close + 1..];
    let mut url = None;
    if let Some(link) = rest.strip_prefix('(') {
        let length = link
            .find(|character: char| is_space(character) || character == ')')
            .unwrap_or(link.len());
        if length == 0 || !link[length..].starts_with(')') {
            return None;
        }
        url = Some(&link[..length]);
        rest = &link[length + 1..];
    }
    let rest = rest.strip_prefix(" (")?;
    let date = rest.get(..10)?;
    let shape = date.bytes().enumerate().all(|(index, byte)| match index {
        4 | 7 => byte == b'-',
        _ => byte.is_ascii_digit(),
    });
    let tail = rest[10..].strip_prefix(')')?;
    (shape && tail.bytes().all(|byte| matches!(byte, b' ' | b'\t'))).then_some((label, url, date))
}

/// Whether `date`, `YYYY-MM-DD` in ASCII digits, names a day of the proleptic
/// Gregorian calendar from year 1 to 9999, as `date.fromisoformat` requires.
fn is_date(date: &str) -> bool {
    let number = |range: std::ops::Range<usize>| date[range].parse::<u32>().unwrap_or(0);
    let (year, month, day) = (number(0..4), number(5..7), number(8..10));
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => 0,
    };
    year >= 1 && (1..=days).contains(&day)
}

/// The SemVer core of a version, `MAJOR.MINOR.PATCH` as written: two valid versions
/// share a core exactly when these strings are equal, as no part has a leading zero.
fn core(version: &str) -> &str {
    let version = normalize(version);
    version
        .find(['-', '+'])
        .map_or(version, |end| &version[..end])
}

fn validate_heading(
    heading: &str,
    version: &str,
    first_version: &str,
    line: usize,
) -> Result<(), Invalid> {
    let Some((_, url, date)) =
        conventional_heading(heading).filter(|(label, _, _)| is_version(label))
    else {
        return Err(Invalid::new(
            line,
            "expected ## [SemVer](compare URL) (YYYY-MM-DD)",
        ));
    };
    if !is_date(date) {
        return Err(Invalid::new(
            line,
            "release date must be a valid YYYY-MM-DD date",
        ));
    }
    let path = url_path(url.unwrap_or_default());
    if let Some((previous, target)) = comparison(&path) {
        if is_version(previous) && normalize(previous) != version && normalize(target) == version {
            return Ok(());
        }
        return Err(Invalid::new(
            line,
            "compare link must join a different previous version to this version",
        ));
    }
    if is_version(first_version) && core(first_version) == core(version) {
        let tag = last_segment_after(&path, "/releases/tag/");
        if url.is_none() || tag.is_some_and(|tag| normalize(tag) == version) {
            return Ok(());
        }
        return Err(Invalid::new(
            line,
            "first release link must name this version's releases/tag URL",
        ));
    }
    Err(Invalid::new(
        line,
        "a compare link is required unless this is the declared first_version",
    ))
}

/// The last segment of `path` when the segments before it end with `prefix`, itself
/// ending in `/`: what `re.search(prefix + "([^/]+)$", path)` captures. A final `\n` the
/// segment carries stays in it, as the greedy group takes it.
fn last_segment_after<'a>(path: &'a str, prefix: &str) -> Option<&'a str> {
    let slash = path.rfind('/')?;
    let segment = &path[slash + 1..];
    (path[..=slash].ends_with(prefix) && !segment.is_empty()).then_some(segment)
}

/// The two versions of a `/compare/A...B` link path: `/compare/([^/]+)\.\.\.([^/]+)$`,
/// the first part as long as it can be.
fn comparison(path: &str) -> Option<(&str, &str)> {
    let segment = last_segment_after(path, "/compare/")?;
    segment
        .char_indices()
        .rev()
        .filter(|&(index, _)| index > 0)
        .find(|&(index, _)| segment[index..].starts_with("...") && segment.len() > index + 3)
        .map(|(index, _)| (&segment[..index], &segment[index + 3..]))
}

/// The commit hash a link path names: `/commit/([0-9a-fA-F]{7,64})$`, where `$` also
/// matches before a final `\n`.
fn commit_hash(path: &str) -> Option<&str> {
    let segment = last_segment_after(path, "/commit/")?;
    let hash = segment.strip_suffix('\n').unwrap_or(segment);
    ((7..=64).contains(&hash.len()) && hash.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .then_some(hash)
}

/// Whether `text` holds a visible commit link whose label is a prefix of the commit it
/// links to.
fn has_commit_link(text: &str) -> bool {
    commit_links(text).into_iter().any(|(label, url)| {
        let label = label.to_ascii_lowercase();
        commit_hash(&url_path(url))
            .is_some_and(|hash| hash.to_ascii_lowercase().starts_with(&label))
    })
}

/// The label and URL of each commit link in `text`:
/// `(?<![!\\])\[([0-9a-fA-F]{7,64})\]\((https?://[^\s)]+)\)`, matched left to right
/// without overlap.
pub(crate) fn commit_links(text: &str) -> Vec<(&str, &str)> {
    let mut links = Vec::new();
    let mut at = 0;
    while let Some(found) = text[at..].find('[') {
        let open = at + found;
        match commit_link_at(text, open) {
            Some((label, url, end)) => {
                links.push((label, url));
                at = end;
            }
            None => at = open + 1,
        }
    }
    links
}

/// The lines of `text` with comments and code blanked (`changelog._visible_lines`).
pub(crate) fn visible_lines(text: &str) -> Vec<String> {
    pystr::splitlines(&visible(text))
        .into_iter()
        .map(str::to_owned)
        .collect()
}

/// Whether a `### ` section of this title is prose, whose lines need no commit links.
pub(crate) fn is_editorial(title: &str) -> bool {
    Section::named(title).is_some_and(Section::editorial)
}

/// The label, the URL and the end of a commit link opening at `open`, a `[`.
fn commit_link_at(text: &str, open: usize) -> Option<(&str, &str, usize)> {
    if open > 0 && matches!(text.as_bytes()[open - 1], b'!' | b'\\') {
        return None;
    }
    let rest = &text[open + 1..];
    let length = rest.bytes().take_while(u8::is_ascii_hexdigit).count();
    if !(7..=64).contains(&length) {
        return None;
    }
    let link = rest[length..].strip_prefix("](")?;
    let after_scheme = link
        .strip_prefix("https://")
        .or_else(|| link.strip_prefix("http://"))?;
    let scheme = link.len() - after_scheme.len();
    let url_length = scheme
        + after_scheme
            .find(|character: char| is_space(character) || character == ')')
            .unwrap_or(after_scheme.len());
    if url_length == scheme || !link[url_length..].starts_with(')') {
        return None;
    }
    let end = open + 1 + length + 2 + url_length + 1;
    Some((&rest[..length], &link[..url_length], end))
}

/// The decoded path of an `http` or `https` URL with a host, no query and no fragment,
/// else nothing (`changelog._url_path`): what `urlsplit` and `unquote` give.
fn url_path(url: &str) -> String {
    split_url(url)
        .filter(|parts| {
            matches!(parts.scheme.as_str(), "http" | "https")
                && has_hostname(&parts.netloc)
                && parts.query.is_empty()
                && parts.fragment.is_empty()
        })
        .map(|parts| unquote(&parts.path))
        .unwrap_or_default()
}

pub(crate) struct UrlParts {
    pub(crate) scheme: String,
    pub(crate) netloc: String,
    pub(crate) path: String,
    pub(crate) query: String,
    pub(crate) fragment: String,
}

/// `urllib.parse.urlsplit(url)`; `None` where it raises `ValueError`.
pub(crate) fn split_url(url: &str) -> Option<UrlParts> {
    let url: String = url
        .trim_start_matches(|character: char| character <= ' ')
        .chars()
        .filter(|character| !matches!(character, '\t' | '\r' | '\n'))
        .collect();
    let mut scheme = String::new();
    let mut rest = url.as_str();
    if let Some(colon) = url.find(':')
        && colon > 0
        && url.as_bytes()[0].is_ascii_alphabetic()
        && url[..colon]
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'-' | b'.'))
    {
        scheme = url[..colon].to_ascii_lowercase();
        rest = &url[colon + 1..];
    }
    let mut netloc = "";
    if let Some(after) = rest.strip_prefix("//") {
        let end = after.find(['/', '?', '#']).unwrap_or(after.len());
        netloc = &after[..end];
        rest = &after[end..];
        let (open, close) = (netloc.contains('['), netloc.contains(']'));
        if open != close {
            return None;
        }
        if open && !bracketed_netloc_is_valid(netloc) {
            return None;
        }
    }
    let (rest, fragment) = rest.split_once('#').unwrap_or((rest, ""));
    let (path, query) = rest.split_once('?').unwrap_or((rest, ""));
    if !netloc.is_ascii() {
        let stripped: String = netloc
            .chars()
            .filter(|character| !matches!(character, '@' | ':' | '#' | '?'))
            .collect();
        let normalized = nfkc(&stripped);
        if normalized != stripped && normalized.contains(['/', '?', '#', '@', ':']) {
            return None;
        }
    }
    Some(UrlParts {
        scheme,
        netloc: netloc.to_owned(),
        path: path.to_owned(),
        query: query.to_owned(),
        fragment: fragment.to_owned(),
    })
}

/// `urllib.parse._check_bracketed_netloc`: a bracketed host is an IPv6 address or an
/// `IPvFuture` one, with nothing before its bracket and only a port after it.
fn bracketed_netloc_is_valid(netloc: &str) -> bool {
    let host_and_port = netloc.rsplit_once('@').map_or(netloc, |(_, host)| host);
    let hostname = match host_and_port.split_once('[') {
        Some((before, bracketed)) => {
            if !before.is_empty() {
                return false;
            }
            let (hostname, port) = bracketed.split_once(']').unwrap_or((bracketed, ""));
            if !port.is_empty() && !port.starts_with(':') {
                return false;
            }
            hostname
        }
        None => host_and_port
            .split_once(':')
            .map_or(host_and_port, |(host, _)| host),
    };
    if let Some(future) = hostname.strip_prefix(['v', 'V']) {
        // `\A[vV][a-fA-F0-9]+\..+\z`
        let digits = future.bytes().take_while(u8::is_ascii_hexdigit).count();
        let tail = &future[digits..];
        return digits > 0
            && tail
                .strip_prefix('.')
                .is_some_and(|rest| !rest.is_empty() && !rest.contains('\n'));
    }
    // `ipaddress.ip_address`: an IPv4 address is refused in brackets.
    let (address, zone) = match hostname.split_once('%') {
        Some((address, zone)) => (address, Some(zone)),
        None => (hostname, None),
    };
    if hostname.parse::<std::net::Ipv4Addr>().is_ok() {
        return false;
    }
    zone.is_none_or(|zone| !zone.is_empty() && !zone.contains('%'))
        && address.parse::<std::net::Ipv6Addr>().is_ok()
}

/// Whether a `netloc` names a host, as `SplitResult.hostname` is not empty.
fn has_hostname(netloc: &str) -> bool {
    let host_info = netloc.rsplit_once('@').map_or(netloc, |(_, host)| host);
    let hostname = match host_info.split_once('[') {
        Some((_, bracketed)) => bracketed
            .split_once(']')
            .map_or(bracketed, |(host, _)| host),
        None => host_info
            .split_once(':')
            .map_or(host_info, |(host, _)| host),
    };
    !hostname.is_empty()
}

/// `urllib.parse.unquote`: each run of ASCII has its `%XX` escapes decoded as UTF-8, an
/// invalid sequence replaced; other characters stay as they are.
pub(crate) fn unquote(text: &str) -> String {
    if !text.contains('%') {
        return text.to_owned();
    }
    let mut result = String::with_capacity(text.len());
    let mut rest = text;
    while !rest.is_empty() {
        let ascii = rest.bytes().take_while(u8::is_ascii).count();
        let (run, after) = rest.split_at(ascii);
        let bytes = run.as_bytes();
        let mut decoded = Vec::with_capacity(bytes.len());
        let mut index = 0;
        while index < bytes.len() {
            let escape = (bytes[index] == b'%')
                .then(|| bytes.get(index + 1..index + 3))
                .flatten()
                .filter(|pair| pair.iter().all(u8::is_ascii_hexdigit));
            match escape {
                Some(pair) => {
                    let pair = std::str::from_utf8(pair).expect("ASCII hex digits");
                    decoded.push(u8::from_str_radix(pair, 16).expect("two hex digits"));
                    index += 3;
                }
                None => {
                    decoded.push(bytes[index]);
                    index += 1;
                }
            }
        }
        result.push_str(&String::from_utf8_lossy(&decoded));
        let other = after
            .find(|character: char| character.is_ascii())
            .unwrap_or(after.len());
        result.push_str(&after[..other]);
        rest = &after[other..];
    }
    result
}

/// The section heading a line opens: `### (.+?)\s*`, the title without the whitespace
/// after it.
fn section_title(line: &str) -> Option<&str> {
    let rest = line.strip_prefix("### ")?;
    let first = rest.chars().next()?;
    let title = pystr::rstrip(rest);
    Some(if title.is_empty() {
        &rest[..first.len_utf8()]
    } else {
        title
    })
}

/// `^[-*+]\s+`: a top-level change bullet.
fn is_bullet(line: &str) -> bool {
    let mut characters = line.chars();
    matches!(characters.next(), Some('-' | '*' | '+')) && characters.next().is_some_and(is_space)
}

/// `^\s+[-*+]\s+`: a nested bullet.
fn is_nested_bullet(line: &str) -> bool {
    let rest = pystr::lstrip(line);
    rest.len() < line.len() && is_bullet(rest)
}

/// The `conventional-changelog` layout of the entry in `lines[start..end]`
/// (`changelog._validate_conventional`).
fn conventional(
    lines: &[&str],
    start: usize,
    end: usize,
    version: &str,
    first_version: &str,
) -> Result<(), Invalid> {
    validate_heading(lines[start], version, first_version, start + 1)?;
    let mut checker = Sections::default();
    for (index, &line) in lines.iter().enumerate().take(end).skip(start + 1) {
        if pystr::strip(line).is_empty() {
            continue;
        }
        let number = index + 1;
        if let Some(title) = section_title(line) {
            checker.finish_section()?;
            let Some(kind) = Section::named(title) else {
                return Err(Invalid::new(
                    number,
                    format!("unsupported conventional-changelog section: {title}"),
                ));
            };
            checker.open(title, kind, number);
            continue;
        }
        let Some((_, kind, _)) = checker.section else {
            return Err(Invalid::new(
                number,
                "release content must be under a supported ### section",
            ));
        };
        checker.content.push(line);
        if kind.editorial() {
            continue;
        }
        if is_bullet(line) {
            checker.finish_bullet()?;
            checker.bullet = Some((number, line));
            checker.nested_detail = false;
        } else if is_nested_bullet(line) {
            // A nested detail is not provenance for its parent change.
            checker.nested_detail = true;
        } else if checker.nested_detail {
            continue;
        } else if checker.bullet.is_none() || pystr::lstrip(line).starts_with('#') {
            return Err(Invalid::new(
                number,
                "ordinary sections require top-level change bullets",
            ));
        }
    }
    checker.finish_section()?;
    if checker.section.is_none() {
        return Err(Invalid::new(
            start + 1,
            "release needs a supported ### section",
        ));
    }
    Ok(())
}

/// The section and the change bullet a `conventional-changelog` entry is in.
#[derive(Default)]
struct Sections<'a> {
    /// The title, meaning and line of the current section.
    section: Option<(&'a str, Section, usize)>,
    content: Vec<&'a str>,
    /// The line number and text of the current change's top-level bullet line.
    bullet: Option<(usize, &'a str)>,
    nested_detail: bool,
}

impl<'a> Sections<'a> {
    fn open(&mut self, title: &'a str, kind: Section, line: usize) {
        *self = Sections {
            section: Some((title, kind, line)),
            ..Sections::default()
        };
    }

    fn finish_bullet(&self) -> Result<(), Invalid> {
        match self.bullet {
            Some((line, text)) if !has_commit_link(text) => Err(Invalid::new(
                line,
                "ordinary change needs a commit link with a matching hash label on its \
                 top-level bullet line",
            )),
            _ => Ok(()),
        }
    }

    fn finish_section(&self) -> Result<(), Invalid> {
        self.finish_bullet()?;
        let Some((title, kind, line)) = self.section else {
            return Ok(());
        };
        if !has_content(&self.content) {
            return Err(Invalid::new(line, format!("empty section: {title}")));
        }
        if !kind.editorial() && self.bullet.is_none() {
            return Err(Invalid::new(
                line,
                "ordinary sections require top-level change bullets",
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;

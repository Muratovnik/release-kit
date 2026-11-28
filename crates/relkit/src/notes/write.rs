//! `relkit notes VERSION --draft --write`: the validated draft composed into the
//! changelog, for a person to review and commit. It authorizes nothing: publication
//! reads only what was committed.

use crate::changelog::{first_entry_line, line_starts};
use crate::text::pystr;

/// `changelog` with `entry` inserted before its first version entry, in the changelog's
/// newline style: CRLF when the changelog has any, else LF.
///
/// The title, its prose and any `Unreleased` section stay above the entry, with one blank
/// line between them and it; without a version entry it goes at the end. Nothing else in
/// the file is touched.
pub fn compose(changelog: &str, entry: &str) -> String {
    let newline = if changelog.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let unified = entry.replace("\r\n", "\n");
    let mut block = unified
        .trim_end_matches('\n')
        .split('\n')
        .collect::<Vec<_>>()
        .join(newline);
    block.push_str(newline);
    let (head, tail) = match first_entry_line(changelog) {
        None => (changelog, ""),
        Some(index) => {
            let at = line_starts(changelog)
                .get(index)
                .copied()
                .unwrap_or(changelog.len());
            changelog.split_at(at)
        }
    };
    let mut composed = head.to_owned();
    if !composed.is_empty() && !composed.ends_with(['\n', '\r']) {
        composed.push_str(newline);
    }
    if !pystr::strip(&composed).is_empty() && !composed.ends_with(&newline.repeat(2)) {
        composed.push_str(newline);
    }
    composed.push_str(&block);
    if !tail.is_empty() {
        composed.push_str(newline);
        composed.push_str(tail);
    }
    composed
}

#[cfg(test)]
mod tests;

//! The parts of a release plan that a saved plan is checked against: the notes the
//! committed changelog gives for the version (`coordinator.notes_for`).

use std::collections::HashSet;

use serde_json::Value;

use super::repo::Repo;
use super::saved::Changelog;
use super::{Result, refused};
use crate::changelog::{self, commit_links, is_editorial, split_url, unquote, visible_lines};
use crate::config::{Publisher, Release};
use crate::text::classes::is_space;
use crate::text::pystr;

/// The validated entry for `version`, released at `sha` after `previous`: the entry the
/// changelog committed at `sha` carries, held to `profile`, its compare link naming the
/// release boundary and each change's commit link a commit this release adds. Line
/// endings become LF and the entry ends without one.
pub fn notes_for(
    repo: &Repo,
    policy: &Changelog,
    release: &Release,
    version: &str,
    tag: &str,
    sha: &str,
    previous: Option<&Value>,
) -> Result<String> {
    let text = repo.source(sha, &release.changelog)?;
    let entry = changelog::entry_for(
        &text,
        version,
        policy.profile,
        policy.first_version.as_deref(),
    )
    .map_err(|error| refused(error.message))?
    .ok_or_else(|| refused(format!("no changelog entry for {version}")))?;
    let lines = visible_lines(entry);
    let previous_tag = previous
        .and_then(|value| value.get("tag"))
        .and_then(Value::as_str);
    let previous_sha = previous
        .and_then(|value| value.get("sha"))
        .and_then(Value::as_str);
    let base = format!("https://github.com/{}", release.repository);
    let expected = match previous_tag {
        Some(previous) => format!("{base}/compare/{previous}...{tag}"),
        None => format!("{base}/releases/tag/{tag}"),
    };
    let urls = heading_urls(lines.first().map(String::as_str).unwrap_or_default());
    let portable = release.publisher == Publisher::Directory;
    if portable
        && let Some(previous) = previous_tag
        && !urls.is_empty()
        && !urls
            .iter()
            .all(|url| url.ends_with(&format!("/{previous}...{tag}")))
    {
        return Err(refused(
            "changelog comparison must use the published version boundary",
        ));
    }
    if !portable && previous_tag.is_some() && urls != [expected.as_str()] {
        return Err(refused(format!(
            "changelog heading must compare the actual Git boundary: {expected}"
        )));
    }
    if !portable && previous_tag.is_none() && !urls.is_empty() && urls != [expected.as_str()] {
        return Err(refused(
            "first release heading points to the wrong tag/repository",
        ));
    }
    let mut section = String::new();
    let mut included: Option<HashSet<String>> = None;
    for line in lines.iter().skip(1) {
        if let Some(title) = line.strip_prefix("### ") {
            section = pystr::strip(title).to_owned();
        }
        if is_editorial(&section) {
            continue;
        }
        for (label, url) in commit_links(line) {
            let target = linked_commit(url, release, portable).ok_or_else(|| {
                refused("changelog commit link must belong to the configured repository")
            })?;
            let commit = repo.git(&["rev-parse", "--verify", &format!("{target}^{{commit}}")])?;
            if !commit.starts_with(&label.to_ascii_lowercase()) {
                return Err(refused("changelog references a commit outside the release"));
            }
            if included.is_none()
                && let Some(previous) = previous_sha
            {
                // One walk decides every link in the entry.
                let listed = repo.git(&["rev-list", sha, "--not", previous])?;
                included = Some(
                    pystr::split_whitespace(&listed)
                        .into_iter()
                        .map(str::to_owned)
                        .collect(),
                );
            }
            if !included
                .as_ref()
                .is_some_and(|included| included.contains(&commit))
            {
                if !repo.ancestor(&commit, sha)? {
                    return Err(refused("changelog references a commit outside the release"));
                }
                if let Some(previous) = previous_sha
                    && repo.ancestor(&commit, previous)?
                {
                    return Err(refused(
                        "changelog change was already included in the previous release",
                    ));
                }
            }
        }
    }
    Ok(entry
        .replace("\r\n", "\n")
        .trim_end_matches('\n')
        .to_owned())
}

/// The URLs of `](http…)` links on a heading line: `\]\((https?://[^\s)]+)\)`, left to
/// right without overlap.
fn heading_urls(line: &str) -> Vec<&str> {
    let mut urls = Vec::new();
    let mut at = 0;
    while let Some(found) = line[at..].find("](") {
        let start = at + found + 2;
        let rest = &line[start..];
        let scheme = ["https://", "http://"]
            .iter()
            .find(|scheme| rest.starts_with(**scheme))
            .map_or(0, |scheme| scheme.len());
        let length = rest[scheme..]
            .find(|character: char| is_space(character) || character == ')')
            .unwrap_or(rest.len() - scheme);
        if scheme > 0 && length > 0 && rest[scheme + length..].starts_with(')') {
            urls.push(&rest[..scheme + length]);
            at = start + scheme + length + 1;
        } else {
            at = at + found + 1;
        }
    }
    urls
}

/// The commit hash a change's link names, when it is an `https` link without query or
/// fragment to a commit of the configured repository on github.com, or to any commit
/// path for a directory release.
fn linked_commit(url: &str, release: &Release, portable: bool) -> Option<String> {
    let parts = split_url(url)?;
    let path = unquote(&parts.path);
    if parts.scheme != "https"
        || (!portable && parts.netloc != "github.com")
        || !parts.query.is_empty()
        || !parts.fragment.is_empty()
    {
        return None;
    }
    let is_hash = |text: &str| {
        (7..=64).contains(&text.len()) && text.bytes().all(|byte| byte.is_ascii_hexdigit())
    };
    let hash = if portable {
        // `/commit/([a-fA-F0-9]{7,64})$`: `$` also matches before a final newline.
        let path = path.strip_suffix('\n').unwrap_or(&path);
        let (before, hash) = path.rsplit_once('/')?;
        before.ends_with("/commit").then_some(hash)?
    } else {
        path.strip_prefix(&format!("/{}/commit/", release.repository))?
    };
    is_hash(hash).then(|| hash.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn heading_urls_are_the_links_of_the_heading() {
        assert_eq!(
            heading_urls("## [1.1.0](https://github.com/o/r/compare/v1.0.0...v1.1.0) (2026-01-01)"),
            ["https://github.com/o/r/compare/v1.0.0...v1.1.0"]
        );
        assert_eq!(
            heading_urls("## [a](http://x) [b](ftp://y) [c](https://z w)"),
            ["http://x"]
        );
        assert!(heading_urls("## [1.0.0] - 2026-01-01").is_empty());
    }
}

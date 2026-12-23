//! Archives in the tree and their members (`audit._archive_details`).
//!
//! A ZIP archive, whatever its suffix, is opened and each member judged by the checks
//! of the file that holds it: its path and text rules, the checks of its bytes (content
//! kept outside the tree or in a form the audit cannot read, PNG metadata when the
//! policy forbids it) and the archives nested in it, down to `MAX_DEPTH` archives below
//! the file. What a member carries is reported on the file, naming the member. A member
//! whose name or link target leaves the archive is an `archive-path` finding. What
//! cannot be inspected within the budgets, and an archive that cannot be read, is an
//! `archive-limit` finding: the scan does not pass what it did not read.
//!
//! The members are read in order, one at a time, so an archive holds at most one
//! member's content in memory beside its own bytes; the budgets bound that content.

mod zipfile;

pub use zipfile::is_zipfile;

use super::ARCHIVE_LIMIT;
use super::payload::{Checks, byte_details};
use crate::rules::{
    Findings, PROVIDER_SURFACE, PathOptions, TextOptions, is_owner_policy_path, kinds_in_path,
    provider_surface_finding, text_findings,
};
use crate::text::decode::{Decoded, decode};
use crate::text::paths::{PurePosixPath, archive_symlink_escapes, normpath, unsafe_archive_path};
use crate::text::unicode::lower;

pub const ARCHIVE_PATH: &str = "archive-path";

/// The suffixes of ZIP-family containers: a file carrying one must be a readable ZIP
/// archive. A ZIP archive under any other name is recognised by its content.
const ARCHIVE_SUFFIXES: [&str; 17] = [
    ".aab", ".apk", ".docx", ".epub", ".jar", ".nupkg", ".odf", ".odp", ".ods", ".odt", ".pptx",
    ".pyz", ".vsix", ".whl", ".xlsx", ".xpi", ".zip",
];
/// Members one archive may list.
const MAX_ENTRIES: usize = 10_000;
/// The declared size of a member whose content is still read.
const MAX_ENTRY_SIZE: u64 = 16 * 1024 * 1024;
/// The declared sizes of every member of one file's archives together.
const MAX_TOTAL_SIZE: u64 = 256 * 1024 * 1024;
/// Archives nested below the file's own that are opened.
const MAX_DEPTH: usize = 3;

const NOT_AN_ARCHIVE: &str = "archive suffix does not contain a readable ZIP archive";
const TOO_DEEP: &str = "nested archive depth exceeds the safe inspection budget";
const OVER_BUDGET: &str = "archive exceeds the safe inspection budget";
const UNREADABLE: &str = "archive could not be inspected safely";

/// What a file's archives carry.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Inspection {
    /// Each kind with its detail, the first member to carry a kind naming it.
    pub findings: Findings,
    /// Whether a member is one of the owner's private policy files, whose `private-path`
    /// finding a baseline record cannot accept.
    pub owner_policy_member: bool,
}

/// What the archive a file may be carries (`_archive_details`), judged by the file's
/// own checks, whose path is the file's: nothing for a file that is not a ZIP archive
/// and has no archive suffix.
pub fn inspect(payload: &[u8], checks: &Checks<'_>) -> Inspection {
    let relative = checks.text.relative_path;
    let mut walk = Walk {
        checks,
        surface: relative,
        budget: MAX_TOTAL_SIZE,
        owner_policy_member: false,
    };
    let findings = walk.archive(relative, payload, 0);
    Inspection {
        findings,
        owner_policy_member: walk.owner_policy_member,
    }
}

/// One file's inspection: the budget its archives share and what its members showed.
struct Walk<'w> {
    checks: &'w Checks<'w>,
    /// The file's own path, against which a provider named in a member is judged.
    surface: &'w str,
    budget: u64,
    owner_policy_member: bool,
}

impl Walk<'_> {
    /// What one archive carries; `relative` names it, with `!/` before each member
    /// name of the archives it is nested in.
    fn archive(&mut self, relative: &str, payload: &[u8], depth: usize) -> Findings {
        let mut found = Findings::default();
        if !zipfile::is_zipfile(payload) {
            if has_archive_suffix(relative) {
                found.set(ARCHIVE_LIMIT, NOT_AN_ARCHIVE);
            }
            return found;
        }
        if depth > MAX_DEPTH {
            found.set(ARCHIVE_LIMIT, TOO_DEEP);
            return found;
        }
        let Ok(members) = zipfile::members(payload) else {
            found.set(ARCHIVE_LIMIT, UNREADABLE);
            return found;
        };
        let total: u128 = members
            .iter()
            .map(|member| u128::from(member.file_size))
            .sum();
        if members.len() > MAX_ENTRIES || total > u128::from(self.budget) {
            found.set(ARCHIVE_LIMIT, OVER_BUDGET);
            return found;
        }
        self.budget -= total as u64;
        for member in &members {
            if self
                .member(relative, payload, member, depth, &mut found)
                .is_err()
            {
                // What the members before it carried stands.
                found.set(ARCHIVE_LIMIT, UNREADABLE);
                break;
            }
        }
        found
    }

    /// What one member carries, into `found` where no member carried the kind before.
    fn member(
        &mut self,
        relative: &str,
        payload: &[u8],
        member: &zipfile::Member,
        depth: usize,
        found: &mut Findings,
    ) -> Result<(), zipfile::Unreadable> {
        if member.is_dir() {
            return Ok(());
        }
        let filename = &member.filename;
        if unsafe_archive_path(filename) {
            // The member is still judged: an unsafe name exempts it from nothing.
            found.set_default(ARCHIVE_PATH, &format!("unsafe archive entry {filename}"));
        }
        if member.file_size > MAX_ENTRY_SIZE {
            found.set_default(
                ARCHIVE_LIMIT,
                &format!("archive entry too large: {filename}"),
            );
            return Ok(());
        }
        let name = normpath(&filename.replace('\\', "/"));
        let entry = format!("archive entry {name}");
        let with_detail = |detail: &str| {
            if detail.is_empty() {
                entry.clone()
            } else {
                format!("{entry}; {detail}")
            }
        };
        if is_owner_policy_path(&name) {
            self.owner_policy_member = true;
        }
        let member_path = PathOptions {
            providers: &[],
            ..self.checks.path
        };
        for kind in kinds_in_path(&name, &member_path) {
            found.set_default(kind, &entry);
        }
        let content = zipfile::read(payload, member)?;
        let bytes = byte_details(&name, &content, self.checks.forbid_png_metadata);
        for (kind, detail) in &bytes {
            found.set_default(kind, &format!("{entry}; {detail}"));
        }
        let Decoded { text, lines } = decode(&content);
        if is_symlink(member.external_attr) && archive_symlink_escapes(&name, &text) {
            found.set_default(ARCHIVE_PATH, &format!("unsafe archive symlink {name}"));
        }
        if has_archive_suffix(&name) || zipfile::is_zipfile(&content) {
            let nested = self.archive(&format!("{relative}!/{name}"), &content, depth + 1);
            for (kind, detail) in nested.iter() {
                found.set_default(kind, detail);
            }
        }
        let member_text = TextOptions {
            relative_path: &name,
            providers: &[],
            lines,
            ..self.checks.text
        };
        for (kind, detail) in text_findings(&text, &member_text).iter() {
            found.set_default(kind, &with_detail(detail));
        }
        let providers = self.checks.text.providers;
        for surface_text in [text.as_str(), name.as_str()] {
            let detail = provider_surface_finding(surface_text, self.surface, providers);
            if !detail.is_empty() {
                found.set_default(PROVIDER_SURFACE, &format!("{entry}; {detail}"));
            }
        }
        Ok(())
    }
}

/// Whether a path's suffix names a ZIP-family container.
fn has_archive_suffix(relative: &str) -> bool {
    ARCHIVE_SUFFIXES.contains(&lower(PurePosixPath::new(relative).suffix()).as_ref())
}

/// Whether a member's external attributes hold the Unix mode of a symbolic link.
fn is_symlink(external_attr: u32) -> bool {
    (external_attr >> 16) & 0o170_000 == 0o120_000
}

#[cfg(test)]
mod tests;

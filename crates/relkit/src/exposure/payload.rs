//! One file's payload and what its content carries (`audit._payload` and
//! `audit._payload_details`): the bytes the scan judges, decoded once and read by the
//! text rules, beside the checks of the bytes themselves: content kept outside the
//! tree or in a form the audit cannot read, PNG metadata, and the members of an
//! archive, each judged by the same checks.

use std::collections::BTreeMap;
use std::io;
use std::path::Path;

use super::archive::{self, is_zipfile};
use super::{EXTERNAL_CONTENT, EXTERNAL_REPOSITORY, PNG_METADATA, UNSUPPRESSIBLE_KINDS};
use crate::inventory::GitPath;
use crate::rules::{PRIVATE_PATH, PathOptions, PreparedText, TextOptions};
use crate::storage::{self, Entry};
use crate::text::decode::{Decoded, decode};
use crate::text::paths::PurePosixPath;
use crate::text::pystr::splitlines;
use crate::text::unicode::casefold;

/// Finding kinds with their details, ordered by kind as the scan reports them.
pub type Details = BTreeMap<String, String>;

/// What the scan reads for one listed path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Payload {
    pub bytes: Vec<u8>,
    /// Whether the path is a symbolic link, whose payload is the target it records.
    pub symlink: bool,
}

/// The payload of `relative` in the worktree at `root` (`audit._payload`): a symbolic
/// link's recorded target, not what it points to; any other entry's content, read
/// through a junction as the reference reads it.
pub fn read(root: &Path, relative: &GitPath) -> io::Result<Payload> {
    let path = relative.under(root);
    if storage::entry(&path)? == Entry::Symlink {
        return Ok(Payload {
            bytes: link_target(&path)?,
            symlink: true,
        });
    }
    Ok(Payload {
        bytes: std::fs::read(&path)?,
        symlink: false,
    })
}

/// The target a symbolic link records, as bytes: as the file system holds it on Unix,
/// as UTF-8 on Windows, where the reference encodes the text `os.readlink` returns.
fn link_target(path: &Path) -> io::Result<Vec<u8>> {
    let target = std::fs::read_link(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        Ok(target.as_os_str().as_bytes().to_vec())
    }
    #[cfg(not(unix))]
    {
        Ok(target.to_string_lossy().into_owned().into_bytes())
    }
}

/// The checks of one payload, which an archive's members meet too.
#[derive(Clone, Copy)]
pub struct Checks<'a> {
    /// The text rules, and the path they and every other check judge.
    pub text: TextOptions<'a>,
    /// The path rules an archive's members meet; the file's own path is judged by the
    /// scan.
    pub path: PathOptions<'a>,
    pub forbid_png_metadata: bool,
}

impl<'a> Checks<'a> {
    /// The owner's checks alone, which an excluded path and a commit's whole objects
    /// meet: the owner's values, workflows and patterns in the text, the owner's values
    /// and workflows in a member's name.
    pub fn owner(text: TextOptions<'a>) -> Checks<'a> {
        Checks {
            path: PathOptions {
                names: text.names,
                owner_workflows: text.owner_workflows,
                ..PathOptions::default()
            },
            text,
            forbid_png_metadata: false,
        }
    }
}

/// What one payload's content carries.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Content {
    /// Each kind found with its detail.
    pub details: Details,
    /// Whether an archive member is one of the owner's private policy files, whose
    /// `private-path` finding no baseline accepts.
    pub owner_policy_member: bool,
}

/// What a payload's content carries (`audit._payload_details`), each kind with its
/// detail: what it holds outside the tree or unreadably, a PNG's metadata, what the
/// text rules find in it, and what an archive's members carry, which replaces the
/// detail of a kind found before. Content that decodes to no text carries nothing the
/// text rules can see.
pub fn details(payload: &[u8], checks: &Checks<'_>) -> Content {
    let relative = checks.text.relative_path;
    let mut found = byte_details(relative, payload, checks.forbid_png_metadata);
    let Decoded { text, lines } = decode(payload);
    if !text.is_empty() {
        let options = TextOptions {
            lines,
            ..checks.text
        };
        let content = PreparedText::new(&text).findings(&options);
        for (kind, detail) in content.iter() {
            found.insert(kind.to_owned(), detail.to_owned());
        }
    }
    let archived = archive::inspect(payload, checks);
    for (kind, detail) in archived.findings.iter() {
        found.insert(kind.to_owned(), detail.to_owned());
    }
    Content {
        details: found,
        owner_policy_member: archived.owner_policy_member,
    }
}

/// What the owner's checks find in a payload (`audit._owner_payload_details` with
/// archives inspected): the kinds no exclusion suppresses, found with the owner's rules
/// alone, in the payload and in its archive's members.
pub fn owner_details(payload: &[u8], text: TextOptions<'_>) -> Content {
    let mut content = details(payload, &Checks::owner(text));
    content
        .details
        .retain(|kind, _| UNSUPPRESSIBLE_KINDS.contains(&kind.as_str()) || kind == PRIVATE_PATH);
    content
}

/// The checks of the bytes themselves: content kept outside the tree or in a form the
/// audit cannot read, and a PNG's metadata when the policy forbids it.
pub(super) fn byte_details(relative: &str, payload: &[u8], forbid_png_metadata: bool) -> Details {
    let mut found = external_details(relative, payload);
    if forbid_png_metadata
        && PurePosixPath::new(relative)
            .suffix()
            .eq_ignore_ascii_case(".png")
    {
        found.extend(png_metadata(payload));
    }
    found
}

/// Git bundles end in one of these.
const GIT_BUNDLE_ENDINGS: [&str; 2] = [".bundle", ".gitbundle"];
/// Compressed formats the audit does not open, by the ending of the path.
const UNINSPECTED_ARCHIVE_ENDINGS: [&str; 15] = [
    ".7z", ".bz2", ".gz", ".rar", ".tar", ".tar.bz2", ".tar.gz", ".tar.xz", ".tbz2", ".tgz",
    ".txz", ".xz", ".zst", ".tar.zst", ".cab",
];
/// The same formats by their first bytes: gzip, bzip2, xz, zstd, 7z, RAR and Microsoft
/// Cabinet.
const UNINSPECTED_ARCHIVE_SIGNATURES: [&[u8]; 7] = [
    b"\x1f\x8b",
    b"BZh",
    b"\xfd7zXZ\x00",
    b"\x28\xb5\x2f\xfd",
    b"7z\xbc\xaf\x27\x1c",
    b"Rar!\x1a\x07",
    b"MSCF",
];

/// `audit._external_payload_details`: content the tree only points at or holds in a
/// form the audit cannot read. A ZIP is read, whatever its path ends in.
fn external_details(relative: &str, payload: &[u8]) -> Details {
    let lowered = casefold(relative);
    let mut found = Details::new();
    if GIT_BUNDLE_ENDINGS
        .iter()
        .any(|ending| lowered.ends_with(ending))
    {
        found.insert(
            EXTERNAL_REPOSITORY.into(),
            "embedded Git bundle history is not audited".into(),
        );
    }
    if is_lfs_pointer(payload) {
        found.insert(
            EXTERNAL_CONTENT.into(),
            "Git LFS object is outside the audited Git blob".into(),
        );
    }
    let opaque = UNINSPECTED_ARCHIVE_ENDINGS
        .iter()
        .any(|ending| lowered.ends_with(ending))
        || UNINSPECTED_ARCHIVE_SIGNATURES
            .iter()
            .any(|signature| payload.starts_with(signature))
        || payload.get(257..262) == Some(b"ustar");
    if opaque && !is_zipfile(payload) {
        found.insert(
            EXTERNAL_CONTENT.into(),
            "compressed archive format is not safely inspected".into(),
        );
    }
    found
}

/// `audit._is_lfs_pointer`: a small ASCII file in the Git LFS pointer format, whose
/// object Git keeps outside the repository.
fn is_lfs_pointer(payload: &[u8]) -> bool {
    if payload.len() > 4096 || !payload.is_ascii() {
        return false;
    }
    let Ok(text) = std::str::from_utf8(payload) else {
        return false;
    };
    let lines = splitlines(text);
    let Some((first, rest)) = lines.split_first() else {
        return false;
    };
    let lowercase_hex = |text: &str| {
        text.bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
    };
    let digits = |text: &str| !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
    *first == "version https://git-lfs.github.com/spec/v1"
        && rest.iter().any(|line| {
            line.strip_prefix("oid sha256:")
                .is_some_and(|object| object.len() == 64 && lowercase_hex(object))
        })
        && rest
            .iter()
            .any(|line| line.strip_prefix("size ").is_some_and(digits))
}

const PNG_SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";
/// The chunks that carry text or EXIF data.
const PNG_METADATA_CHUNKS: [&[u8]; 4] = [b"eXIf", b"iTXt", b"tEXt", b"zTXt"];

/// `audit._png_metadata`: the first metadata chunk of a PNG, or a chunk stream cut
/// short, where metadata cannot be ruled out. Reading stops at `IEND`.
fn png_metadata(payload: &[u8]) -> Details {
    let mut found = Details::new();
    if !payload.starts_with(PNG_SIGNATURE) {
        return found;
    }
    let mut offset = PNG_SIGNATURE.len();
    while offset + 12 <= payload.len() {
        let length = u32::from_be_bytes(payload[offset..offset + 4].try_into().expect("4 bytes"));
        let chunk = &payload[offset + 4..offset + 8];
        offset = offset.saturating_add(12).saturating_add(length as usize);
        if offset > payload.len() {
            found.insert(
                PNG_METADATA.into(),
                "PNG chunk stream is truncated; metadata cannot be ruled out".into(),
            );
            return found;
        }
        if PNG_METADATA_CHUNKS.contains(&chunk) {
            found.insert(
                PNG_METADATA.into(),
                format!("PNG {} chunk", String::from_utf8_lossy(chunk)),
            );
            return found;
        }
        if chunk == b"IEND" {
            break;
        }
    }
    found
}

#[cfg(test)]
mod tests;

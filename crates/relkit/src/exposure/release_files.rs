//! What a release's built files carry that the committed tree does not: the files
//! themselves, the members of their ZIP and tar archives, and the archives nested in
//! those, each judged by the owner's rules and for this machine's own home directory.
//!
//! A member with the bytes of a committed file was judged with the tree, under the
//! project's exclusions and records, and is passed over: a source archive carries the
//! project's test fixtures. What a build made or brought in is judged here, and only for
//! what must not leave the machine. The structural rules of the tree, such as another
//! account's home directory, would refuse a dependency's own text.
//!
//! Binary content is judged by its runs of printable text, ASCII and UTF-16.

use std::collections::{BTreeMap, HashSet};
use std::io::{Cursor, Read};

use regex::Regex;
use sha2::{Digest, Sha256};

use super::scan::ExposureScan;
use super::{ARCHIVE_LIMIT, OWNER_PRIVACY_KINDS};
use crate::owner::Policy;
use crate::rules::{self, HOME_DIRECTORY, PRIVATE_PATH, PreparedText, TextOptions};
use crate::text::decode::decode;

/// Archives nested below a release file that are opened.
const MAX_DEPTH: usize = 4;
/// The largest member read, and what all members of a release may unpack to.
const MAX_MEMBER: u64 = 2 * 1024 * 1024 * 1024;
const MAX_TOTAL: u64 = 16 * 1024 * 1024 * 1024;
/// The shortest run of printable characters taken from binary content: random bytes hold
/// few this long.
const MIN_RUN: usize = 8;

/// Formats whose content is not read, by their first bytes: xz, bzip2, zstd, 7z, RAR and
/// Microsoft Cabinet.
const UNREAD_SIGNATURES: [(&str, &[u8]); 6] = [
    ("xz", b"\xfd7zXZ\x00"),
    ("bzip2", b"BZh"),
    ("zstd", b"\x28\xb5\x2f\xfd"),
    ("7z", b"7z\xbc\xaf\x27\x1c"),
    ("RAR", b"Rar!\x1a\x07"),
    ("Cabinet", b"MSCF"),
];
/// Installers that carry their files compressed, by a text of their loader.
const INSTALLERS: [(&str, &[u8]); 2] = [
    ("Inno Setup installer", b"Inno Setup"),
    ("NSIS installer", b"Nullsoft"),
];

/// One finding: the file, `ASSET` or `ASSET/MEMBER`, the kind and where in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    pub name: String,
    pub kind: String,
    pub detail: String,
}

impl std::fmt::Display for Finding {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{}: {}", self.name, self.kind)?;
        if !self.detail.is_empty() {
            write!(formatter, " ({})", self.detail)?;
        }
        Ok(())
    }
}

/// Content the build made or brought in, for the secret scanner.
pub struct Made<'c> {
    /// `ASSET/MEMBER`, with `!/` before the members of a nested archive.
    pub name: &'c str,
    /// The text of the content, or the runs of text in binary content.
    pub text: &'c [u8],
    pub binary: bool,
}

/// The judge of one release's files.
pub struct ReleaseFiles<'p> {
    scan: ExposureScan<'p>,
    /// The digests of the committed files.
    committed: HashSet<[u8; 32]>,
    home: Option<Regex>,
    total: u64,
    pub findings: Vec<Finding>,
    /// Files whose content was not read, each with the reason.
    pub unread: Vec<String>,
}

impl<'p> ReleaseFiles<'p> {
    /// A judge under `policy` that knows the `accounts` of this machine's user.
    pub fn new(policy: &'p Policy, accounts: &[String]) -> ReleaseFiles<'p> {
        ReleaseFiles {
            scan: ExposureScan::new(policy),
            committed: HashSet::new(),
            home: home_of(accounts, &policy.config.exposure.allowed_users),
            total: 0,
            findings: Vec::new(),
            unread: Vec::new(),
        }
    }

    /// `content` is a committed file's.
    pub fn commits(&mut self, content: &[u8]) {
        self.committed.insert(Sha256::digest(content).into());
    }

    /// Judge the release file `name`, giving `made` each content the commit does not hold.
    pub fn judge<E>(
        &mut self,
        name: &str,
        content: &[u8],
        made: &mut dyn FnMut(Made) -> Result<(), E>,
    ) -> Result<(), E> {
        self.content(name, name, content, 0, made)
    }

    /// Judge `content`, `name` in the release and `path` in the archive that holds it.
    fn content<E>(
        &mut self,
        name: &str,
        path: &str,
        content: &[u8],
        depth: usize,
        made: &mut dyn FnMut(Made) -> Result<(), E>,
    ) -> Result<(), E> {
        if self.is_committed(content) {
            return Ok(());
        }
        let kinds = rules::kinds_in_path(path, &self.scan.path_options());
        // A name that holds a private value is not printed.
        let hidden = format!(
            "{}/(a private name)",
            name.split('/').next().unwrap_or(name)
        );
        let private = kinds.iter().any(|kind| OWNER_PRIVACY_KINDS.contains(kind));
        let name = if private { &hidden } else { name };
        for kind in kinds {
            if kind == PRIVATE_PATH || OWNER_PRIVACY_KINDS.contains(&kind) {
                self.found(name, kind, "its name");
            }
        }
        let archive = Archive::of(content);
        if let Some(archive) = archive {
            if depth >= MAX_DEPTH {
                self.found(name, ARCHIVE_LIMIT, "archives nested too deeply");
                return Ok(());
            }
            let separator = if depth == 0 { "/" } else { "!/" };
            let prefix = format!("{name}{separator}");
            return match archive {
                Archive::Zip => self.zip(name, &prefix, content, depth, made),
                Archive::Tar => self.tar(name, &prefix, content, depth, made),
                Archive::Gzip => {
                    let limit = MAX_MEMBER.min(MAX_TOTAL - self.total);
                    let Ok(inner) = read_within(flate2::read::MultiGzDecoder::new(content), limit)
                    else {
                        self.found(name, ARCHIVE_LIMIT, "could not be unpacked");
                        return Ok(());
                    };
                    self.total += inner.len() as u64;
                    if is_tar(&inner) {
                        self.tar(name, &prefix, &inner, depth, made)
                    } else {
                        self.content(name, path, &inner, depth + 1, made)
                    }
                }
            };
        }
        if let Some((format, _)) = UNREAD_SIGNATURES
            .iter()
            .find(|(_, signature)| content.starts_with(signature))
        {
            self.unread.push(format!("{name}: {format} content"));
        } else if content.starts_with(b"MZ")
            && let Some((installer, _)) =
                INSTALLERS.iter().find(|(_, marker)| holds(content, marker))
        {
            self.unread.push(format!("{name}: {installer}"));
        }
        let (text, binary, lines) = readable(content);
        self.text(name, path, &text, lines);
        made(Made {
            name,
            text: text.as_bytes(),
            binary,
        })
    }

    fn zip<E>(
        &mut self,
        name: &str,
        prefix: &str,
        content: &[u8],
        depth: usize,
        made: &mut dyn FnMut(Made) -> Result<(), E>,
    ) -> Result<(), E> {
        let Ok(mut archive) = zip::ZipArchive::new(Cursor::new(content)) else {
            self.found(name, ARCHIVE_LIMIT, "could not be unpacked");
            return Ok(());
        };
        for index in 0..archive.len() {
            let limit = MAX_MEMBER.min(MAX_TOTAL - self.total);
            let read = archive.by_index(index).map_err(drop).and_then(|member| {
                let path = member.name().map_err(drop)?.replace('\\', "/");
                if member.is_dir() {
                    return Ok(None);
                }
                read_within(member, limit).map(|bytes| Some((path, bytes)))
            });
            match read {
                Ok(None) => {}
                Ok(Some((path, bytes))) => {
                    self.total += bytes.len() as u64;
                    self.content(&format!("{prefix}{path}"), &path, &bytes, depth + 1, made)?;
                }
                Err(()) => self.found(name, ARCHIVE_LIMIT, "holds a member that cannot be read"),
            }
        }
        Ok(())
    }

    fn tar<E>(
        &mut self,
        name: &str,
        prefix: &str,
        content: &[u8],
        depth: usize,
        made: &mut dyn FnMut(Made) -> Result<(), E>,
    ) -> Result<(), E> {
        let mut archive = tar::Archive::new(content);
        let Ok(entries) = archive.entries() else {
            self.found(name, ARCHIVE_LIMIT, "could not be unpacked");
            return Ok(());
        };
        for entry in entries {
            let limit = MAX_MEMBER.min(MAX_TOTAL - self.total);
            let read = entry.map_err(drop).and_then(|entry| {
                let path = String::from_utf8_lossy(&entry.path_bytes()).replace('\\', "/");
                // A link carries where it points, which may be a path of this machine.
                if let Some(target) = entry.link_name_bytes() {
                    return Ok(Some((path, target.into_owned())));
                }
                if !entry.header().entry_type().is_file() {
                    return Ok(None);
                }
                read_within(entry, limit).map(|bytes| Some((path, bytes)))
            });
            match read {
                Ok(None) => {}
                Ok(Some((path, bytes))) => {
                    self.total += bytes.len() as u64;
                    self.content(&format!("{prefix}{path}"), &path, &bytes, depth + 1, made)?;
                }
                Err(()) => {
                    // A tar has no index: what follows a broken member cannot be found.
                    self.found(name, ARCHIVE_LIMIT, "holds a member that cannot be read");
                    break;
                }
            }
        }
        Ok(())
    }

    /// Whether the commit holds `content`, or it with the line endings of a checkout on
    /// Windows.
    fn is_committed(&self, content: &[u8]) -> bool {
        let known = |content: &[u8]| {
            self.committed
                .contains(&<[u8; 32]>::from(Sha256::digest(content)))
        };
        known(content) || holds(content, b"\r\n") && known(&without_carriage_returns(content))
    }

    fn text(&mut self, name: &str, path: &str, text: &str, lines: usize) {
        let options = TextOptions {
            lines,
            ..self.scan.owner_text_options(path)
        };
        let mut found: BTreeMap<String, String> = PreparedText::new(text)
            .findings(&options)
            .iter()
            .filter(|(kind, _)| OWNER_PRIVACY_KINDS.contains(kind))
            .map(|(kind, detail)| (kind.to_owned(), detail.to_owned()))
            .collect();
        if let Some(home) = &self.home
            && let Some(place) = home.find(text)
        {
            let line = text[..place.start()].matches('\n').count() + 1;
            found.insert(
                HOME_DIRECTORY.to_owned(),
                if lines > 0 {
                    format!("this machine's user, line {line}")
                } else {
                    "this machine's user".to_owned()
                },
            );
        }
        for (kind, detail) in found {
            self.found(name, &kind, &detail);
        }
    }

    fn found(&mut self, name: &str, kind: &str, detail: &str) {
        self.findings.push(Finding {
            name: name.to_owned(),
            kind: kind.to_owned(),
            detail: detail.to_owned(),
        });
    }
}

/// The containers whose members are judged.
#[derive(Clone, Copy)]
enum Archive {
    Zip,
    Tar,
    Gzip,
}

impl Archive {
    fn of(content: &[u8]) -> Option<Archive> {
        if content.starts_with(b"PK\x03\x04") || content.starts_with(b"PK\x05\x06") {
            Some(Archive::Zip)
        } else if content.starts_with(b"\x1f\x8b") {
            Some(Archive::Gzip)
        } else if is_tar(content) {
            Some(Archive::Tar)
        } else {
            None
        }
    }
}

fn is_tar(content: &[u8]) -> bool {
    content.get(257..262) == Some(b"ustar")
}

/// All of `source`, unless it holds more than `limit` bytes or cannot be read.
fn read_within(source: impl Read, limit: u64) -> Result<Vec<u8>, ()> {
    let mut bytes = Vec::new();
    source
        .take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(drop)?;
    if bytes.len() as u64 > limit {
        return Err(());
    }
    Ok(bytes)
}

fn holds(content: &[u8], needle: &[u8]) -> bool {
    content.windows(needle.len()).any(|window| window == needle)
}

fn without_carriage_returns(content: &[u8]) -> Vec<u8> {
    let mut plain = Vec::with_capacity(content.len());
    for (index, byte) in content.iter().enumerate() {
        if *byte != b'\r' || content.get(index + 1) != Some(&b'\n') {
            plain.push(*byte);
        }
    }
    plain
}

/// The text of `content`, whether it is binary, and how many of the lines are its own.
fn readable(content: &[u8]) -> (String, bool, usize) {
    let marked = content.starts_with(b"\xff\xfe") || content.starts_with(b"\xfe\xff");
    if marked || !content.contains(&0) {
        let decoded = decode(content);
        return (decoded.text, false, decoded.lines);
    }
    (runs(content), true, 0)
}

/// The runs of printable ASCII in binary content, as bytes and as UTF-16 of either order,
/// one a line.
fn runs(content: &[u8]) -> String {
    let printable = |byte: u8| (0x20..0x7f).contains(&byte);
    let mut text = String::new();
    let mut push = |run: &mut String| {
        if run.len() >= MIN_RUN {
            text.push_str(run);
            text.push('\n');
        }
        run.clear();
    };
    let mut run = String::new();
    for &byte in content {
        if printable(byte) {
            run.push(char::from(byte));
        } else {
            push(&mut run);
        }
    }
    push(&mut run);
    // A wide run: printable bytes each beside a zero, at either alignment.
    for start in 0..2 {
        for pair in content.get(start..).unwrap_or_default().as_chunks::<2>().0 {
            match pair {
                [byte, 0] if printable(*byte) => run.push(char::from(*byte)),
                _ => push(&mut run),
            }
        }
        push(&mut run);
    }
    text
}

/// What matches the home directory of one of `accounts`; `None` when each is a
/// placeholder or shared account, whose home says nothing about a person.
fn home_of(accounts: &[String], allowed: &[String]) -> Option<Regex> {
    let shared = |account: &str| {
        account.eq_ignore_ascii_case("root")
            || rules::DEFAULT_ALLOWED_USERS
                .iter()
                .copied()
                .chain(allowed.iter().map(String::as_str))
                .any(|known| known.eq_ignore_ascii_case(account))
    };
    let names: Vec<String> = accounts
        .iter()
        .filter(|account| !account.is_empty() && !shared(account))
        .map(|account| regex::escape(account))
        .collect();
    if names.is_empty() {
        return None;
    }
    Regex::new(&format!(
        r#"(?i)[\\/](?:users|home|documents and settings)[\\/]+(?:{})(?:[\\/"'\s:;,()\[\]{{}}<>|]|$)"#,
        names.join("|")
    ))
    .ok()
}

/// The accounts this machine's user may be named by: the account's name and the last
/// part of its home directory.
pub fn accounts() -> Vec<String> {
    let mut accounts: Vec<String> = ["USERPROFILE", "HOME"]
        .iter()
        .filter_map(std::env::var_os)
        .filter_map(|home| {
            let name = std::path::Path::new(&home).file_name()?;
            Some(name.to_string_lossy().into_owned())
        })
        .chain(
            ["USERNAME", "USER"]
                .iter()
                .filter_map(|name| std::env::var(name).ok()),
        )
        .collect();
    accounts.sort();
    accounts.dedup();
    accounts
}

#[cfg(test)]
mod tests;

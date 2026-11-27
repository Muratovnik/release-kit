//! Repository paths as Python's `posixpath` and `pathlib.PurePosixPath` treat them, and
//! the path tests of the scan built on them.
//!
//! Repository paths use `/` on every platform, so these never consult the host's path
//! rules: a backslash is an ordinary character unless a function says otherwise.

use super::classes::Class;
use super::decode::decode_text;
use super::unicode::casefold;

/// `posixpath.splitroot(path)[1]`: no root, `/`, or exactly two leading slashes, which
/// POSIX leaves to the implementation and Python keeps.
fn root_of(path: &str) -> &str {
    if !path.starts_with('/') {
        ""
    } else if path.starts_with("//") && !path.starts_with("///") {
        "//"
    } else {
        "/"
    }
}

/// `posixpath.normpath(path)`: `.` and empty segments dropped, `..` resolved where a
/// segment before it can absorb it.
pub fn normpath(path: &str) -> String {
    if path.is_empty() {
        return ".".to_owned();
    }
    let root = root_of(path);
    let mut segments: Vec<&str> = Vec::new();
    for segment in path.split('/') {
        if segment.is_empty() || segment == "." {
            continue;
        }
        if segment != ".."
            || (root.is_empty() && segments.is_empty())
            || segments.last() == Some(&"..")
        {
            segments.push(segment);
        } else if !segments.is_empty() {
            segments.pop();
        }
    }
    let normalized = format!("{root}{}", segments.join("/"));
    if normalized.is_empty() {
        ".".to_owned()
    } else {
        normalized
    }
}

/// `posixpath.join(first, second)`.
pub fn join(first: &str, second: &str) -> String {
    if second.starts_with('/') || first.is_empty() {
        second.to_owned()
    } else if first.ends_with('/') {
        format!("{first}{second}")
    } else {
        format!("{first}/{second}")
    }
}

/// `posixpath.dirname(path)`: everything before the last `/`, without trailing slashes
/// unless it is nothing but slashes.
pub fn dirname(path: &str) -> &str {
    let head = &path[..path.rfind('/').map_or(0, |index| index + 1)];
    if !head.is_empty() && head.bytes().any(|byte| byte != b'/') {
        head.trim_end_matches('/')
    } else {
        head
    }
}

/// `posixpath.splitext(path)`: the extension is the last `.` of the last segment, when
/// something other than dots precedes it there.
pub fn splitext(path: &str) -> (&str, &str) {
    let separator = path.rfind('/');
    if let Some(dot) = path.rfind('.')
        && separator.is_none_or(|separator| dot > separator)
    {
        let name_start = separator.map_or(0, |separator| separator + 1);
        if path[name_start..dot].bytes().any(|byte| byte != b'.') {
            return (&path[..dot], &path[dot..]);
        }
    }
    (path, "")
}

/// `pathlib.PurePosixPath`: a root and the segments after it, without empty and `.`
/// segments.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PurePosixPath<'a> {
    root: &'a str,
    tail: Vec<&'a str>,
}

impl<'a> PurePosixPath<'a> {
    pub fn new(path: &'a str) -> Self {
        let root = root_of(path);
        let tail = path[root.len()..]
            .split('/')
            .filter(|segment| !segment.is_empty() && *segment != ".")
            .collect();
        PurePosixPath { root, tail }
    }

    /// `PurePosixPath.as_posix()`, which is also `str(path)`.
    pub fn as_posix(&self) -> String {
        let joined = format!("{}{}", self.root, self.tail.join("/"));
        if joined.is_empty() {
            ".".to_owned()
        } else {
            joined
        }
    }

    /// `PurePosixPath.name`: the last segment, or nothing.
    pub fn name(&self) -> &'a str {
        self.tail.last().copied().unwrap_or("")
    }

    /// `PurePosixPath.suffix`: from the last `.` of the name with its leading dots
    /// removed, so `a.` has the suffix `.` and `.bashrc` none.
    pub fn suffix(&self) -> &'a str {
        let name = self.name().trim_start_matches('.');
        name.rfind('.').map_or("", |index| &name[index..])
    }

    /// `PurePosixPath.parts`: the root, when there is one, then each segment.
    pub fn parts(&self) -> Vec<&'a str> {
        let mut parts = Vec::with_capacity(self.tail.len() + 1);
        if !self.root.is_empty() {
            parts.push(self.root);
        }
        parts.extend(&self.tail);
        parts
    }
}

const WINDOWS_RESERVED_STEMS: [&str; 22] = [
    "aux", "con", "nul", "prn", "com1", "com2", "com3", "com4", "com5", "com6", "com7", "com8",
    "com9", "lpt1", "lpt2", "lpt3", "lpt4", "lpt5", "lpt6", "lpt7", "lpt8", "lpt9",
];

/// Whether one path segment names a Windows device, with or without a suffix
/// (`paths.reserved_stem`).
pub fn reserved_stem(part: &str) -> bool {
    let stem = part.split_once('.').map_or(part, |(stem, _)| stem);
    WINDOWS_RESERVED_STEMS.contains(&casefold(stem).as_ref())
}

/// Whether `candidate`, resolved from the directory `base`, lands above the repository
/// root (`rules._escapes`).
pub fn escapes(candidate: &str, base: &str) -> bool {
    climbs_out(&normpath(&join(base, candidate)))
}

fn climbs_out(resolved: &str) -> bool {
    resolved == ".." || resolved.starts_with("../")
}

/// Whether a path opens with a drive, as `re.match(r"(?i)^[a-z]:/", path)` reads one.
/// Case-insensitive matching admits the Kelvin sign, the long s and the dotted and
/// dotless i as drive letters.
pub fn has_drive_prefix(path: &str) -> bool {
    let mut characters = path.chars();
    let letter = Class::named("(?i)[a-z]").expect("generated class");
    characters
        .next()
        .is_some_and(|first| letter.contains(first))
        && characters.as_str().starts_with(":/")
}

/// Whether a path with `/` separators is absolute on some platform: a leading `/` or a
/// drive.
pub fn is_absolute_anywhere(path: &str) -> bool {
    path.starts_with('/') || has_drive_prefix(path)
}

/// Whether an archive member's name is absolute or climbs out of the archive
/// (`audit._unsafe_archive_path`).
pub fn unsafe_archive_path(name: &str) -> bool {
    let normalized = name.replace('\\', "/");
    is_absolute_anywhere(&normalized) || climbs_out(&normpath(&normalized))
}

/// Whether a link target, read from the directory of `entry_name`, cannot be followed
/// safely: empty, several lines, absolute or above the root
/// (`audit._archive_symlink_escapes`).
pub fn archive_symlink_escapes(entry_name: &str, target: &str) -> bool {
    if target.is_empty() || target.contains(['\n', '\r']) {
        return true;
    }
    let normalized = target.replace('\\', "/");
    is_absolute_anywhere(&normalized)
        || climbs_out(&normpath(&join(dirname(entry_name), &normalized)))
}

/// Whether the target a symbolic link's blob records escapes the repository from
/// `relative`, the link's own path (`audit._symlink_target_escapes`).
pub fn symlink_target_escapes(relative: &str, payload: &[u8]) -> bool {
    archive_symlink_escapes(relative, &decode_text(payload))
}

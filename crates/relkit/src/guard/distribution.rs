//! The release-kit version a Python zipapp declares, read statically: the commit guard's
//! copy is judged by it. A file that is not an identified release-kit zipapp has no
//! version, and is not judged here: the guard runs it and fails closed.

use std::io::{Cursor, Read};

use serde_json::Value;

const MAX_ARCHIVE_BYTES: usize = 8 * 1024 * 1024;
const MAX_CONTENT_BYTES: u64 = 32 * 1024 * 1024;
const MAX_ENTRIES: usize = 1024;
const BUILD_INFO: &str = "releasekit/build.json";
const ENTRYPOINT: &[u8] = b"from releasekit.cli import main\nraise SystemExit(main())\n";
/// `stat.S_IFMT` and `stat.S_IFLNK`, in the high half of the external attributes.
const FILE_TYPE: u32 = 0o170000;
const SYMLINK: u32 = 0o120000;

/// The version `payload` declares, when it is a release-kit zipapp: only its entry
/// point, `releasekit/` modules and build metadata, within the size limits, every entry
/// intact, and exactly one literal `__version__ = "X.Y.Z"` in `releasekit/__init__.py`.
pub fn version(payload: &[u8]) -> Option<String> {
    identify(payload).map(|(version, _)| version)
}

/// The GitHub `OWNER/REPO` the build metadata of `payload` names, when it is a
/// release-kit zipapp whose builder recorded one: where its update downloads from.
pub fn repository(payload: &[u8]) -> Option<String> {
    identify(payload)?.1
}

/// The version `payload` declares and the repository its build metadata names.
fn identify(payload: &[u8]) -> Option<(String, Option<String>)> {
    if payload.len() > MAX_ARCHIVE_BYTES {
        return None;
    }
    let mut archive = zip::ZipArchive::new(Cursor::new(payload)).ok()?;
    if archive.len() > MAX_ENTRIES {
        return None;
    }
    let mut names = Vec::with_capacity(archive.len());
    let mut content = 0u64;
    for index in 0..archive.len() {
        let entry = archive.by_index_raw(index).ok()?;
        content = content.saturating_add(entry.size());
        let name = entry.name().ok()?.into_owned();
        let symlink = (entry.external_attributes() >> 16) & FILE_TYPE == SYMLINK;
        if entry.name_raw().contains(&0) || symlink || !supported(&name) {
            return None;
        }
        if names.contains(&name) {
            return None;
        }
        names.push(name);
    }
    if content > MAX_CONTENT_BYTES {
        return None;
    }
    // Every entry must read back whole with its checksum, as `testzip` asks.
    let mut members = Vec::with_capacity(names.len());
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index).ok()?;
        let mut bytes = Vec::new();
        entry.read_to_end(&mut bytes).ok()?;
        members.push(bytes);
    }
    let member = |wanted: &str| {
        names
            .iter()
            .position(|name| name == wanted)
            .map(|index| members[index].as_slice())
    };
    if member("__main__.py")? != ENTRYPOINT || member("releasekit/cli.py").is_none() {
        return None;
    }
    let source = std::str::from_utf8(member("releasekit/__init__.py")?).ok()?;
    let version = source_version(source)?;
    let mut repository = None;
    if let Some(metadata) = member(BUILD_INFO) {
        build_info_matches(metadata, &version).then_some(())?;
        repository = serde_json::from_slice::<Value>(metadata)
            .ok()
            .and_then(|fields| fields.get("repository")?.as_str().map(str::to_owned))
            .filter(|repository| !repository.is_empty());
    }
    Some((version, repository))
}

/// Whether `version` is older than `than`; both are `X.Y.Z`.
pub fn older(version: &str, than: &str) -> bool {
    match (version_tuple(version), version_tuple(than)) {
        (Some(version), Some(than)) => version < than,
        _ => false,
    }
}

/// An entry name a release-kit zipapp may carry: a plain relative POSIX path, the entry
/// point or a module or the build metadata below `releasekit/`.
fn supported(name: &str) -> bool {
    let plain = !name.starts_with('/')
        && !name.contains('\\')
        && !name.contains(':')
        && name
            .split('/')
            .all(|part| !part.is_empty() && part != "." && part != "..");
    plain
        && (name == "__main__.py"
            || (name.starts_with("releasekit/") && (name.ends_with(".py") || name == BUILD_INFO)))
}

/// The one literal `__version__` a module assigns at its top level, when it is `X.Y.Z`.
///
/// The reference parses the module; this reads the lines that start a statement at the
/// first column, `__version__ = "X.Y.Z"` with either quote and an optional comment,
/// which is how every release-kit release declares it.
fn source_version(source: &str) -> Option<String> {
    let mut found = Vec::new();
    for line in source.lines() {
        let Some(rest) = line.strip_prefix("__version__") else {
            continue;
        };
        let Some(rest) = rest.trim_start_matches([' ', '\t']).strip_prefix('=') else {
            continue;
        };
        let rest = rest.trim_start_matches([' ', '\t']);
        let quote = rest
            .chars()
            .next()
            .filter(|quote| matches!(quote, '"' | '\''))?;
        let (value, after) = rest[1..].split_once(quote)?;
        let after = after.trim_matches([' ', '\t', '\r']);
        if !(after.is_empty() || after.starts_with('#')) || value.contains('\\') {
            return None;
        }
        found.push(value.to_owned());
    }
    let [version] = &found[..] else {
        return None;
    };
    version_tuple(version).map(|_| version.clone())
}

/// `X.Y.Z` without leading zeros, as numbers.
fn version_tuple(value: &str) -> Option<(u64, u64, u64)> {
    let parts: Vec<&str> = value.split('.').collect();
    let [major, minor, patch] = parts[..] else {
        return None;
    };
    let number = |part: &str| {
        let digits = !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit());
        let canonical = part == "0" || !part.starts_with('0');
        (digits && canonical)
            .then(|| part.parse::<u64>().ok())
            .flatten()
    };
    Some((number(major)?, number(minor)?, number(patch)?))
}

/// Whether the build metadata names schema 1, this version and a well-formed
/// `OWNER/REPO` or no repository.
fn build_info_matches(metadata: &[u8], version: &str) -> bool {
    let Ok(Value::Object(fields)) = serde_json::from_slice::<Value>(metadata) else {
        return false;
    };
    let schema_one = match fields.get("schema") {
        Some(Value::Number(number)) => number.as_f64() == Some(1.0),
        // Python compares `True == 1` as equal.
        Some(Value::Bool(true)) => true,
        _ => false,
    };
    if !schema_one || fields.get("version").and_then(Value::as_str) != Some(version) {
        return false;
    }
    match fields.get("repository") {
        None => true,
        Some(Value::String(repository)) => repository.is_empty() || repository_name(repository),
        Some(_) => false,
    }
}

/// `OWNER/REPO` as a GitHub repository name.
fn repository_name(value: &str) -> bool {
    let Some((owner, name)) = value.split_once('/') else {
        return false;
    };
    let starts = |part: &str| {
        part.bytes()
            .next()
            .is_some_and(|byte| byte.is_ascii_alphanumeric())
    };
    starts(owner)
        && owner
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        && starts(name)
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b'-'))
}

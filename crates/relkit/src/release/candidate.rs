//! A release candidate's files and receipts (`release/candidate.py`): the inventory of
//! the exact asset set, the checksum manifest among them, the receipt that names the
//! ready candidate of a tag and what a failed preparation left behind.
//!
//! An inventory is the reference's: each planned file in name order with its size and
//! `sha256:` digest, and nothing else in the directory. It is what a candidate receipt,
//! the plan's proof and a directory publication's manifest record, so two inventories
//! of the same files are equal JSON.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use super::repo::Repo;
use super::{Error, Result, refused};
use crate::canonical;
use crate::config::release::filename;
use crate::storage;
use crate::text::pystr;

/// The largest candidate receipt relkit reads.
const READ_LIMIT: u64 = 2 * 1024 * 1024;

/// The receipt of the ready candidate of `tag`.
pub fn receipt_path(repo: &Repo, tag: &str) -> Result<PathBuf> {
    let service = storage::service_root(&repo.root, repo.cancel).map_err(Error::from)?;
    Ok(service.join("candidates").join(tag).join("ready.json"))
}

/// The SHA-256 of the file at `path` in lowercase hexadecimal.
pub fn digest(path: &Path) -> Result<String> {
    std::fs::File::open(path)
        .and_then(crate::engines::unpack::sha256)
        .map_err(|error| refused(format!("{} could not be read: {error}", path.display())))
}

/// The names of the entries of `directory`.
fn names(directory: &Path) -> Result<Vec<String>> {
    let unreadable = |error: std::io::Error| {
        refused(format!(
            "{} could not be read: {error}",
            directory.display()
        ))
    };
    let mut names = Vec::new();
    for entry in std::fs::read_dir(directory).map_err(unreadable)? {
        names.push(
            entry
                .map_err(unreadable)?
                .file_name()
                .to_string_lossy()
                .into_owned(),
        );
    }
    names.sort();
    Ok(names)
}

/// The files of `directory` as `plan` names them: exactly its assets, each an ordinary
/// file, in name order, with its size and digest, and a checksum manifest among them
/// that lists every other one.
pub fn inventory(plan: &Value, directory: &Path) -> Result<Vec<Value>> {
    listed(plan, directory, None)
}

/// [`inventory`] of a directory that also holds the file `manifest`, which describes
/// the others and is not one of them, as a CI candidate's artifact holds its manifest.
pub fn inventory_beside(plan: &Value, directory: &Path, manifest: &str) -> Result<Vec<Value>> {
    listed(plan, directory, Some(manifest))
}

fn listed(plan: &Value, directory: &Path, manifest: Option<&str>) -> Result<Vec<Value>> {
    let directory = storage::checked(directory).map_err(Error::from)?;
    let mut assets: Vec<String> = plan["assets"]
        .as_array()
        .map(|assets| {
            assets
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    assets.sort();
    let mut expected = assets.clone();
    expected.extend(manifest.map(str::to_owned));
    expected.sort();
    expected.dedup();
    if names(&directory)? != expected {
        return Err(refused(
            "candidate/draft directory does not contain the exact configured asset set",
        ));
    }
    let mut files = Vec::new();
    for name in &assets {
        let path = storage::inside(&directory, &directory.join(name)).map_err(Error::from)?;
        let metadata = std::fs::symlink_metadata(&path)
            .ok()
            .filter(std::fs::Metadata::is_file)
            .ok_or_else(|| refused(format!("release asset is not an ordinary file: {name}")))?;
        files.push(json!({
            "name": name,
            "size": metadata.len(),
            "digest": format!("sha256:{}", digest(&path)?),
        }));
    }
    checksums(plan, &directory, &files)?;
    Ok(files)
}

/// Refuse a checksum manifest that does not list exactly every other planned file
/// with its digest: lines of 64 hexadecimal digits, a space, a space or `*`, a name.
pub fn checksums(plan: &Value, directory: &Path, files: &[Value]) -> Result<()> {
    let name = plan["checksum_file"].as_str().unwrap_or_default();
    if name.is_empty() {
        return Ok(());
    }
    let expected: std::collections::BTreeMap<&str, &str> = files
        .iter()
        .filter_map(|file| Some((file["name"].as_str()?, file["digest"].as_str()?)))
        .filter(|(file, _)| *file != name)
        .map(|(file, digest)| (file, digest.strip_prefix("sha256:").unwrap_or(digest)))
        .collect();
    let path = directory.join(name);
    let bytes = std::fs::read(&path)
        .map_err(|error| refused(format!("{} could not be read: {error}", path.display())))?;
    let text = String::from_utf8(bytes)
        .map_err(|_| refused(format!("{} is not UTF-8 text", path.display())))?
        .replace("\r\n", "\n");
    let mut actual = std::collections::BTreeMap::new();
    for line in pystr::splitlines(&text) {
        let entry = line.get(64..).and_then(|rest| {
            let hexadecimal = &line[..64];
            let listed = rest.strip_prefix(' ')?;
            let listed = listed
                .strip_prefix(' ')
                .or_else(|| listed.strip_prefix('*'))?;
            (hexadecimal.bytes().all(|byte| byte.is_ascii_hexdigit()) && !listed.is_empty())
                .then_some((hexadecimal, listed))
        });
        let Some((hexadecimal, listed)) = entry.filter(|(_, listed)| !actual.contains_key(*listed))
        else {
            return Err(refused(
                "checksum manifest has an invalid or duplicate entry",
            ));
        };
        filename(listed)?;
        actual.insert(listed, hexadecimal.to_ascii_lowercase());
    }
    let actual: std::collections::BTreeMap<&str, &str> = actual
        .iter()
        .map(|(name, digest)| (*name, digest.as_str()))
        .collect();
    if actual != expected {
        return Err(refused(
            "checksum manifest does not match every other planned asset",
        ));
    }
    Ok(())
}

/// Copy the tree `source` to `destination`, which must not exist yet: its directories
/// and ordinary files; anything else is refused.
pub fn copy_tree(source: &Path, destination: &Path) -> Result<()> {
    let failed = |path: &Path, error: std::io::Error| {
        refused(format!("{} could not be copied: {error}", path.display()))
    };
    std::fs::create_dir_all(destination.parent().unwrap_or(destination))
        .map_err(|error| failed(destination, error))?;
    std::fs::create_dir(destination).map_err(|error| failed(destination, error))?;
    for entry in std::fs::read_dir(source).map_err(|error| failed(source, error))? {
        let entry = entry.map_err(|error| failed(source, error))?;
        let from = entry.path();
        let to = destination.join(entry.file_name());
        match storage::entry(&from).map_err(|error| failed(&from, error))? {
            storage::Entry::Directory => copy_tree(&from, &to)?,
            storage::Entry::File => {
                std::fs::copy(&from, &to).map_err(|error| failed(&from, error))?;
            }
            _ => {
                return Err(refused(format!(
                    "{} is neither a file nor a directory; a release copies only those",
                    from.display()
                )));
            }
        }
    }
    Ok(())
}

/// The files a cleaned workspace kept, relative to it, links not followed, at most
/// eight and a count of the rest: what its owner must decide about. Never fails.
pub fn retained(directory: Option<&Path>) -> Vec<String> {
    const LIMIT: usize = 8;
    let Some(base) = directory else {
        return Vec::new();
    };
    let mut names = Vec::new();
    let mut pending = vec![base.to_path_buf()];
    while let Some(folder) = pending.pop() {
        let Ok(listing) = std::fs::read_dir(&folder) else {
            continue;
        };
        for entry in listing.flatten() {
            let path = entry.path();
            let kind = storage::entry(&path).unwrap_or(storage::Entry::Other);
            if kind == storage::Entry::Directory {
                pending.push(path);
                continue;
            }
            if let Ok(relative) = path.strip_prefix(base) {
                let parts: Vec<String> = relative
                    .components()
                    .map(|part| part.as_os_str().to_string_lossy().into_owned())
                    .collect();
                names.push(parts.join("/"));
            }
        }
    }
    names.sort();
    if names.len() > LIMIT {
        let more = names.len() - LIMIT;
        names.truncate(LIMIT);
        names.push(format!("... and {more} more"));
    }
    names
}

/// Say what a failed preparation's workspace kept, and return it for its receipt.
pub fn report_retained(directory: Option<&Path>) -> Vec<String> {
    let kept = retained(directory);
    if !kept.is_empty() {
        eprintln!(
            "relkit release: kept in {}: {}",
            directory
                .map(Path::display)
                .map(|shown| shown.to_string())
                .unwrap_or_default(),
            kept.join(", ")
        );
    }
    kept
}

/// A candidate receipt, bounded in size and parsed.
pub fn read(path: &Path, too_large: impl FnOnce() -> String) -> Result<Value> {
    let path = storage::checked(path).map_err(Error::from)?;
    let size = std::fs::metadata(&path)
        .map_err(|error| refused(format!("{} could not be read: {error}", path.display())))?
        .len();
    if size > READ_LIMIT {
        return Err(refused(too_large()));
    }
    super::directory::read_json(&path)
}

/// The proof of the CI candidate prepared for exactly `plan`, if its receipt is ready.
pub fn ready(repo: &Repo, plan: &Value) -> Result<Option<Value>> {
    let tag = plan["tag"].as_str().unwrap_or_default();
    let path = storage::inside(&repo.root, &receipt_path(repo, tag)?).map_err(Error::from)?;
    if !path.exists() {
        return Ok(None);
    }
    let record = read(&path, || "candidate receipt exceeds the read limit".into())?;
    if record.get("status").and_then(Value::as_str) != Some("passed")
        || record.get("plan") != Some(plan)
        || record.get("plan_sha256").and_then(Value::as_str)
            != Some(canonical::fingerprint(plan).as_str())
    {
        return Ok(None);
    }
    let candidate = &record["candidate"];
    if record.get("candidate_sha256").and_then(Value::as_str)
        != Some(canonical::fingerprint(candidate).as_str())
    {
        return Err(refused("candidate receipt fingerprint differs"));
    }
    Ok(Some(json!({
        "ci": candidate["ci"],
        "sha256": record["candidate_sha256"],
        "files": candidate["files"],
    })))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch() -> tempfile::TempDir {
        tempfile::tempdir().expect("scratch")
    }

    fn plan(assets: &[&str], checksum_file: &str) -> Value {
        json!({"assets": assets, "checksum_file": checksum_file})
    }

    const APPLICATION_DIGEST: &str =
        "1fe289205936c3fdb61158223892c7a8bee6ff4dfa085ea1c094ce0294e32114";

    #[test]
    fn an_inventory_lists_each_planned_file_in_name_order_with_size_and_digest() {
        let scratch = scratch();
        let directory = scratch.path().to_path_buf();
        std::fs::write(directory.join("zeta.bin"), "application").expect("zeta");
        std::fs::write(directory.join("alpha.txt"), "").expect("alpha");
        let files = inventory(&plan(&["zeta.bin", "alpha.txt"], ""), &directory).expect("files");
        assert_eq!(
            Value::from(files),
            json!([
                {"name": "alpha.txt", "size": 0,
                 "digest": "sha256:e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"},
                {"name": "zeta.bin", "size": 11, "digest": format!("sha256:{APPLICATION_DIGEST}")},
            ])
        );
    }

    #[test]
    fn an_inventory_refuses_a_file_outside_the_plan_and_a_missing_one() {
        let scratch = scratch();
        let directory = scratch.path().to_path_buf();
        std::fs::write(directory.join("app.bin"), "application").expect("app");
        std::fs::write(directory.join("stray.bin"), "stray").expect("stray");
        let refusal = inventory(&plan(&["app.bin"], ""), &directory).expect_err("extra");
        assert!(refusal.to_string().contains("exact configured asset set"));
        let refusal = inventory(&plan(&["app.bin", "stray.bin", "more.bin"], ""), &directory)
            .expect_err("missing");
        assert!(refusal.to_string().contains("exact configured asset set"));
        std::fs::create_dir(directory.join("more.bin")).expect("folder");
        let refusal = inventory(&plan(&["app.bin", "stray.bin", "more.bin"], ""), &directory)
            .expect_err("folder");
        assert_eq!(
            refusal.to_string(),
            "release asset is not an ordinary file: more.bin"
        );
    }

    #[test]
    fn a_checksum_manifest_must_list_every_other_file_exactly() {
        let scratch = scratch();
        let directory = scratch.path().to_path_buf();
        std::fs::write(directory.join("app.bin"), "application").expect("app");
        let planned = plan(&["app.bin", "SHA256SUMS"], "SHA256SUMS");
        for (manifest, accepted) in [
            (format!("{APPLICATION_DIGEST}  app.bin\n"), true),
            (
                format!("{} *app.bin\r\n", APPLICATION_DIGEST.to_uppercase()),
                true,
            ),
            (format!("{}  app.bin\n", "a".repeat(64)), false),
            (
                format!("{APPLICATION_DIGEST}  app.bin\n{APPLICATION_DIGEST}  app.bin\n"),
                false,
            ),
            (format!("{APPLICATION_DIGEST} app.bin\n"), false),
            (String::new(), false),
        ] {
            std::fs::write(directory.join("SHA256SUMS"), &manifest).expect("manifest");
            assert_eq!(
                inventory(&planned, &directory).is_ok(),
                accepted,
                "{manifest:?}"
            );
        }
    }

    #[test]
    fn what_a_workspace_kept_is_named_relative_to_it_and_bounded() {
        let scratch = scratch();
        let directory = scratch.path().to_path_buf();
        assert!(retained(Some(&directory)).is_empty());
        std::fs::create_dir_all(directory.join("project-temp/deep")).expect("deep");
        std::fs::write(directory.join("project-temp/deep/evidence.txt"), "why").expect("file");
        assert_eq!(
            retained(Some(&directory)),
            ["project-temp/deep/evidence.txt"]
        );
        for index in 0..9 {
            std::fs::write(directory.join(format!("f{index}")), "").expect("file");
        }
        let kept = retained(Some(&directory));
        assert_eq!(kept.len(), 9);
        assert_eq!(kept[8], "... and 2 more");
        assert!(retained(None).is_empty());
        assert!(retained(Some(&directory.join("absent"))).is_empty());
    }
}

//! The `directory` publisher's read side: the publications an exact release directory
//! holds, each one a `v<version>` folder with its manifest (`release/directory.py`).
//! No hosting account and no network: what is on disk is what is published.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use super::semver::Version;
use super::{Error, Published, Result, refused};
use crate::canonical;
use crate::storage;

/// The publication manifest each published folder holds.
pub const MANIFEST: &str = "relkit-release.json";

/// The largest manifest relkit reads.
const READ_LIMIT: u64 = 2 * 1024 * 1024;

/// `release.directory` of the checkout at `root`.
pub struct Directory {
    pub path: PathBuf,
}

impl Directory {
    /// The directory `directory` names below `root`, refused outside it or through a link.
    pub fn new(root: &Path, directory: &str) -> Result<Directory> {
        let path = storage::inside(root, &root.join(directory)).map_err(Error::from)?;
        Ok(Directory { path })
    }

    /// The identity a receipt records for this destination: the fingerprint of the
    /// directory's path, as the platform spells it.
    pub fn identity(&self) -> Value {
        let spelled = Value::from(self.path.to_string_lossy().into_owned());
        Value::from(format!("directory:{}", canonical::fingerprint(&spelled)))
    }

    /// The publication of `tag`, if its folder exists; a folder without a valid manifest
    /// that agrees with its name is refused, never read around.
    pub fn release(&self, tag: &str) -> Result<Option<Published>> {
        let number = tag
            .strip_prefix('v')
            .and_then(|version| Version::parse(version).ok())
            .ok_or_else(|| {
                refused(format!(
                    "invalid release directory tag {}; expected vMAJOR.MINOR.PATCH",
                    crate::text::pystr::repr(tag)
                ))
            })?;
        let folder = storage::inside(&self.path, &self.path.join(tag)).map_err(Error::from)?;
        if !folder.exists() {
            return Ok(None);
        }
        let manifest = storage::checked(&folder.join(MANIFEST)).map_err(Error::from)?;
        let readable = std::fs::metadata(&manifest)
            .is_ok_and(|metadata| metadata.is_file() && metadata.len() <= READ_LIMIT);
        if !readable {
            return Err(refused(format!(
                "release directory {} has no valid publication manifest ({MANIFEST}); inspect \
                 it, a publication is never rewritten",
                folder.display()
            )));
        }
        let record = read_json(&manifest)?;
        let agrees = record.get("schema") == Some(&json!(1))
            && record.get("tag").and_then(Value::as_str) == Some(tag)
            && record.get("version").and_then(Value::as_str) == Some(&number.to_string());
        if !agrees {
            return Err(refused(format!(
                "release directory manifest {} names a different tag or version than {tag}",
                manifest.display()
            )));
        }
        Ok(Some(Published {
            id: canonical::fingerprint(&record).into(),
            tag_name: tag.to_owned(),
            draft: false,
            prerelease: number.is_prerelease(),
            record,
        }))
    }

    /// Every publication in the directory: each folder named `v` and a version.
    pub fn releases(&self) -> Result<Vec<Published>> {
        if !self.path.exists() {
            return Ok(Vec::new());
        }
        let checked = storage::checked(&self.path).map_err(Error::from)?;
        let listing = std::fs::read_dir(&checked).map_err(|error| {
            refused(format!("{} could not be read: {error}", checked.display()))
        })?;
        let mut names = Vec::new();
        for entry in listing {
            let entry = entry.map_err(|error| {
                refused(format!("{} could not be read: {error}", checked.display()))
            })?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if name
                .strip_prefix('v')
                .is_some_and(|version| Version::parse(version).is_ok())
            {
                names.push(name);
            }
        }
        // The directory's own order differs between file systems; the reference takes
        // it as it comes, and sorting makes the first refusal the same on every host.
        names.sort();
        let mut releases = Vec::new();
        for name in names {
            releases.extend(self.release(&name)?);
        }
        Ok(releases)
    }
}

/// A JSON file relkit wrote, or a person put in its place, read as UTF-8.
pub fn read_json(path: &Path) -> Result<Value> {
    let text = std::fs::read_to_string(path)
        .map_err(|error| refused(format!("{} could not be read: {error}", path.display())))?;
    serde_json::from_str(&text)
        .map_err(|error| refused(format!("{} is not valid JSON: {error}", path.display())))
}

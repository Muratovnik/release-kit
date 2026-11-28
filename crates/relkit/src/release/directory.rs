//! The `directory` publisher: the publications an exact release directory holds, each
//! one a `v<version>` folder with its manifest, and the export that adds one
//! (`release/directory.py`). No hosting account and no network: what is on disk is what
//! is published.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use super::candidate::{copy_tree, inventory};
use super::repo::{Repo, TIMEOUT};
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

    /// Refuse a release directory Git does not ignore: an export there would be
    /// committed with the next change.
    pub fn preflight(&self, repo: &Repo) -> Result<()> {
        let probe = self.path.join("probe");
        let probe = probe.to_string_lossy();
        if repo
            .run("git", &["check-ignore", "--quiet", &probe], TIMEOUT)?
            .code
            != 0
        {
            return Err(refused(format!(
                "release.directory {} must be ignored by Git before preparation; add it to \
                 .gitignore",
                self.path.display()
            )));
        }
        Ok(())
    }

    /// The publication whose id is `identifier`: read from disk, so it cannot lag behind
    /// an export, and still the one recorded rather than whichever now has the tag.
    pub fn release_by_id(&self, identifier: &Value) -> Result<Option<Published>> {
        Ok(self
            .releases()?
            .into_iter()
            .find(|release| &release.id == identifier))
    }

    /// The files of the publication `identifier`, each as an uploaded asset with its
    /// position as its id.
    pub fn assets(&self, identifier: &Value) -> Result<Vec<Value>> {
        let release = self
            .release_by_id(identifier)?
            .ok_or_else(|| refused("published directory disappeared or changed"))?;
        let files = release.record["files"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        let mut assets = Vec::new();
        for (index, item) in files.into_iter().enumerate() {
            let mut asset = item.as_object().cloned().unwrap_or_default();
            asset.insert("id".into(), (index + 1).into());
            asset.insert("state".into(), "uploaded".into());
            assets.push(Value::Object(asset));
        }
        Ok(assets)
    }

    /// Refuse a publication of `plan` that is not exactly what its manifest records: the
    /// commit, the tag object, the folder's entries and every file.
    pub fn verify(&self, plan: &Value, release: &Published, tag_oid: &str) -> Result<()> {
        let tag = plan["tag"].as_str().unwrap_or_default();
        let record = &release.record;
        if record.get("sha") != plan.get("sha")
            || record.get("tag_oid").and_then(Value::as_str) != Some(tag_oid)
        {
            return Err(refused(format!(
                "published directory {} records a different source commit or tag object than \
                 this plan for {tag}",
                self.path.join(tag).display()
            )));
        }
        let folder = self.path.join(tag);
        let assets = storage::inside(&self.path, &folder.join("assets")).map_err(Error::from)?;
        let mut names = std::collections::BTreeSet::new();
        for entry in std::fs::read_dir(&folder)
            .map_err(|error| refused(format!("{} could not be read: {error}", folder.display())))?
        {
            let entry = entry.map_err(|error| {
                refused(format!("{} could not be read: {error}", folder.display()))
            })?;
            names.insert(entry.file_name().to_string_lossy().into_owned());
        }
        if names != [MANIFEST.to_owned(), "assets".to_owned()].into() {
            return Err(refused(format!(
                "published directory {} contains unexpected files; only {MANIFEST} and assets \
                 belong there",
                folder.display()
            )));
        }
        if Value::from(inventory(plan, &assets)?) != record["files"] {
            return Err(refused(format!(
                "published directory files changed under {}; a publication is never rewritten",
                assets.display()
            )));
        }
        Ok(())
    }

    /// Copy the file `name` the publication of `tag` holds to `destination`.
    pub fn download(&self, tag: &str, name: &str, destination: &Path) -> Result<()> {
        let source = storage::inside(&self.path, &self.path.join(tag).join("assets").join(name))
            .map_err(Error::from)?;
        std::fs::copy(&source, destination).map_err(|error| {
            refused(format!("{} could not be copied: {error}", source.display()))
        })?;
        Ok(())
    }

    /// Publish the prepared files in `directory` as the release of `plan`: staged beside
    /// the destination under a name of its manifest's fingerprint, then renamed into place
    /// in one step, so a reader finds the whole publication or none. An interrupted stage
    /// stays for inspection; an existing publication is never overwritten.
    pub fn export(
        &self,
        repo: &Repo,
        plan: &Value,
        directory: &Path,
        tag_oid: &str,
    ) -> Result<Published> {
        self.preflight(repo)?;
        let tag = plan["tag"].as_str().unwrap_or_default();
        let record = json!({
            "schema": 1,
            "tag": tag,
            "version": plan["version"],
            "sha": plan["sha"],
            "tag_oid": tag_oid,
            "notes": plan["notes"],
            "files": inventory(plan, directory)?,
        });
        std::fs::create_dir_all(&self.path).map_err(|error| {
            refused(format!(
                "{} could not be created: {error}",
                self.path.display()
            ))
        })?;
        let name = format!(".pending-{tag}-{}", canonical::fingerprint(&record));
        let staged = storage::inside(&self.path, &self.path.join(name)).map_err(Error::from)?;
        if staged.exists() {
            return Err(refused(format!(
                "retained export stage exists; inspect before retrying: {}",
                staged.display()
            )));
        }
        std::fs::create_dir(&staged).map_err(|error| {
            refused(format!(
                "{} could not be created: {error}",
                staged.display()
            ))
        })?;
        copy_tree(directory, &staged.join("assets"))?;
        super::state::save(&staged.join(MANIFEST), &record)?;
        if Value::from(inventory(plan, &staged.join("assets"))?) != record["files"] {
            return Err(refused("exported files changed during copy"));
        }
        let destination = storage::inside(&self.path, &self.path.join(tag)).map_err(Error::from)?;
        if destination.exists() {
            return Err(refused(format!(
                "release directory {} already exists; a publication is never overwritten, so \
                 publish a new version instead",
                destination.display()
            )));
        }
        std::fs::rename(&staged, &destination).map_err(|error| {
            refused(format!(
                "{} could not be moved into place: {error}",
                staged.display()
            ))
        })?;
        self.release(tag)?
            .ok_or_else(|| refused("published directory disappeared or changed"))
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

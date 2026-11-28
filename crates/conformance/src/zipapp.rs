//! The Python reference's zipapp, built from this source tree, for a case that sets
//! `fixture.zipapp`: a tree on the zipapp layout carries it as `.github/relkit.pyz`, and
//! the reference's own guard runs it.
//!
//! It holds what `tools/build_zipapp.py` puts in one: its entry point `__main__.py`, every
//! module of `src/releasekit` and the build metadata `releasekit/build.json`, which names
//! [`REPOSITORY`] as the repository its update downloads from. The members are deflated,
//! as the builder's are, though with the fixed codes alone, and the metadata carries no
//! authors or licence. The archive is the same for the same source on every system.

use std::path::{Path, PathBuf};

use crate::pack;

/// Where the zipapp lies in a tree on its layout.
pub const PATH: &str = ".github/relkit.pyz";

/// The entry point the reference's distribution check requires, byte for byte.
pub const ENTRYPOINT: &[u8] = b"from releasekit.cli import main\nraise SystemExit(main())\n";

/// The repository the zipapp's build metadata names: `https://github.com/` followed by
/// it is the address of its releases.
pub const REPOSITORY: &str = "example/release-kit";

/// The reference's package, relative to this crate.
const SOURCE: &str = "../../src/releasekit";

/// The zipapp's bytes: the entry point, each module in path order, then the metadata.
pub fn build() -> Result<Vec<u8>, String> {
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join(SOURCE);
    let mut modules = Vec::new();
    collect(&source, &mut modules)?;
    let mut members: Vec<(String, Vec<u8>)> = Vec::with_capacity(modules.len() + 2);
    members.push(("__main__.py".to_owned(), ENTRYPOINT.to_vec()));
    for path in modules {
        let relative = path
            .strip_prefix(source.parent().unwrap_or(&source))
            .map_err(|_| format!("{} is outside the package", path.display()))?;
        let name: Vec<String> = relative
            .components()
            .map(|part| part.as_os_str().to_string_lossy().into_owned())
            .collect();
        let bytes = std::fs::read(&path)
            .map_err(|error| format!("cannot read {}: {error}", path.display()))?;
        members.push((name.join("/"), bytes));
    }
    let version = members
        .iter()
        .find(|(name, _)| name == "releasekit/__init__.py")
        .and_then(|(_, bytes)| declared_version(&String::from_utf8_lossy(bytes)))
        .ok_or("the reference's releasekit/__init__.py declares no __version__")?;
    let metadata = serde_json::json!({
        "repository": REPOSITORY,
        "schema": 1,
        "version": version,
    });
    members.push((
        "releasekit/build.json".to_owned(),
        format!("{metadata}\n").into_bytes(),
    ));
    let listed: Vec<(&str, &[u8], u32)> = members
        .iter()
        .map(|(name, bytes)| (name.as_str(), bytes.as_slice(), 0o644))
        .collect();
    pack::deflated_zip(&listed)
}

/// The version `__version__ = "X.Y.Z"` declares in `source`.
fn declared_version(source: &str) -> Option<String> {
    source.lines().find_map(|line| {
        let rest = line.strip_prefix("__version__")?.trim_start();
        let rest = rest.strip_prefix('=')?.trim();
        Some(rest.trim_matches(['"', '\'']).to_owned())
    })
}

/// Write the zipapp into the tree at `root`.
pub fn write(root: &Path) -> Result<(), String> {
    let bytes = build()?;
    let path = root.join(PATH);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("cannot create {}: {error}", parent.display()))?;
    }
    std::fs::write(&path, bytes)
        .map_err(|error| format!("cannot write {}: {error}", path.display()))
}

/// Every `.py` file below `directory`, sorted, without the interpreter's caches.
fn collect(directory: &Path, found: &mut Vec<PathBuf>) -> Result<(), String> {
    let mut entries: Vec<PathBuf> = std::fs::read_dir(directory)
        .map_err(|error| format!("cannot read {}: {error}", directory.display()))?
        .map(|entry| entry.map(|entry| entry.path()))
        .collect::<Result<_, _>>()
        .map_err(|error| format!("cannot read {}: {error}", directory.display()))?;
    entries.sort();
    for path in entries {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        if path.is_dir() {
            if name != "__pycache__" {
                collect(&path, found)?;
            }
        } else if name.ends_with(".py") {
            found.push(path);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_zipapp_starts_with_its_entry_point_and_holds_the_cli_and_its_metadata() {
        let bytes = super::build().expect("built");
        assert_eq!(&bytes[..4], b"PK\x03\x04");
        // The names are readable in the archive; the members are not.
        let text = String::from_utf8_lossy(&bytes);
        assert!(text.contains("__main__.py"));
        assert!(text.contains("releasekit/cli.py"));
        assert!(text.contains("releasekit/build.json"));
        assert!(!text.contains("__pycache__"));
        assert!(!text.contains("from releasekit.cli import main"));
        assert_eq!(
            super::build().expect("built again"),
            bytes,
            "the same source, the same bytes"
        );
    }

    #[test]
    fn the_declared_version_is_read_with_either_quote() {
        assert_eq!(
            super::declared_version("\"\"\"Doc.\"\"\"\n\n__version__ = \"0.37.0\"\n").as_deref(),
            Some("0.37.0")
        );
        assert_eq!(
            super::declared_version("__version__='1.2.3'\n").as_deref(),
            Some("1.2.3")
        );
        assert_eq!(super::declared_version("version = 1\n"), None);
    }
}

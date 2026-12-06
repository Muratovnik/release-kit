//! The zipapp a case that sets `fixture.zipapp` puts in its tree as `.github/relkit.pyz`.
//!
//! Against the Rust implementation (`RELKIT_CONFORMANCE_LEDGER=rust`) it is [`stub`]: a
//! literal archive no Python file is read for, since that implementation judges a tree on
//! the zipapp layout statically and never runs the zipapp. Against the Python reference,
//! whose own guard runs it, it is [`from_source`]: the reference's zipapp built from this
//! source tree.
//!
//! Both hold what `tools/build_zipapp.py` puts in one: the entry point `__main__.py`, the
//! modules of `releasekit/` and the build metadata `releasekit/build.json`, which names
//! [`REPOSITORY`] as the repository its update downloads from. The members are deflated,
//! as the builder's are, though with the fixed codes alone, and the metadata carries no
//! authors or licence. The archive is the same for the same members on every system.

use std::path::{Path, PathBuf};

use crate::ledger::LEDGER;
use crate::pack;

/// Where the zipapp lies in a tree on its layout.
pub const PATH: &str = ".github/relkit.pyz";

/// The entry point the reference's distribution check requires, byte for byte.
pub const ENTRYPOINT: &[u8] = b"from releasekit.cli import main\nraise SystemExit(main())\n";

/// The repository the zipapp's build metadata names: `https://github.com/` followed by
/// it is the address of its releases.
pub const REPOSITORY: &str = "example/release-kit";

/// The version the stub declares: the Python implementation's last release line, so a
/// case judges it as a current zipapp, as it judges the one built from source.
pub const STUB_VERSION: &str = "0.37.1";

/// The reference's package, relative to this crate.
const SOURCE: &str = "../../src/releasekit";

/// The zipapp for the ledger the suite runs with: the stub for `rust`, else the
/// reference's own.
pub fn build() -> Result<Vec<u8>, String> {
    if std::env::var_os(LEDGER).is_some_and(|ledger| ledger == "rust") {
        stub()
    } else {
        from_source()
    }
}

/// A release-kit zipapp written here, member for member: the entry point, a package that
/// declares [`STUB_VERSION`] and a command line that runs nothing but says so.
pub fn stub() -> Result<Vec<u8>, String> {
    let package = format!(
        "\"\"\"The conformance suite's stand-in for the release-kit package.\"\"\"\n\n\
         __version__ = \"{STUB_VERSION}\"\n"
    );
    let cli = "def main():\n    \
               return \"this zipapp is the conformance suite's stand-in and runs nothing\"\n";
    packed(
        vec![
            ("__main__.py".to_owned(), ENTRYPOINT.to_vec()),
            ("releasekit/__init__.py".to_owned(), package.into_bytes()),
            ("releasekit/cli.py".to_owned(), cli.as_bytes().to_vec()),
        ],
        STUB_VERSION,
    )
}

/// The reference's zipapp: the entry point, each module of `src/releasekit` in path
/// order, then the metadata.
pub fn from_source() -> Result<Vec<u8>, String> {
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
    packed(members, &version)
}

/// `members` followed by the build metadata naming `version`, as one archive.
fn packed(mut members: Vec<(String, Vec<u8>)>, version: &str) -> Result<Vec<u8>, String> {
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
    use std::io::Read;

    /// The stub's members by name, read back from the archive.
    fn members(bytes: &[u8]) -> Vec<(String, Vec<u8>)> {
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).expect("a zip");
        (0..archive.len())
            .map(|index| {
                let mut entry = archive.by_index(index).expect("an entry");
                let mut content = Vec::new();
                entry.read_to_end(&mut content).expect("readable");
                (entry.name().expect("a name").into_owned(), content)
            })
            .collect()
    }

    #[test]
    fn the_stub_is_a_release_kit_zipapp_of_the_last_python_line_and_the_same_every_time() {
        let bytes = super::stub().expect("built");
        assert_eq!(&bytes[..4], b"PK\x03\x04");
        let members = members(&bytes);
        let names: Vec<&str> = members.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(
            names,
            [
                "__main__.py",
                "releasekit/__init__.py",
                "releasekit/cli.py",
                "releasekit/build.json"
            ]
        );
        assert_eq!(members[0].1, super::ENTRYPOINT);
        let package = String::from_utf8(members[1].1.clone()).expect("UTF-8");
        assert_eq!(
            package.matches("__version__").count(),
            1,
            "exactly one version: {package}"
        );
        assert_eq!(
            super::declared_version(&package).as_deref(),
            Some(super::STUB_VERSION)
        );
        let metadata: serde_json::Value =
            serde_json::from_slice(&members[3].1).expect("JSON metadata");
        assert_eq!(
            metadata,
            serde_json::json!({
                "repository": super::REPOSITORY,
                "schema": 1,
                "version": super::STUB_VERSION,
            })
        );
        assert_eq!(super::stub().expect("built again"), bytes);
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

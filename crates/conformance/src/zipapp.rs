//! The zipapp a case that sets `fixture.zipapp` puts in its tree as `.github/relkit.pyz`:
//! a tree on the layout of release-kit 0.37.x and earlier, which `relkit` still
//! recognizes and moves to the pin layout.
//!
//! It is [`stub`], a literal archive: `relkit` judges a tree on the zipapp layout
//! statically and never runs the zipapp. It holds what the 0.37.x builder put in one:
//! the entry point `__main__.py`, the package `releasekit/` and the build metadata
//! `releasekit/build.json`, which names [`REPOSITORY`] as the repository its update
//! downloads from. The members are deflated, as the builder's were, though with the
//! fixed codes alone, and the metadata carries no authors or licence. The archive is the
//! same on every system.

use std::path::Path;

use crate::pack;

/// Where the zipapp lies in a tree on its layout.
pub const PATH: &str = ".github/relkit.pyz";

/// The entry point every zipapp of the 0.37.x line carried, byte for byte.
pub const ENTRYPOINT: &[u8] = b"from releasekit.cli import main\nraise SystemExit(main())\n";

/// The repository the zipapp's build metadata names: `https://github.com/` followed by
/// it is the address of its releases.
pub const REPOSITORY: &str = "example/release-kit";

/// The version the stub declares: the last release line of the zipapp layout, so a case
/// judges it as a current zipapp.
pub const STUB_VERSION: &str = "0.37.1";

/// A release-kit zipapp written here, member for member: the entry point, a package that
/// declares [`STUB_VERSION`], a command line that runs nothing but says so, and the build
/// metadata naming the same version.
pub fn stub() -> Result<Vec<u8>, String> {
    let package = format!(
        "\"\"\"The conformance suite's stand-in for the release-kit package.\"\"\"\n\n\
         __version__ = \"{STUB_VERSION}\"\n"
    );
    let cli = "def main():\n    \
               return \"this zipapp is the conformance suite's stand-in and runs nothing\"\n";
    let metadata = serde_json::json!({
        "repository": REPOSITORY,
        "schema": 1,
        "version": STUB_VERSION,
    });
    let members: [(&str, Vec<u8>); 4] = [
        ("__main__.py", ENTRYPOINT.to_vec()),
        ("releasekit/__init__.py", package.into_bytes()),
        ("releasekit/cli.py", cli.as_bytes().to_vec()),
        (
            "releasekit/build.json",
            format!("{metadata}\n").into_bytes(),
        ),
    ];
    let listed: Vec<(&str, &[u8], u32)> = members
        .iter()
        .map(|(name, bytes)| (*name, bytes.as_slice(), 0o644))
        .collect();
    pack::deflated_zip(&listed)
}

/// Write the zipapp into the tree at `root`.
pub fn write(root: &Path) -> Result<(), String> {
    let bytes = stub()?;
    let path = root.join(PATH);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("cannot create {}: {error}", parent.display()))?;
    }
    std::fs::write(&path, bytes)
        .map_err(|error| format!("cannot write {}: {error}", path.display()))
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
        assert!(
            package.contains("\n__version__ = \"0.37.1\"\n"),
            "the version of the last zipapp line: {package}"
        );
        let metadata: serde_json::Value =
            serde_json::from_slice(&members[3].1).expect("JSON metadata");
        assert_eq!(
            metadata,
            serde_json::json!({
                "repository": "example/release-kit",
                "schema": 1,
                "version": "0.37.1",
            })
        );
        assert_eq!(super::stub().expect("built again"), bytes);
    }
}

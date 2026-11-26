//! The version relkit reports, read from the one place the project declares it.
//!
//! `src/releasekit/__init__.py` holds `__version__ = "X.Y.Z"`, which packaging and
//! `tools/set_version.py` already treat as the source; this build takes it from there
//! as `RELKIT_VERSION` instead of declaring a second copy.

use std::path::Path;

fn main() {
    let declared = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../src/releasekit/__init__.py");
    println!("cargo::rerun-if-changed={}", declared.display());
    let text = std::fs::read_to_string(&declared)
        .unwrap_or_else(|error| panic!("cannot read {}: {error}", declared.display()));
    let version = text
        .lines()
        .find_map(|line| {
            let value = line.strip_prefix("__version__ = \"")?;
            value.strip_suffix('"')
        })
        .unwrap_or_else(|| panic!("{} declares no __version__", declared.display()));
    assert!(
        !version.is_empty()
            && version
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || ".-+".contains(c)),
        "{} declares an unexpected version {version:?}",
        declared.display()
    );
    println!("cargo::rustc-env=RELKIT_VERSION={version}");
}

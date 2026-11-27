//! The pin layout a tree on the native relkit carries, for a case that sets
//! `fixture.pin_layout`: `.github/relkit.pin` naming the release archive the suite's
//! mirror serves for this host, the native implementation's sh wrapper as
//! `.github/relkit`, and a stand-in for `.github/relkit.ps1`.
//!
//! The wrapper is the native implementation's own file, read from its crate, so a case
//! runs exactly what a tree would carry. The PowerShell wrapper does not exist yet; its
//! stand-in is only ever hashed as a guarded input, never run.

use std::path::Path;

use crate::pack::Packed;

/// The pin, the sh wrapper and the PowerShell wrapper, relative to the tree's root.
pub const PIN: &str = ".github/relkit.pin";
pub const SH_WRAPPER: &str = ".github/relkit";
pub const PS1_WRAPPER: &str = ".github/relkit.ps1";

/// The version the fixture's pin names: no published release has it.
pub const VERSION: &str = "0.0.0-conformance";

/// The native implementation's sh wrapper, relative to this crate.
const SH_WRAPPER_SOURCE: &str = "../relkit/src/wrappers/relkit.sh";

/// The pin naming `packed` for this host, with a canonical address that does not
/// resolve: a case reaches the mirror through `RELKIT_DOWNLOAD_URL`.
pub fn pin_text(packed: &Packed) -> String {
    format!(
        "# relkit pin: written by `relkit update`; review a change like code.\n\
         # .github/relkit and .github/relkit.ps1 read it.\n\
         format 1\n\
         version {VERSION}\n\
         url https://example.invalid/release-kit/releases/download/v{VERSION}\n\
         {}\n",
        packed.asset_line()
    )
}

/// Write the layout below `root`, the sh wrapper with mode 0755 where files have one.
pub fn write(root: &Path, packed: &Packed) -> Result<(), String> {
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join(SH_WRAPPER_SOURCE);
    let wrapper = std::fs::read(&source)
        .map_err(|error| format!("cannot read the sh wrapper {}: {error}", source.display()))?;
    let pin = pin_text(packed);
    let files: [(&str, &[u8]); 3] = [
        (PIN, pin.as_bytes()),
        (SH_WRAPPER, &wrapper),
        (
            PS1_WRAPPER,
            b"# A stand-in for the PowerShell wrapper: hashed as a guarded input, never run.\n",
        ),
    ];
    for (relative, bytes) in files {
        let path = root.join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|error| format!("cannot create {}: {error}", parent.display()))?;
        }
        std::fs::write(&path, bytes)
            .map_err(|error| format!("cannot write {}: {error}", path.display()))?;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let path = root.join(SH_WRAPPER);
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))
            .map_err(|error| format!("cannot make {} executable: {error}", path.display()))?;
    }
    Ok(())
}

//! The pin layout a tree on the native relkit carries, for a case that sets
//! `fixture.pin_layout`: `.github/relkit.pin` naming the release archive the suite's
//! mirror serves for this host, and the native implementation's wrappers as
//! `.github/relkit` (sh) and `.github/relkit.ps1` (PowerShell).
//!
//! The wrappers are the native implementation's own files, read from its crate, so a
//! case runs exactly what a tree would carry.

use std::path::Path;

use crate::pack::Packed;

/// The pin, the sh wrapper and the PowerShell wrapper, relative to the tree's root.
pub const PIN: &str = ".github/relkit.pin";
pub const SH_WRAPPER: &str = ".github/relkit";
pub const PS1_WRAPPER: &str = ".github/relkit.ps1";

/// The version the fixture's pin names: no published release has it.
pub const VERSION: &str = "0.0.0-conformance";

/// The native implementation's wrappers, relative to this crate.
pub const SH_WRAPPER_SOURCE: &str = "../relkit/src/wrappers/relkit.sh";
pub const PS1_WRAPPER_SOURCE: &str = "../relkit/src/wrappers/relkit.ps1";

/// The same two wrappers, built into the program, for one that runs where this crate's
/// sources are not: the candidate smoke runs from a downloaded build of itself.
pub const SH_WRAPPER_BYTES: &[u8] = include_bytes!("../../relkit/src/wrappers/relkit.sh");
pub const PS1_WRAPPER_BYTES: &[u8] = include_bytes!("../../relkit/src/wrappers/relkit.ps1");

/// The bytes of the native implementation's wrapper at `source`, one of the two above.
pub fn wrapper(source: &str) -> Result<Vec<u8>, String> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(source);
    std::fs::read(&path)
        .map_err(|error| format!("cannot read the wrapper {}: {error}", path.display()))
}

/// The pin naming `packed` for this host, with a canonical address that does not
/// resolve: a case reaches the mirror through `RELKIT_DOWNLOAD_URL`.
pub fn pin_text(packed: &Packed) -> String {
    pin_text_for(VERSION, std::slice::from_ref(packed))
}

/// The pin of `version` naming each archive of `packed`, with the same unresolvable
/// canonical address.
pub fn pin_text_for(version: &str, packed: &[Packed]) -> String {
    let mut text = format!(
        "# relkit pin: written by `relkit update`; review a change like code.\n\
         # .github/relkit and .github/relkit.ps1 read it.\n\
         format 1\n\
         version {version}\n\
         url https://example.invalid/release-kit/releases/download/v{version}\n"
    );
    for archive in packed {
        text.push_str(&archive.asset_line());
        text.push('\n');
    }
    text
}

/// Write the layout below `root`, the sh wrapper with mode 0755 where files have one.
pub fn write(root: &Path, packed: &Packed) -> Result<(), String> {
    let sh = wrapper(SH_WRAPPER_SOURCE)?;
    let ps1 = wrapper(PS1_WRAPPER_SOURCE)?;
    let pin = pin_text(packed);
    let files: [(&str, &[u8]); 3] = [
        (PIN, pin.as_bytes()),
        (SH_WRAPPER, &sh),
        (PS1_WRAPPER, &ps1),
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

//! `cargo xtask engines`: the pinned engines, provisioned into the engine cache, where
//! the conformance cases that provision an engine from a local source copy their
//! official archives from. A verified cache is reused, so a second run downloads
//! nothing.

use std::path::{Path, PathBuf};

use relkit::engines::download::Network;
use relkit::engines::provision::{self, Notices, Overrides, Provisioning};
use relkit::engines::{PINS, Pin};
use relkit::fault::Fault;
use relkit::process;
use relkit::storage::CacheSettings;

/// How a tool is provisioned here: from the environment's cache and proxy, downloading a
/// missing archive. An operator's override (`RELKIT_BETTERLEAKS` and the like) is not
/// used: the cases need the pinned archive in the cache, not an executable elsewhere.
pub fn provisioning(command: &'static str) -> Provisioning {
    Provisioning {
        overrides: Overrides::default(),
        cache: CacheSettings::from_env(),
        allow_download: true,
        network: Network::from_env(),
        notices: Notices::to(move |line| eprintln!("xtask {command}: {line}")),
    }
}

/// The verified executable of `pin`, provisioned for the repository at `root`.
pub fn provisioned(pin: &Pin, root: &Path, command: &'static str) -> Result<PathBuf, Fault> {
    provision::resolve(pin, root, &provisioning(command), process::interrupts())
}

pub fn run(root: &Path) -> i32 {
    for pin in &PINS {
        match provisioned(pin, root, "engines") {
            Ok(executable) => println!("{}", executable.display()),
            Err(fault) => {
                eprintln!("xtask engines: {}: {fault}", pin.name);
                return 1;
            }
        }
    }
    0
}

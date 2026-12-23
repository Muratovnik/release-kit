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

/// The verified executable of `pin`, provisioned for the repository at `root` into the
/// engine cache the environment names.
fn provisioned(pin: &Pin, root: &Path, command: &'static str) -> Result<PathBuf, Fault> {
    provision::resolve(pin, root, &provisioning(command), process::interrupts())
}

/// The verified executable of `pin`, a tool of the gates, from its [`gate_cache`].
pub fn gate_tool(pin: &Pin, root: &Path, command: &'static str) -> Result<PathBuf, Fault> {
    let mut provisioning = provisioning(command);
    provisioning.cache = gate_cache(pin, root, provisioning.cache)?;
    provision::resolve(pin, root, &provisioning, process::interrupts())
}

/// The engine cache for `pin`, a tool only this repository's gates run: the one the
/// environment names, or the project's own `.cache/release-kit/` when relkit may not
/// write to that one and it lacks the tool. Nothing is written to an external cache the
/// operator did not approve, and a shared `RELKIT_CACHE_DIR` does not stop the gates.
fn gate_cache(pin: &Pin, root: &Path, configured: CacheSettings) -> Result<CacheSettings, Fault> {
    if !configured.unapproved_external(root)? {
        return Ok(configured);
    }
    let directory = configured.cache_root(root).join(pin.name).join(pin.version);
    // Both files, since a missing executable would have to be unpacked there.
    let held = pin
        .asset(relkit::engines::platform())
        .is_some_and(|asset| directory.join(asset.filename).is_file())
        && directory.join(pin.executable()).is_file();
    Ok(if held {
        configured
    } else {
        CacheSettings::default()
    })
}

/// Where the conformance cases copy the official archives from, as they look for it:
/// `RELKIT_CONFORMANCE_ENGINES` (`named`), else the engine cache. Refused, naming what is
/// missing, unless it holds every pinned archive: the cases that need one would fail only
/// after minutes of tests. It is only read.
pub fn archives(
    root: &Path,
    named: Option<PathBuf>,
    configured: &CacheSettings,
) -> Result<PathBuf, String> {
    let source = match named {
        Some(named) => root.join(named),
        None => configured.cache_root(root),
    };
    let platform = relkit::engines::platform();
    let missing: Vec<&str> = PINS
        .iter()
        .filter_map(|pin| Some((pin, pin.asset(platform)?)))
        .filter(|(pin, asset)| {
            !source
                .join(pin.name)
                .join(pin.version)
                .join(asset.filename)
                .is_file()
        })
        .map(|(_, asset)| asset.filename)
        .collect();
    if missing.is_empty() {
        return Ok(source);
    }
    Err(format!(
        "the conformance cases need the engine archives {}, which {} lacks: run `cargo xtask \
         engines`, or name a directory that holds them in RELKIT_CONFORMANCE_ENGINES, which is \
         only read (RELKIT_CACHE_DIR chooses the cache)",
        missing.join(", "),
        source.display()
    ))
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::notices::CARGO_ABOUT;

    fn directory() -> (tempfile::TempDir, PathBuf) {
        let directory = tempfile::tempdir().expect("a directory");
        let path = dunce::canonicalize(directory.path()).expect("canonical");
        (directory, path)
    }

    fn hold(cache: &Path, pin: &Pin, executable: bool) {
        let directory = cache.join(pin.name).join(pin.version);
        std::fs::create_dir_all(&directory).expect("a tool directory");
        let asset = pin.asset(relkit::engines::platform()).expect("an asset");
        std::fs::write(directory.join(asset.filename), "archive").expect("an archive");
        if executable {
            std::fs::write(directory.join(pin.executable()), "tool").expect("an executable");
        }
    }

    #[test]
    fn a_shared_cache_nobody_approved_is_read_but_never_written_for_a_gate() {
        let (_project, root) = directory();
        let (_shared, shared) = directory();
        let chosen = |cache: Option<&Path>, approved: Option<&Path>| {
            let settings = CacheSettings {
                cache_dir: cache.map(Path::to_path_buf),
                approved_external: approved.map(Path::to_path_buf),
            };
            gate_cache(&CARGO_ABOUT, &root, settings)
                .expect("a cache")
                .cache_root(&root)
        };
        let project = root.join(".cache").join("release-kit");

        assert_eq!(chosen(None, None), project);
        assert_eq!(chosen(Some(&shared), None), project);
        assert_eq!(chosen(Some(&shared), Some(&root)), project);
        assert_eq!(chosen(Some(&shared), Some(&shared)), shared);
        // An archive alone would still have to be unpacked there.
        hold(&shared, &CARGO_ABOUT, false);
        assert_eq!(chosen(Some(&shared), None), project);
        hold(&shared, &CARGO_ABOUT, true);
        assert_eq!(chosen(Some(&shared), None), shared);
        // Another cache inside the project stays the operator's choice.
        let other = root.join("other");
        assert_eq!(chosen(Some(&other), None), other);
    }

    #[test]
    fn missing_conformance_archives_are_named_before_any_gate() {
        let (_project, root) = directory();
        let (_shared, shared) = directory();
        let settings = CacheSettings {
            cache_dir: Some(shared.clone()),
            approved_external: None,
        };
        hold(&shared, &PINS[0], false);
        let refused = archives(&root, None, &settings).expect_err("two are missing");
        for pin in &PINS[1..] {
            let asset = pin.asset(relkit::engines::platform()).expect("an asset");
            assert!(refused.contains(asset.filename), "{refused}");
        }
        assert!(refused.contains("RELKIT_CONFORMANCE_ENGINES"), "{refused}");
        assert!(refused.contains("RELKIT_CACHE_DIR"), "{refused}");
        for pin in &PINS {
            hold(&shared, pin, false);
        }
        assert_eq!(archives(&root, None, &settings), Ok(shared.clone()));
        assert_eq!(
            archives(&root, Some(shared.clone()), &CacheSettings::default()),
            Ok(shared)
        );
    }
}

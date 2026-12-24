//! Where Betterleaks keeps the machine code it compiles its regular expression engine
//! to. Compiling takes a quarter of a second or more, so a second run should find it.
//!
//! The library that does this (wasilibs' go-re2) takes the user's cache directory and
//! offers no option for another, and it panics when an entry cannot be stored: in a
//! sandbox that refuses the write, and on Windows when another first start is reading
//! the entry it is about to replace.
//!
//! So a run writes only to its own directory. After a successful one its cache is
//! published, complete and under the engine's version, as `relkit/engines/` in the
//! user's cache, beside relkit's binary cache, and later runs start from there. It is
//! never kept in the project: a repository could carry a file of that name, and
//! Betterleaks would run the machine code in it.
//!
//! On macOS only `HOME` moves that directory, and with it the user's Git configuration.
//! There the engine keeps the user's cache, which a rename replaces safely, and gets a
//! home of its own only when that cache refuses a write.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::binary_cache::{self, System};
use crate::engines::BETTERLEAKS;
use crate::storage;

/// The directory the library makes in the user's cache directory.
const LIBRARY: &str = "com.github.wasilibs";

/// What the environment of a run changes, and where its cache is published after it.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Plan {
    environment: Vec<(&'static str, OsString)>,
    publish: Option<PathBuf>,
}

impl Plan {
    /// The plan for a run on this system whose own directory is `runtime`.
    pub fn current(runtime: &Path) -> Plan {
        Plan::on(System::current(), |name| std::env::var_os(name), runtime)
    }

    fn on(system: System, variable: impl Fn(&str) -> Option<OsString>, runtime: &Path) -> Plan {
        let name = match system {
            System::Windows => "LOCALAPPDATA",
            System::Linux => "XDG_CACHE_HOME",
            System::MacOs => return Plan::on_macos(variable, runtime),
        };
        let shared = binary_cache::root_for(system, variable)
            .ok()
            .and_then(|builds| {
                let directory = format!("{}-{}", BETTERLEAKS.name, BETTERLEAKS.version);
                Some(builds.parent()?.join("engines").join(directory))
            });
        match shared {
            Some(shared) if shared.is_dir() && takes_writes(&shared) => Plan {
                environment: vec![(name, shared.into())],
                publish: None,
            },
            shared => Plan {
                environment: vec![(name, runtime.into())],
                publish: shared.filter(|shared| !shared.exists()),
            },
        }
    }

    fn on_macos(variable: impl Fn(&str) -> Option<OsString>, runtime: &Path) -> Plan {
        let Some(home) = variable("HOME").map(PathBuf::from) else {
            return Plan::default();
        };
        let caches = home.join("Library").join("Caches");
        // Without the library's directory it goes on uncached when it cannot make one.
        if !caches.join(LIBRARY).is_dir() || takes_writes(&caches) {
            return Plan::default();
        }
        let mut environment = vec![("HOME", runtime.into())];
        let configuration = home.join(".gitconfig");
        if variable("GIT_CONFIG_GLOBAL").is_none() && configuration.is_file() {
            environment.push(("GIT_CONFIG_GLOBAL", configuration.into()));
        }
        Plan {
            environment,
            publish: None,
        }
    }

    pub fn apply(&self, command: &mut Command) {
        command.envs(self.environment.iter().map(|(name, value)| (name, value)));
    }

    /// Publish what the run left in `runtime`. Of two first runs the later one's copy is
    /// dropped. The next run does without a cache that could not be published.
    pub fn publish(&self, runtime: &Path) {
        if let Some(shared) = &self.publish {
            let _ = published(&runtime.join(LIBRARY), shared);
        }
    }
}

/// Copy the library's directory `written` below `shared`, which appears complete.
fn published(written: &Path, shared: &Path) -> std::io::Result<()> {
    let versions: Vec<PathBuf> = std::fs::read_dir(written)?
        .map(|entry| entry.map(|entry| entry.path()))
        .collect::<Result<_, _>>()?;
    let parent = shared.parent().ok_or(std::io::ErrorKind::InvalidInput)?;
    std::fs::create_dir_all(parent)?;
    let staging = storage::make_unique_directory(parent, ".partial-")?;
    let copied = versions.iter().try_for_each(|version| {
        let name = version.file_name().unwrap_or_default();
        let target = staging.join(LIBRARY).join(name);
        std::fs::create_dir_all(&target)?;
        std::fs::read_dir(version)?.try_for_each(|entry| {
            let entry = entry?;
            std::fs::copy(entry.path(), target.join(entry.file_name())).map(|_| ())
        })
    });
    let moved = copied.and_then(|()| std::fs::rename(&staging, shared));
    if moved.is_err() {
        let _ = std::fs::remove_dir_all(&staging);
    }
    moved
}

/// Whether the library can store an entry below `cache`, a directory that holds its own:
/// there, and in the directory it keeps for each version of its runtime.
fn takes_writes(cache: &Path) -> bool {
    let library = cache.join(LIBRARY);
    let Ok(entries) = std::fs::read_dir(&library) else {
        return false;
    };
    let versions = entries.flatten().map(|entry| entry.path());
    takes_a_file(&library)
        && versions
            .filter(|path| path.is_dir())
            .all(|path| takes_a_file(&path))
}

/// Whether a file can be written in `directory`, renamed there and removed, which is what
/// the library does with each entry.
fn takes_a_file(directory: &Path) -> bool {
    let name = format!(".relkit-probe-{}", std::process::id());
    let (written, renamed) = (directory.join(format!("{name}.tmp")), directory.join(&name));
    let moved = std::fs::write(&written, b"probe")
        .and_then(|()| std::fs::rename(&written, &renamed))
        .is_ok();
    let left = if moved { renamed } else { written };
    std::fs::remove_file(left).is_ok() && moved
}

#[cfg(test)]
mod tests {
    use super::*;

    const ENTRY: &str = "com.github.wasilibs/wazero-v0/entry";

    /// A home directory and a run's directory with the cache a first run writes.
    struct Machine {
        directory: tempfile::TempDir,
    }

    impl Machine {
        fn new() -> Machine {
            let directory = tempfile::tempdir().expect("directory");
            let machine = Machine { directory };
            store(&machine.runtime().join(ENTRY));
            machine
        }

        fn home(&self) -> PathBuf {
            self.directory.path().join("home")
        }

        fn runtime(&self) -> PathBuf {
            self.directory.path().join("runtime")
        }

        fn plan(&self, system: System) -> Plan {
            let home = self.home();
            let variable = |name: &str| match name {
                "HOME" | "LOCALAPPDATA" => Some(home.clone().into_os_string()),
                _ => None,
            };
            Plan::on(system, variable, &self.runtime())
        }
    }

    fn store(entry: &Path) {
        std::fs::create_dir_all(entry.parent().expect("a parent")).expect("a cache");
        std::fs::write(entry, "machine code").expect("an entry");
    }

    /// `action` while nothing can be written in `directory`.
    fn refusing<T>(directory: &Path, action: impl FnOnce() -> T) -> T {
        #[cfg(windows)]
        let refuse = |refused: bool| {
            // Everyone, by its identifier, which no language of Windows renames.
            let arguments: &[&str] = if refused {
                &["/deny", "*S-1-1-0:(OI)(CI)(W)"]
            } else {
                &["/remove:d", "*S-1-1-0"]
            };
            let output = Command::new("icacls")
                .arg(directory)
                .args(arguments)
                .output()
                .expect("icacls");
            assert!(output.status.success(), "{output:?}");
        };
        #[cfg(unix)]
        let refuse = |refused: bool| {
            use std::os::unix::fs::PermissionsExt;
            let mode = if refused { 0o500 } else { 0o700 };
            std::fs::set_permissions(directory, std::fs::Permissions::from_mode(mode))
                .expect("permissions");
        };
        refuse(true);
        let result = action();
        refuse(false);
        result
    }

    #[test]
    fn a_first_run_writes_to_its_own_directory_and_the_next_starts_from_its_cache() {
        for (system, name, base) in [
            (System::Windows, "LOCALAPPDATA", "relkit/engines"),
            (System::Linux, "XDG_CACHE_HOME", ".cache/relkit/engines"),
        ] {
            let machine = Machine::new();
            let shared = base
                .split('/')
                .fold(machine.home(), |path, part| path.join(part))
                .join(format!("betterleaks-{}", BETTERLEAKS.version));
            let first = machine.plan(system);
            assert_eq!(first.environment, [(name, machine.runtime().into())]);
            // Another first run, which found no cache either.
            let second = machine.plan(system);

            first.publish(&machine.runtime());
            assert!(shared.join(ENTRY).is_file(), "{system:?}");
            std::fs::write(machine.runtime().join(ENTRY), "later").expect("an entry");
            second.publish(&machine.runtime());
            let kept = std::fs::read_to_string(shared.join(ENTRY)).expect("the entry");
            assert_eq!(kept, "machine code");
            let beside = std::fs::read_dir(shared.parent().expect("a parent"));
            assert_eq!(beside.expect("a listing").count(), 1);

            let next = Plan {
                environment: vec![(name, shared.into())],
                publish: None,
            };
            assert_eq!(machine.plan(system), next);
        }
    }

    /// A sandboxed audit stopped with Betterleaks's panic: the cache was there and refused
    /// the write.
    #[test]
    fn a_cache_that_refuses_a_write_is_not_used() {
        let machine = Machine::new();
        let first = machine.plan(System::Windows);
        first.publish(&machine.runtime());
        let shared = first.publish.expect("a cache to publish");
        let version = shared.join(LIBRARY).join("wazero-v0");
        let plan = refusing(&version, || machine.plan(System::Windows));
        let own = Plan {
            environment: vec![("LOCALAPPDATA", machine.runtime().into())],
            publish: None,
        };
        assert_eq!(plan, own);
        assert_ne!(machine.plan(System::Windows), own);
        assert_eq!(std::fs::read_dir(&version).expect("a listing").count(), 1);
    }

    #[test]
    fn on_macos_only_a_cache_that_refuses_a_write_moves_the_home() {
        let machine = Machine::new();
        assert_eq!(machine.plan(System::MacOs), Plan::default());
        let entry = machine.home().join("Library").join("Caches").join(ENTRY);
        store(&entry);
        assert_eq!(machine.plan(System::MacOs), Plan::default());

        let configuration = machine.home().join(".gitconfig");
        std::fs::write(&configuration, "").expect("a configuration");
        let version = entry.parent().expect("a parent");
        let plan = refusing(version, || machine.plan(System::MacOs));
        assert_eq!(
            plan.environment,
            [
                ("HOME", machine.runtime().into_os_string()),
                ("GIT_CONFIG_GLOBAL", configuration.into()),
            ]
        );
    }
}

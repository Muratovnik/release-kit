//! The temporary directory the gates run with.
//!
//! What a temporary directory is differs by machine, and a gate that depends on it fails
//! minutes into the tests with a message about something else. So the check looks at the
//! system's directory first, and refuses one it cannot write to, one that does not keep a
//! file's mode, as a Windows drive mounted in WSL without metadata does not, and one
//! inside somebody's repository.
//!
//! The gates then get a directory of their own in it, below a repository with a pin this
//! module makes. A check may keep its temporary files inside a project, where Git and a
//! `relkit` find that project above every fixture. A test that takes for granted that
//! nothing is there fails in every run of the check, not only in such a place.

use std::path::{Path, PathBuf};
use std::process::Command;

use relkit::pin::PIN_PATH;
use tempfile::TempDir;

/// Names short enough to leave the fixtures room below Windows' path limit.
const PREFIX: &str = "rk-";
const GIVEN: &str = "t";

/// The gates' temporary directory, removed with everything in it when dropped.
#[derive(Debug)]
pub struct Temporary {
    path: PathBuf,
    directory: TempDir,
}

impl Temporary {
    /// The directory for the gates in `system`, which must have no link in its path; the
    /// error says what is wrong with `system` and how to name another.
    pub fn create(system: &Path) -> Result<Temporary, String> {
        let refused = |reason: String| {
            format!(
                "the temporary directory {} {reason}; name another in {}",
                system.display(),
                if cfg!(windows) {
                    "TEMP and TMP"
                } else {
                    "TMPDIR"
                }
            )
        };
        if let Some(repository) = repository_above(system) {
            return Err(refused(format!(
                "is inside the Git repository {}, whose settings the tests would meet",
                repository.display()
            )));
        }
        let unwritable = |error: std::io::Error| refused(format!("cannot be written to: {error}"));
        let directory = tempfile::Builder::new()
            .prefix(PREFIX)
            .tempdir_in(system)
            .map_err(unwritable)?;
        let path = directory.path().join(GIVEN);
        std::fs::create_dir(&path).map_err(unwritable)?;
        let probe = path.join("probe");
        std::fs::write(&probe, "").map_err(unwritable)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&probe, std::fs::Permissions::from_mode(0o755))
                .map_err(unwritable)?;
            let mode = std::fs::metadata(&probe)
                .map_err(unwritable)?
                .permissions()
                .mode();
            kept_mode(mode).map_err(refused)?;
        }
        std::fs::remove_file(&probe).map_err(unwritable)?;
        pinned_repository(directory.path())
            .map_err(|error| refused(format!("cannot hold a repository: {error}")))?;
        Ok(Temporary { path, directory })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Remove it, or say what stays and why.
    pub fn remove(self) -> Result<(), String> {
        let path = self.directory.path().to_path_buf();
        self.directory
            .close()
            .map_err(|error| format!("temporary files stay in {}: {error}", path.display()))
    }
}

/// Refuse `mode`, read back from a file whose mode was set to 0755.
#[cfg(unix)]
fn kept_mode(mode: u32) -> Result<(), String> {
    let kept = mode & 0o777;
    if kept == 0o755 {
        return Ok(());
    }
    Err(format!(
        "does not keep a file's mode: 0755 reads back as {kept:04o}, as on a Windows drive \
         mounted without metadata"
    ))
}

/// The nearest directory of `path` with a `.git`.
fn repository_above(path: &Path) -> Option<PathBuf> {
    path.ancestors()
        .find(|directory| std::fs::symlink_metadata(directory.join(".git")).is_ok())
        .map(Path::to_path_buf)
}

/// Make `directory` a repository whose tree has a pin. No build answers to this one, so
/// a `relkit` that hands its command to the pin above it fails.
fn pinned_repository(directory: &Path) -> Result<(), String> {
    let output = Command::new("git")
        .args(["init", "--quiet", "--template="])
        .current_dir(directory)
        .output()
        .map_err(|error| format!("git cannot be started: {error}"))?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).trim().to_owned());
    }
    let pin = directory.join(PIN_PATH);
    std::fs::create_dir_all(pin.parent().unwrap_or(directory))
        .and_then(|()| std::fs::write(&pin, "format 1\n"))
        .map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A directory outside every repository: these tests may themselves run below the
    /// one [`Temporary`] makes.
    fn outside() -> (TempDir, PathBuf) {
        let system = dunce::canonicalize(std::env::temp_dir()).expect("canonical");
        let base = match repository_above(&system) {
            Some(repository) => repository.parent().expect("a parent").to_path_buf(),
            None => system,
        };
        let directory = tempfile::tempdir_in(base).expect("directory");
        let path = directory.path().to_path_buf();
        (directory, path)
    }

    #[test]
    fn the_gates_get_a_directory_below_a_pinned_repository_and_leave_nothing() {
        let (_directory, system) = outside();
        let temporary = Temporary::create(&system).expect("a directory");
        let given = temporary.path().to_path_buf();
        assert_eq!(std::fs::read_dir(&given).expect("listed").count(), 0);
        let above = repository_above(&given).expect("a repository");
        assert_eq!(above.parent(), Some(system.as_path()));
        assert!(above.join(PIN_PATH).is_file());
        std::fs::write(given.join("left"), "by a test").expect("file");
        temporary.remove().expect("removed");
        assert_eq!(std::fs::read_dir(&system).expect("listed").count(), 0);
    }

    #[test]
    fn a_directory_inside_a_repository_is_refused_by_its_name() {
        let (_directory, system) = outside();
        let inner = system.join("project/tmp");
        std::fs::create_dir_all(&inner).expect("directories");
        // A linked worktree's `.git` is a file.
        std::fs::write(system.join("project/.git"), "gitdir: elsewhere\n").expect("gitfile");
        let refusal = Temporary::create(&inner).expect_err("refused");
        assert!(
            refusal.contains("is inside the Git repository"),
            "{refusal}"
        );
        assert!(refusal.contains("project"), "{refusal}");
        assert_eq!(std::fs::read_dir(&inner).expect("listed").count(), 0);
    }

    #[test]
    fn a_directory_that_cannot_be_written_to_is_refused() {
        let (_directory, system) = outside();
        let refusal = Temporary::create(&system.join("missing")).expect_err("refused");
        assert!(refusal.contains("cannot be written to"), "{refusal}");
    }

    #[cfg(unix)]
    #[test]
    fn a_directory_that_does_not_keep_a_mode_is_refused() {
        assert_eq!(kept_mode(0o100_755), Ok(()));
        let refusal = kept_mode(0o100_777).expect_err("refused");
        assert!(refusal.contains("0755 reads back as 0777"), "{refusal}");
    }
}

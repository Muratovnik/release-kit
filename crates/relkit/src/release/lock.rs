//! The repository-wide release lock, `release.lock` in the service directory: taking
//! it, giving it back, and removing one its owner left behind (`lockfile.py`).
//!
//! One lock serialises every action that writes release state. It is taken by creating
//! the file exclusively, with the owner's `{pid, tag, root, host, at}`, and it is never
//! taken over. It stays behind on purpose when owned commands could not be confirmed
//! stopped, or when it was replaced while held, and by accident when its owner dies.
//!
//! `release unlock` removes a lock only after proving that it names an owner this
//! checkout can read, taken for this root (and the named tag) on this host; that the
//! owner's PID runs no process here; that no receipt written under the lock records
//! unconfirmed cleanup or, where the platform does not end an owner's commands with it,
//! a stage left running; and that the lock's bytes did not change while it was checked.
//! It never signals a process.

use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde_json::{Map, Value, json};

use super::repo::Repo;
use super::versions::{READ_LIMIT, same_root, truthy};
use super::{Result, refused, shown, utc_now};
use crate::output::{self, Report};
use crate::storage;

/// Where the lock of the checkout `repo` reads is kept.
pub fn path(repo: &Repo) -> Result<PathBuf> {
    let service = storage::service_root(&repo.root, repo.cancel)?;
    Ok(service.join("release.lock"))
}

/// A lock this process took, given back with [`Lock::release`].
pub struct Lock {
    path: PathBuf,
    /// The file it created; a lock that is no longer this file is not removed.
    identity: Option<storage::Identity>,
}

/// Take the lock for `tag`, refusing with its recorded owner when another holds it.
pub fn acquire(repo: &Repo, tag: &str) -> Result<Lock> {
    let lock = path(repo)?;
    let parent = storage::checked(&lock)?
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_default();
    std::fs::create_dir_all(&parent).map_err(|error| shown_error(&parent, &error))?;
    let host = hostname().map_err(|error| {
        refused(format!(
            "this machine's name, which the release lock records, cannot be read: {error}"
        ))
    })?;
    let mut record = Map::new();
    record.insert("pid".into(), std::process::id().into());
    record.insert("tag".into(), tag.into());
    record.insert(
        "root".into(),
        repo.root.to_string_lossy().into_owned().into(),
    );
    record.insert("host".into(), host.into());
    record.insert("at".into(), utc_now().into());
    let mut file = match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&lock)
    {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
            return Err(refused(format!(
                "another release owns {}: {}; after a crash `relkit release unlock --root {}` \
                 removes it once it has proven that the owner and its commands are gone. A \
                 stopped PID alone is insufficient, so nothing here is removed automatically",
                lock.display(),
                describe(&lock),
                repo.root.display()
            )));
        }
        Err(error) => return Err(shown_error(&lock, &error)),
    };
    // A record that cannot be written leaves the lock in place: it was created, so no
    // other release may start, and its unreadable owner is refused by `unlock`.
    file.write_all(output::dumps(&Value::Object(record)).as_bytes())
        .map_err(|error| shown_error(&lock, &error))?;
    drop(file);
    Ok(Lock {
        identity: storage::identity(&lock).ok(),
        path: lock,
    })
}

impl Lock {
    /// Remove the lock, unless `retain` (owned commands may still run) or it is no
    /// longer the file this process created; then it stays, with a `lock_retained`
    /// warning and a line naming it.
    pub fn release(self, retain: bool, report: &mut Report) {
        let removed = !retain
            && self.identity.is_some()
            && storage::identity(&self.path).ok() == self.identity
            && storage::checked(&self.path)
                .is_ok_and(|checked| std::fs::remove_file(checked).is_ok());
        if removed {
            return;
        }
        report.warnings.push(json!({
            "code": "lock_retained",
            "path": self.path.to_string_lossy(),
            "message": "Verify owned commands and descendants before removing the retained \
                        release lock",
        }));
        let _ = writeln!(
            io::stderr(),
            "relkit release: lock retained; verify owned commands and descendants before \
             recovery: {}",
            self.path.display()
        );
    }
}

/// The recorded owner and whether its PID runs, for a refusal that names both.
fn describe(lock: &Path) -> String {
    let record = std::fs::read(lock)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok());
    let fields = record.as_ref().and_then(|record| {
        let record = record.as_object()?;
        Some((record.get("pid")?, record.get("tag")?, record.get("root")?))
    });
    let Some((pid, tag, root)) = fields else {
        return "its recorded owner is unreadable".into();
    };
    let liveness = match pid.as_u64().and_then(process_alive) {
        Some(true) => "a process with this PID is running",
        Some(false) => "no process with this PID is running",
        None => "PID liveness could not be checked",
    };
    format!(
        "pid {} ({liveness}), tag {}, root {}",
        shown(pid),
        shown(tag),
        shown(root)
    )
}

/// Remove the lock if its owner and that owner's commands are provably gone, and say
/// what was proven; refuse with the unmet condition otherwise. A `tag` names the
/// release the lock must be held for.
pub fn unlock(repo: &Repo, tag: &str) -> Result<Value> {
    let lock = path(repo)?;
    if std::fs::symlink_metadata(&lock).is_err() {
        return Ok(json!({
            "removed": false,
            "lock": lock.to_string_lossy(),
            "reason": "no release lock exists",
        }));
    }
    let refusal = |reason: String| refused(format!("cannot remove {}: {reason}", lock.display()));
    let (raw, record) = read_owner(&lock).map_err(|error| {
        refusal(format!(
            "its owner record is unreadable or malformed ({error}); release-kit cannot tell \
             who holds it, so it will not decide that nobody does"
        ))
    })?;
    let pid = record["pid"].as_u64().unwrap_or_default();
    let held = record["tag"].as_str().unwrap_or_default();
    let recorded = &record["root"];
    if !same_root(recorded, &repo.root) {
        return Err(refusal(format!(
            "it was taken for {}, not for {}",
            shown(recorded),
            repo.root.display()
        )));
    }
    if !tag.is_empty() && held != tag {
        return Err(refusal(format!(
            "it is held for {held}, not for {tag}; name {held} or omit it"
        )));
    }
    let host = record.get("host").cloned().unwrap_or(Value::Null);
    if truthy(&host) && hostname().ok().as_deref() != host.as_str() {
        return Err(refusal(format!(
            "its owner ran on {}, and this machine cannot see that host's processes",
            shown(&host)
        )));
    }
    match process_alive(pid) {
        Some(false) => {}
        Some(true) => {
            return Err(refusal(format!(
                "a process with its owner's PID {pid} is running (it may be the owner, or \
                 the PID may have been reused; release-kit cannot tell which)"
            )));
        }
        None => {
            return Err(refusal(format!(
                "whether its owner's PID {pid} is running could not be checked"
            )));
        }
    }
    let unmet = stale(repo, &lock, held, JOBS_END_WITH_OWNER)?;
    if !unmet.is_empty() {
        return Err(refusal(unmet.join("; ")));
    }
    if !remove_if_unchanged(&lock, &raw)? {
        return Err(refusal(
            "it changed while it was being checked; nothing was removed".into(),
        ));
    }
    Ok(json!({
        "removed": true,
        "lock": lock.to_string_lossy(),
        "owner": {"pid": pid, "tag": held, "root": recorded, "host": host},
        "proof": [
            format!("owner pid {pid} is not running"),
            format!("no receipt for {held} written under this lock records unconfirmed cleanup"),
            "the lock was unchanged between inspection and removal",
        ],
    }))
}

/// Remove the lock if it still holds `raw`, the bytes its owner was judged by; false
/// when it changed, and then it stays.
fn remove_if_unchanged(lock: &Path, raw: &[u8]) -> Result<bool> {
    let checked = storage::checked(lock)?;
    if std::fs::read(&checked).ok().as_deref() != Some(raw) {
        return Ok(false);
    }
    std::fs::remove_file(&checked).map_err(|error| shown_error(&checked, &error))?;
    Ok(true)
}

/// The lock's bytes and its owner record, which must name a positive integer PID, a
/// tag and a root; the error is the reason it does not.
fn read_owner(lock: &Path) -> std::result::Result<(Vec<u8>, Map<String, Value>), String> {
    let checked = storage::checked(lock).map_err(|fault| fault.to_string())?;
    let raw = std::fs::read(&checked).map_err(|error| error.to_string())?;
    let text = std::str::from_utf8(&raw).map_err(|error| error.to_string())?;
    let record: Value = serde_json::from_str(text).map_err(|error| error.to_string())?;
    let Value::Object(record) = record else {
        return Err("the record is not an object".into());
    };
    for key in ["pid", "tag", "root"] {
        if !record.contains_key(key) {
            return Err(format!("'{key}'"));
        }
    }
    let pid_valid = record["pid"]
        .as_u64()
        .is_some_and(|pid| pid > 0 && pid <= u64::from(u32::MAX));
    if !pid_valid || !record["tag"].is_string() {
        return Err("malformed owner".into());
    }
    Ok((raw, record))
}

/// What is unproven about a lock whose owner is gone: one sentence for each receipt
/// written under it that cannot be read, records unconfirmed cleanup or, where an
/// owner's commands can outlive it (`jobs_end_with_owner` false), was left running.
/// Empty when it can be removed.
fn stale(repo: &Repo, lock: &Path, tag: &str, jobs_end_with_owner: bool) -> Result<Vec<String>> {
    let since = std::fs::metadata(lock)
        .and_then(|metadata| metadata.modified())
        .map_err(|error| shown_error(lock, &error))?;
    let mut unmet = Vec::new();
    for (file, value) in receipts(repo, tag, since)? {
        let Some(value) = value else {
            unmet.push(format!(
                "{} cannot be read, so whether its commands were confirmed stopped is \
                 unknown; verify that they have stopped, then remove the lock by hand",
                file.display()
            ));
            continue;
        };
        let text = |key: &str| value.get(key).and_then(Value::as_str);
        if text("process_cleanup") == Some("unconfirmed")
            || text("cleanup") == Some("retained-process-cleanup-unconfirmed")
            || text("status") == Some("cleanup-unconfirmed")
        {
            unmet.push(format!(
                "{} records that owned commands could not be confirmed stopped; verify that \
                 they and their descendants have stopped, then remove the lock by hand",
                file.display()
            ));
            continue;
        }
        let released = file.file_name().is_some_and(|name| name == "state.json");
        let stage = if released { value.get("stage") } else { None };
        let running = if released {
            stage
                .and_then(Value::as_str)
                .and_then(|stage| value.get("stages")?.get(stage))
                .and_then(Value::as_str)
                == Some("running")
        } else {
            text("status") == Some("running")
        };
        if running && !jobs_end_with_owner {
            let named = stage
                .filter(|stage| truthy(stage))
                .map(|stage| format!(" ({})", shown(stage)))
                .unwrap_or_default();
            unmet.push(format!(
                "{} was left mid-stage{named} by the owner's death, and on this platform its \
                 commands can outlive the owner without a record of them; verify that they \
                 have stopped, then remove the lock by hand",
                file.display()
            ));
        }
    }
    Ok(unmet)
}

/// Whether the platform ends an owner's commands when the owner dies: a Windows job
/// object is closed with its last handle and kills its members; a POSIX process group
/// is only signalled by its owner.
const JOBS_END_WITH_OWNER: bool = cfg!(windows);

/// A receipt the lock's owner wrote, with its object, or `None` when it cannot be read,
/// since an unknown answer is no proof that cleanup was confirmed.
type Receipt = (PathBuf, Option<Map<String, Value>>);

/// What a file named as a receipt holds.
enum Found {
    /// It is not there, not a file, or older than the lock: not this lock's evidence.
    Elsewhere,
    Unreadable,
    Read(Option<Map<String, Value>>),
}

/// The receipts of `tag` its owner wrote while the lock existed: the release receipt
/// and the candidate attempts.
fn receipts(repo: &Repo, tag: &str, since: SystemTime) -> Result<Vec<Receipt>> {
    let service = storage::service_root(&repo.root, repo.cancel)?;
    let mut candidates = vec![service.join("releases").join(tag).join("state.json")];
    let folder = service.join("candidates").join(tag);
    if folder.is_dir() {
        let mut attempts: Vec<PathBuf> = std::fs::read_dir(&folder)
            .map(|listing| {
                listing
                    .filter_map(|entry| entry.ok().map(|entry| entry.path()))
                    .filter(|path| is_attempt(path))
                    .collect()
            })
            .unwrap_or_default();
        attempts.sort();
        candidates.extend(attempts);
    }
    let mut found = Vec::new();
    for file in candidates {
        match read_since(&file, since) {
            Found::Elsewhere => {}
            Found::Unreadable => found.push((file, None)),
            Found::Read(value) => found.push((file, value)),
        }
    }
    Ok(found)
}

/// The object of the receipt at `file` if it was written at `since` or later.
fn read_since(file: &Path, since: SystemTime) -> Found {
    if storage::checked(file).is_err() {
        return Found::Unreadable;
    }
    let Ok(metadata) = std::fs::metadata(file) else {
        return Found::Elsewhere;
    };
    if !metadata.is_file() {
        return Found::Elsewhere;
    }
    match metadata.modified() {
        Ok(modified) if modified < since => return Found::Elsewhere,
        Ok(_) => {}
        Err(_) => return Found::Unreadable,
    }
    if metadata.len() > READ_LIMIT {
        return Found::Unreadable;
    }
    let read = std::fs::read_to_string(file)
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok());
    match read {
        Some(Value::Object(fields)) => Found::Read(Some(fields)),
        Some(_) => Found::Read(None),
        None => Found::Unreadable,
    }
}

/// Whether a candidate directory's entry is an attempt receipt: a `.json` file other
/// than the ready and promoted markers.
fn is_attempt(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
        return false;
    };
    let json = if cfg!(windows) {
        name.to_ascii_lowercase().ends_with(".json")
    } else {
        name.ends_with(".json")
    };
    json && name != "ready.json" && name != "promoted.json"
}

fn shown_error(path: &Path, error: &io::Error) -> super::Error {
    refused(format!("{}: {error}", path.display()))
}

/// This machine's name, as Python's `socket.gethostname` reads it.
#[cfg(windows)]
fn hostname() -> io::Result<String> {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetComputerNameExW(kind: i32, buffer: *mut u16, size: *mut u32) -> i32;
    }
    // ComputerNamePhysicalDnsHostname, the name CPython asks for.
    const PHYSICAL_DNS_HOSTNAME: i32 = 5;
    let mut size = 0u32;
    // SAFETY: a null buffer with size 0 asks only for the size needed.
    unsafe { GetComputerNameExW(PHYSICAL_DNS_HOSTNAME, std::ptr::null_mut(), &mut size) };
    let mut buffer = vec![0u16; size as usize + 1];
    size = buffer.len() as u32;
    // SAFETY: `buffer` holds `size` writable units.
    if unsafe { GetComputerNameExW(PHYSICAL_DNS_HOSTNAME, buffer.as_mut_ptr(), &mut size) } == 0 {
        return Err(io::Error::last_os_error());
    }
    String::from_utf16(&buffer[..size as usize])
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
}

/// This machine's name, as Python's `socket.gethostname` reads it.
#[cfg(unix)]
fn hostname() -> io::Result<String> {
    let mut buffer = [0u8; 1024];
    // SAFETY: `buffer` is writable for its whole length.
    if unsafe { libc::gethostname(buffer.as_mut_ptr().cast(), buffer.len()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    let end = buffer
        .iter()
        .position(|byte| *byte == 0)
        .unwrap_or(buffer.len());
    String::from_utf8(buffer[..end].to_vec())
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
}

/// Whether a process with `pid` runs on this machine, asked without signalling it:
/// `None` when that cannot be told.
#[cfg(windows)]
fn process_alive(pid: u64) -> Option<bool> {
    use std::os::windows::io::{FromRawHandle, OwnedHandle};

    use windows::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_INVALID_PARAMETER};
    use windows::Win32::System::Threading::{
        GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    const STILL_ACTIVE: u32 = 259;
    let pid = u32::try_from(pid).ok().filter(|pid| *pid > 0)?;
    // SAFETY: plain call; a returned handle is owned below.
    let handle = match unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) } {
        Ok(handle) => handle,
        Err(error) if error.code() == ERROR_ACCESS_DENIED.to_hresult() => return Some(true),
        Err(error) if error.code() == ERROR_INVALID_PARAMETER.to_hresult() => {
            return Some(false);
        }
        Err(_) => return None,
    };
    // SAFETY: `handle` was just opened and is owned by nothing else.
    let _owned = unsafe { OwnedHandle::from_raw_handle(handle.0) };
    let mut code = 0u32;
    // SAFETY: the handle is open and `code` is writable.
    unsafe { GetExitCodeProcess(handle, &mut code) }.ok()?;
    Some(code == STILL_ACTIVE)
}

/// Whether a process with `pid` runs on this machine, asked without signalling it:
/// `None` when that cannot be told.
#[cfg(unix)]
fn process_alive(pid: u64) -> Option<bool> {
    let pid = libc::pid_t::try_from(pid).ok().filter(|pid| *pid > 0)?;
    // SAFETY: signal 0 checks for the process without sending anything.
    if unsafe { libc::kill(pid, 0) } == 0 {
        return Some(true);
    }
    match io::Error::last_os_error().raw_os_error() {
        Some(libc::ESRCH) => Some(false),
        Some(libc::EPERM) => Some(true),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::process::Cancel;

    #[test]
    fn this_process_is_alive_and_an_ended_one_is_not() {
        assert_eq!(process_alive(u64::from(std::process::id())), Some(true));
        let mut child = std::process::Command::new(if cfg!(windows) { "cmd" } else { "true" })
            .args(if cfg!(windows) {
                &["/c", "exit"][..]
            } else {
                &[][..]
            })
            .spawn()
            .expect("a child");
        let pid = child.id();
        child.wait().expect("the child ends");
        // While this process still holds the ended child's handle, Windows opens it by
        // its PID: only its exit code tells that it has ended.
        assert_eq!(process_alive(u64::from(pid)), Some(false));
        drop(child);
        assert_eq!(process_alive(0), None);
    }

    /// A checkout whose service directory exists; no Git process is needed to find it.
    fn checkout() -> (tempfile::TempDir, PathBuf) {
        let directory = tempfile::tempdir().expect("directory");
        let root = dunce::canonicalize(directory.path()).expect("canonical");
        std::fs::create_dir_all(root.join(".git").join("relkit")).expect("service directory");
        (directory, root)
    }

    fn write(path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().expect("parent")).expect("directory");
        std::fs::write(path, text).expect("write");
    }

    #[test]
    fn a_lock_changed_between_its_two_reads_is_left_in_place() {
        let (_directory, root) = checkout();
        let lock = root.join(".git").join("relkit").join("release.lock");
        write(&lock, r#"{"pid": 2, "tag": "v1.0.0", "root": "r"}"#);
        let judged = br#"{"pid": 1, "tag": "v1.0.0", "root": "r"}"#;
        assert!(!remove_if_unchanged(&lock, judged).expect("read"));
        assert!(lock.exists());
        let current = std::fs::read(&lock).expect("read");
        assert!(remove_if_unchanged(&lock, &current).expect("read"));
        assert!(!lock.exists());
    }

    /// A receipt or attempt its owner left running blocks removal where the owner's
    /// commands can outlive it, and only there.
    #[test]
    fn a_receipt_left_mid_stage_blocks_removal_where_commands_outlive_their_owner() {
        let (_directory, root) = checkout();
        let cancel = Cancel::new();
        let repo = Repo {
            root: root.clone(),
            cancel: &cancel,
        };
        let service = root.join(".git").join("relkit");
        let lock = service.join("release.lock");
        write(&lock, "{}");
        let earlier = SystemTime::now() - std::time::Duration::from_secs(60);
        std::fs::File::options()
            .write(true)
            .open(&lock)
            .and_then(|file| file.set_modified(earlier))
            .expect("an earlier lock");
        write(
            &service.join("releases").join("v1.0.0").join("state.json"),
            r#"{"stage": "publish", "stages": {"publish": "running"}}"#,
        );
        let candidates = service.join("candidates").join("v1.0.0");
        write(&candidates.join("0123.json"), r#"{"status": "running"}"#);
        write(&candidates.join("ready.json"), r#"{"status": "running"}"#);
        let unmet = stale(&repo, &lock, "v1.0.0", false).expect("judged");
        assert_eq!(unmet.len(), 2, "{unmet:?}");
        assert!(
            unmet[0].contains("state.json was left mid-stage (publish) by the owner's death"),
            "{unmet:?}"
        );
        assert!(
            unmet[1].contains("0123.json was left mid-stage by the owner's death"),
            "{unmet:?}"
        );
        assert_eq!(
            stale(&repo, &lock, "v1.0.0", true).expect("judged"),
            Vec::<String>::new()
        );
    }

    #[test]
    fn the_time_is_written_as_python_writes_it_in_utc() {
        let now = utc_now();
        assert!(now.ends_with("+00:00"), "{now}");
        let fraction = now[19..now.len() - 6].to_owned();
        assert!(
            fraction.is_empty() || (fraction.len() == 7 && fraction.starts_with('.')),
            "{now}"
        );
    }

    #[test]
    fn the_host_name_is_not_empty() {
        assert!(!hostname().expect("a name").is_empty());
    }

    #[test]
    fn only_json_files_other_than_the_markers_are_attempts() {
        assert!(is_attempt(Path::new("c/0123.json")));
        assert!(!is_attempt(Path::new("c/ready.json")));
        assert!(!is_attempt(Path::new("c/promoted.json")));
        assert!(!is_attempt(Path::new("c/notes.txt")));
    }
}

//! Whether Git can start its shell.
//!
//! Git runs a hook, a `!` alias and the other end of a clone or push between two local
//! repositories through `sh`, and so do hundreds of the conformance cases. On Windows that
//! is the MSYS2 `sh.exe` of Git for Windows, which ends before its first command when it
//! may not open the shared memory of the user's other MSYS2 processes. A process with a
//! restricted token, such as a command in the Codex sandbox, may not. Nothing here can
//! change that, so the check says it before the first gate.

use std::path::Path;
use std::process::Command;

/// Where the failure under the Codex sandbox is tracked.
const TRACKED: &str = "https://github.com/openai/codex/issues/54449";

/// Refuse, with the reason, a machine or a sandbox where Git's shell does not start.
/// `directory` is one Git may be run in.
pub fn starts(directory: &Path) -> Result<(), String> {
    let output = Command::new("git")
        // The space makes Git hand the alias to its shell.
        .args(["-c", "alias.shell-probe=!echo started", "shell-probe"])
        .current_dir(directory)
        .output()
        .map_err(|error| format!("git cannot be started: {error}"))?;
    judged(
        &String::from_utf8_lossy(&output.stdout),
        &String::from_utf8_lossy(&output.stderr),
    )
}

/// The shell started when it printed what it was asked to. Git's exit code does not tell:
/// a shell that ended with 256, as MSYS2 does on a fatal error, reads as 0.
fn judged(printed: &str, complained: &str) -> Result<(), String> {
    if printed.trim() == "started" {
        return Ok(());
    }
    Err(refusal(complained))
}

/// The refusal for what Git and its shell printed.
fn refusal(printed: &str) -> String {
    let said = printed
        .lines()
        .map(str::trim)
        .find(|line| line.contains("fatal error"))
        .or_else(|| printed.lines().map(str::trim).find(|line| !line.is_empty()))
        .unwrap_or("it printed nothing");
    let mut refusal = format!("Git cannot start its shell, which the tests need: {said}");
    let denied = ["Win32 error 5", "0xC0000022"]
        .iter()
        .any(|code| said.contains(code));
    if denied {
        refusal.push_str(&format!(
            "; Windows refused the MSYS2 shell of Git the objects your other MSYS2 processes \
             share, as it does in the Codex sandbox ({TRACKED}). Run the check outside the \
             sandbox"
        ));
    }
    refusal
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shell_that_starts_passes() {
        let directory = tempfile::tempdir().expect("directory");
        assert_eq!(starts(directory.path()), Ok(()));
    }

    #[test]
    fn a_shell_refused_its_shared_objects_is_named_with_the_way_out() {
        // As the Codex sandbox gave them, the account's identifier shortened.
        for printed in [
            "      1 [main] sh (4572) C:\\Program Files\\Git\\usr\\bin\\sh.exe: *** fatal error - \
             CreateFileMapping S-1-5-21-1.1, Win32 error 5.  Terminating.\n",
            "\nsh.exe: *** fatal error - NtCreateDirectoryObject(\\BaseNamedObjects\\msys-2.0S5-1): \
             0xC0000022\n",
        ] {
            let refusal = judged("", printed).expect_err("refused");
            assert!(refusal.contains("fatal error"), "{refusal}");
            assert!(refusal.contains("outside the sandbox"), "{refusal}");
            assert!(refusal.contains(TRACKED), "{refusal}");
        }
        let other = refusal("error: cannot run sh: No such file or directory\n");
        assert!(other.contains("cannot run sh"), "{other}");
        assert!(!other.contains("sandbox"), "{other}");
        assert!(refusal("").contains("it printed nothing"));
    }
}

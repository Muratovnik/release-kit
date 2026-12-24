//! A project command for cases, installed as `${scratch}/bin/relkit-case-command`, so a
//! fixture's `relkit.toml` can name `checks`, `build` and `smoke` commands that behave
//! the same on every platform and need no interpreter:
//!
//! - `write PATH TEXT`: write TEXT to PATH, creating its directories;
//! - `zip PATH MEMBER TEXT...`: write a ZIP archive to PATH with one member, MEMBER, that
//!   holds the TEXTs joined, so a fixture can make in a build what it must not commit;
//! - `zeroes PATH BYTES`: write up to 32 MiB of zeroes to PATH;
//! - `copy FROM TO`: copy a file, creating the directories of TO;
//! - `executable PATH`: give a file mode 0755 where files have a mode, as `chmod 755`;
//! - `rename FROM TO`: rename a file or a directory, as `mv`, when TO does not exist;
//! - `remove PATH`: remove a file, or a directory with everything in it, as `rm -r`,
//!   without following a link inside it;
//! - `fail CODE LINE...`: print each LINE on standard error and exit with CODE;
//! - `fail-if PATH CODE LINE...`: as `fail` while PATH exists, else exit 0, so a later
//!   step of a case can make a command that passed fail;
//! - `sleep SECONDS`: wait, then exit 0;
//! - `detach SECONDS`: start `sleep SECONDS` outside this command's process group, with
//!   no standard streams but every other descriptor it inherits, and exit 0 at once, as
//!   Git leaves its automatic maintenance running behind `commit` and `fetch`;
//! - `expect-file PATH [TEXT]`: exit 1 unless PATH is a file, holding exactly TEXT when
//!   given;
//! - `print-env NAME...`: print `NAME=VALUE` for each variable, `NAME` alone when unset.
//!
//! Relative paths are relative to the working directory relkit gives the command. Any
//! other invocation is refused.
//!
//! The crate builds it under another name, so no program called `relkit-case-command`
//! lies beside a relkit built in the same target directory, where Windows would find it
//! before `PATH`.

use std::path::Path;
use std::process::ExitCode;

use conformance::stand_in::refuse;

const NAME: &str = "relkit-case-command";

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let words: Vec<&str> = arguments.iter().map(String::as_str).collect();
    let outcome = match words.as_slice() {
        ["write", path, text] => write(Path::new(path), text.as_bytes()),
        ["zip", path, member, texts @ ..] if !texts.is_empty() => {
            archive(member, texts.concat().as_bytes())
                .and_then(|bytes| write(Path::new(path), &bytes))
        }
        ["zeroes", path, count] => match count.parse::<usize>() {
            Ok(size) if size <= 32 * 1024 * 1024 => write(Path::new(path), &vec![0; size]),
            _ => return refuse(NAME, "zeroes needs a byte count up to 32 MiB"),
        },
        ["copy", from, to] => std::fs::read(from)
            .map_err(|error| format!("cannot read {from}: {error}"))
            .and_then(|bytes| write(Path::new(to), &bytes)),
        ["executable", path] => executable(Path::new(path)),
        ["rename", from, to] => rename(Path::new(from), Path::new(to)),
        ["remove", path] => remove(Path::new(path)),
        ["fail", code, lines @ ..] => return fail(code, lines),
        ["fail-if", path, code, lines @ ..] => {
            if !Path::new(path).exists() {
                return ExitCode::SUCCESS;
            }
            return fail(code, lines);
        }
        ["sleep", seconds] => {
            let Ok(seconds) = seconds.parse::<f64>() else {
                return refuse(NAME, "sleep needs a number of seconds");
            };
            std::thread::sleep(std::time::Duration::from_secs_f64(seconds));
            Ok(())
        }
        ["detach", seconds] => {
            if seconds.parse::<f64>().is_err() {
                return refuse(NAME, "detach needs a number of seconds");
            }
            detach(seconds)
        }
        ["expect-file", path] => expect(Path::new(path), None),
        ["expect-file", path, text] => expect(Path::new(path), Some(text)),
        ["print-env", names @ ..] if !names.is_empty() => {
            for name in names {
                match std::env::var(name) {
                    Ok(value) => println!("{name}={value}"),
                    Err(_) => println!("{name}"),
                }
            }
            Ok(())
        }
        _ => {
            return refuse(
                NAME,
                "not a modelled command: write, zip, zeroes, copy, executable, rename, remove, \
                 fail, fail-if, sleep, detach, expect-file or print-env",
            );
        }
    };
    match outcome {
        Ok(()) => ExitCode::SUCCESS,
        Err(problem) => {
            eprintln!("relkit-case-command: {problem}");
            ExitCode::from(1)
        }
    }
}

/// Print each of `lines` on standard error and exit with `code`.
fn fail(code: &str, lines: &[&str]) -> ExitCode {
    let Ok(code) = code.parse::<u8>() else {
        return refuse(NAME, "fail needs an exit code from 0 to 255");
    };
    for line in lines {
        eprintln!("{line}");
    }
    ExitCode::from(code)
}

/// Start this program's `sleep SECONDS` in a process group of its own and leave it
/// running. Only the standard streams are closed, so a caller still sees it through any
/// other descriptor it handed down; on Windows it stays in the caller's job.
fn detach(seconds: &str) -> Result<(), String> {
    let program =
        std::env::current_exe().map_err(|error| format!("cannot find this program: {error}"))?;
    let mut command = std::process::Command::new(program);
    command
        .args(["sleep", seconds])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    command
        .spawn()
        .map(drop)
        .map_err(|error| format!("cannot start a detached sleep: {error}"))
}

/// A ZIP archive with the one member `name`.
fn archive(name: &str, content: &[u8]) -> Result<Vec<u8>, String> {
    use std::io::Write as _;
    let failed = |error: &dyn std::fmt::Display| format!("cannot make an archive: {error}");
    let mut archive = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    archive
        .start_file(name, zip::write::SimpleFileOptions::default())
        .map_err(|error| failed(&error))?;
    archive.write_all(content).map_err(|error| failed(&error))?;
    archive
        .finish()
        .map(std::io::Cursor::into_inner)
        .map_err(|error| failed(&error))
}

fn write(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("cannot create {}: {error}", parent.display()))?;
    }
    std::fs::write(path, bytes).map_err(|error| format!("cannot write {}: {error}", path.display()))
}

fn executable(path: &Path) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))
            .map_err(|error| format!("cannot make {} executable: {error}", path.display()))
    }
    #[cfg(not(unix))]
    {
        std::fs::metadata(path)
            .map(|_| ())
            .map_err(|error| format!("{} is not there: {error}", path.display()))
    }
}

fn rename(from: &Path, to: &Path) -> Result<(), String> {
    if std::fs::symlink_metadata(to).is_ok() {
        return Err(format!("{} exists", to.display()));
    }
    std::fs::rename(from, to).map_err(|error| {
        format!(
            "cannot rename {} to {}: {error}",
            from.display(),
            to.display()
        )
    })
}

fn remove(path: &Path) -> Result<(), String> {
    let metadata = std::fs::symlink_metadata(path)
        .map_err(|error| format!("cannot remove {}: {error}", path.display()))?;
    let removed = if metadata.is_dir() {
        std::fs::remove_dir_all(path)
    } else {
        std::fs::remove_file(path)
    };
    removed.map_err(|error| format!("cannot remove {}: {error}", path.display()))
}

fn expect(path: &Path, text: Option<&str>) -> Result<(), String> {
    match (std::fs::read(path), text) {
        (Ok(_), None) => Ok(()),
        (Ok(bytes), Some(text)) if bytes == text.as_bytes() => Ok(()),
        (Ok(bytes), Some(text)) => Err(format!(
            "{} holds {:?}, not {text:?}",
            path.display(),
            String::from_utf8_lossy(&bytes)
        )),
        (Err(error), _) => Err(format!(
            "{} is not a readable file: {error}",
            path.display()
        )),
    }
}

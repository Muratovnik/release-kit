//! The wrapper suite: the native implementation's wrappers `.github/relkit` (sh) and
//! `.github/relkit.ps1` (PowerShell) against the suite's release mirror, every case
//! under every shell of this platform (see `conformance::wrapper_suite`), each as a test
//! named `<shell>::<case>`.
//!
//! A shell the platform should have and the machine lacks fails each of its tests; a
//! run that must leave a shell out names it with `--skip <shell>::`.

use std::path::{Path, PathBuf};
use std::time::Duration;

use conformance::mirror::Behaviour;
use conformance::pack;
use conformance::pin_layout::PIN;
use conformance::wrapper_suite::{
    Kind, Options, RUN_LIMIT, Run, Shell, Tree, age, kill_tree, refused_address, shells, slashed,
    wait_for,
};
use libtest_mimic::{Arguments, Failed, Trial};

type Outcome = Result<(), String>;

/// Arguments that a careless quoting would change: a space, an empty argument, quotes,
/// a trailing backslash, `--`, characters that are not ASCII and ones a shell expands.
const ARGUMENTS: [&str; 10] = [
    "--read-stdin",
    "--json",
    "a b",
    "",
    "q\"x",
    "tail\\",
    "--",
    "u-\u{fc}\u{436}",
    "$x",
    "a;b",
];

fn program() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_wrapped-relkit"))
}

fn host_tree() -> Result<Tree, String> {
    Tree::host(&program())
}

fn ensure(condition: bool, problem: impl FnOnce() -> String) -> Outcome {
    if condition { Ok(()) } else { Err(problem()) }
}

fn same_file(first: &Path, second: &Path) -> bool {
    match (dunce::canonicalize(first), dunce::canonicalize(second)) {
        (Ok(first), Ok(second)) => first == second,
        _ => false,
    }
}

/// Refuse unless `run` is the wrapped relkit run from `entry` with `arguments`.
fn ran_entry(run: &Run, entry: &Path, arguments: &[&str]) -> Outcome {
    let report = run.report()?;
    let given: Vec<&str> = report["args"]
        .as_array()
        .map(|values| values.iter().filter_map(|value| value.as_str()).collect())
        .unwrap_or_default();
    ensure(given == arguments, || {
        format!("arguments {given:?}, not {arguments:?}")
    })?;
    let executable = PathBuf::from(report["exe"].as_str().unwrap_or_default());
    ensure(same_file(&executable, entry), || {
        format!(
            "ran {}, not the cache entry {}",
            executable.display(),
            entry.display()
        )
    })
}

/// The state every failed download must leave: no entry, not even its directory, and
/// nothing of this run staged.
fn nothing_published(tree: &Tree) -> Outcome {
    let directory = tree.cache().join(&tree.archive().sha256);
    ensure(!directory.exists(), || {
        format!("{} exists", directory.display())
    })?;
    let staged = tree.staged();
    ensure(staged.is_empty(), || {
        format!("staged entries left: {staged:?}")
    })
}

fn get(tree: &Tree, status: u16) -> String {
    format!("GET {} {status}", tree.archive().file)
}

// The cases.

fn a_miss_downloads_checks_publishes_and_runs_the_entry(shell: &Shell) -> Outcome {
    let tree = host_tree()?;
    let input = b"refs/heads/main 1 refs/heads/main 2\n";
    let run = tree.run(
        shell,
        &ARGUMENTS,
        &[("WRAPPED_RELKIT_EXIT", Some("7"))],
        input,
    )?;

    ensure(run.code == Some(7), || {
        format!("relkit's exit code is not passed through: {run}")
    })?;
    ran_entry(&run, &tree.entry(), &ARGUMENTS)?;
    let report = run.report()?;
    ensure(report["stdin"] == input.len(), || {
        format!("standard input was not passed through: {run}")
    })?;
    ensure(run.stderr_text() == "wrapped relkit ran\n", || {
        format!("the wrapper said something: {run}")
    })?;
    ensure(tree.requests() == [get(&tree, 200)], || {
        format!("requests {:?}", tree.requests())
    })?;
    let staged = tree.staged();
    ensure(staged.is_empty(), || {
        format!("staged entries left: {staged:?}")
    })?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(tree.entry())
            .map_err(|e| e.to_string())?
            .permissions()
            .mode();
        ensure(mode & 0o111 == 0o111, || {
            format!("the entry has mode {mode:o}")
        })?;
    }
    Ok(())
}

fn place_entry(entry: &Path, extra: &[u8]) -> Outcome {
    let mut bytes = std::fs::read(program()).map_err(|error| error.to_string())?;
    bytes.extend_from_slice(extra);
    let directory = entry.parent().expect("an entry has a directory");
    std::fs::create_dir_all(directory).map_err(|error| error.to_string())?;
    std::fs::write(entry, bytes).map_err(|error| error.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(entry, std::fs::Permissions::from_mode(0o755))
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn a_hit_runs_the_entry_without_the_network(shell: &Shell) -> Outcome {
    let tree = host_tree()?;
    // The entry as relkit itself would have published it: the cache is shared.
    place_entry(&tree.entry(), b"")?;
    let offline = refused_address()?;
    let run = tree.run(
        shell,
        &["hit", "--json"],
        &[("RELKIT_DOWNLOAD_URL", Some(offline.as_str()))],
        b"",
    )?;

    ensure(run.code == Some(0), || format!("{run}"))?;
    ran_entry(&run, &tree.entry(), &["hit", "--json"])?;
    check_directory(&run, &tree.root)?;
    ensure(tree.requests().is_empty(), || {
        format!("requests {:?}", tree.requests())
    })?;
    ensure(!tree.partial().exists(), || {
        "a hit touched the staging directory".to_owned()
    })
}

fn check_directory(run: &Run, expected: &Path) -> Outcome {
    let report = run.report()?;
    let cwd = Path::new(report["cwd"].as_str().unwrap_or_default());
    ensure(same_file(cwd, expected), || {
        format!("ran in {}, expected {}", cwd.display(), expected.display())
    })
}

fn powershell(tree: &Tree, shell: &Shell, script: &str) -> Result<Run, String> {
    let mut command = tree.shell_command(shell, &[])?;
    command.args(["-Command", script]);
    tree.run_command(command, b"")
}

fn runs_in_the_pushed_location(shell: &Shell) -> Outcome {
    let tree = host_tree()?;
    place_entry(&tree.entry(), b"")?;
    tree.write("other repo/marker", b"")?;
    let run = powershell(
        &tree,
        shell,
        "Push-Location 'other repo'; & ../.github/relkit.ps1 --json; exit $LASTEXITCODE",
    )?;
    ensure(run.code == Some(0), || format!("{run}"))?;
    check_directory(&run, &tree.root.join("other repo"))
}

fn refuses_a_non_filesystem_location(shell: &Shell) -> Outcome {
    let tree = host_tree()?;
    place_entry(&tree.entry(), b"")?;
    powershell(
        &tree,
        shell,
        "$p = Resolve-Path ./.github/relkit.ps1; Set-Location Env:; & $p.Path; exit $LASTEXITCODE",
    )?
    .refused(&["FileSystem", "Environment"])
}

fn redirects_a_release_plan_and_diagnostics(shell: &Shell) -> Outcome {
    let tree = host_tree()?;
    place_entry(&tree.entry(), b"")?;
    let run = powershell(
        &tree,
        shell,
        r#"
$ErrorActionPreference = 'Stop'
$env:WRAPPED_RELKIT_EXIT = '7'
$env:WRAPPED_RELKIT_BULK = '1'
& ./.github/relkit.ps1 release plan 'a b' --json > plan.json 2> diag.log
if ($LASTEXITCODE -ne 7) { throw 'lost exit code' }
$plan = Get-Content -Raw plan.json | ConvertFrom-Json
if ($plan.args.Count -ne 4 -or $plan.args[2] -ne 'a b') { throw 'wrong arguments' }
if ($plan.bulk.Length -ne 131072) { throw 'incomplete plan' }
if (!(Select-String -Quiet -SimpleMatch 'diagnostic' diag.log)) { throw 'incomplete diagnostic' }
Remove-Item Env:WRAPPED_RELKIT_BULK
if (!(Select-String -Quiet -SimpleMatch 'wrapped relkit ran' diag.log)) { throw 'lost stderr' }
& ./.github/relkit.ps1 --json *> all.log
if (!(Select-String -Quiet -SimpleMatch 'wrapped relkit ran' all.log) -or
    !(Select-String -Quiet -SimpleMatch '--json' all.log)) { throw 'missing combined output' }
exit $LASTEXITCODE
"#,
    )?;
    ensure(
        run.code == Some(7) && run.stdout.is_empty() && run.stderr.is_empty(),
        || {
            let tail = &run.stderr[run.stderr.len().saturating_sub(1024)..];
            format!(
                "exit {:?}, leaked {} stdout bytes, stderr ends with {}",
                run.code,
                run.stdout.len(),
                String::from_utf8_lossy(tail)
            )
        },
    )
}

/// The lines of `text` without the colors PowerShell 7 puts around an error record.
fn plain_lines(text: &str) -> Vec<String> {
    let mut plain = String::new();
    let mut rest = text;
    while let Some((before, colored)) = rest.split_once("\u{1b}[") {
        plain.push_str(before);
        rest = colored.split_once('m').map_or("", |(_, after)| after);
    }
    plain.push_str(rest);
    plain.lines().map(str::to_owned).collect()
}

/// A PowerShell caller sees the lines relkit writes to standard error as they are,
/// whether relkit passes or fails and whether its output goes on in a pipeline, and not
/// as errors of the wrapper: a passing audit once read as a failed `Invoke-Relkit`.
fn standard_error_reads_as_relkit_wrote_it(shell: &Shell) -> Outcome {
    let tree = host_tree()?;
    place_entry(&tree.entry(), b"")?;
    for (exit, script) in [
        (0, "& ./.github/relkit.ps1 audit"),
        (0, "& ./.github/relkit.ps1 audit | Select-Object -Last 1"),
        (
            7,
            "$ErrorActionPreference = 'Stop'; $env:WRAPPED_RELKIT_EXIT = '7'; \
             & ./.github/relkit.ps1 audit | Select-Object -Last 1",
        ),
    ] {
        let run = powershell(&tree, shell, &format!("{script}; exit $LASTEXITCODE"))?;
        let lines = plain_lines(&run.stderr_text());
        ensure(
            run.code == Some(exit) && lines == ["wrapped relkit ran"],
            || format!("{script}: expected exit {exit} and relkit's line alone, got {run}"),
        )?;
        ensure(run.stdout_text().contains("\"args\":[\"audit\"]"), || {
            format!("{script}: lost standard output: {run}")
        })?;
    }
    // Redirected or merged, the lines are still on the error stream, and only there.
    let run = powershell(
        &tree,
        shell,
        r#"
& ./.github/relkit.ps1 audit 2> diag.log > out.log
if ((Get-Content -Raw diag.log).Trim() -cne 'wrapped relkit ran') { throw 'changed diagnostic' }
if (Select-String -Quiet -SimpleMatch 'wrapped relkit ran' out.log) { throw 'mixed streams' }
$records = @(& ./.github/relkit.ps1 audit 2>&1 |
    Where-Object { $_ -is [Management.Automation.ErrorRecord] })
if ($records.Count -ne 1 -or "$($records[0])" -cne 'wrapped relkit ran') { throw 'lost record' }
exit $LASTEXITCODE
"#,
    )?;
    ensure(
        run.code == Some(0) && run.stdout.is_empty() && run.stderr.is_empty(),
        || format!("{run}"),
    )
}

fn xdg_cache_home_moves_the_cache(shell: &Shell) -> Outcome {
    let tree = host_tree()?;
    let base = tree.scratch.base.join("xdg");
    let entry = base
        .join("relkit/bin")
        .join(&tree.archive().sha256)
        .join("relkit");
    place_entry(&entry, b"")?;
    let offline = refused_address()?;
    let base_text = slashed(&base);
    let run = tree.run(
        shell,
        &["xdg"],
        &[
            ("XDG_CACHE_HOME", Some(base_text.as_str())),
            ("RELKIT_DOWNLOAD_URL", Some(offline.as_str())),
        ],
        b"",
    )?;
    ensure(run.code == Some(0), || format!("{run}"))?;
    ran_entry(&run, &entry, &["xdg"])?;
    // A relative XDG_CACHE_HOME is ignored, as the XDG specification asks.
    let relative = tree.run(
        shell,
        &["home"],
        &[
            ("XDG_CACHE_HOME", Some("relative/cache")),
            ("RELKIT_DOWNLOAD_URL", Some(offline.as_str())),
        ],
        b"",
    )?;
    relative.refused(&["after 3 attempts"])
}

fn no_cache_and_no_network_is_refused(shell: &Shell) -> Outcome {
    let tree = host_tree()?;
    // The pin's own url, which does not resolve: this is a machine offline.
    let run = tree.run(shell, &["--json"], &[("RELKIT_DOWNLOAD_URL", None)], b"")?;

    run.refused(&[
        &format!("could not download {} of relkit", tree.archive().file),
        "from the url of",
        "after 3 attempts",
    ])?;
    ensure(!run.stderr_text().contains("example.invalid"), || {
        format!("the address was shown: {run}")
    })?;
    nothing_published(&tree)
}

fn no_download_and_no_cache_is_refused_before_any_request(shell: &Shell) -> Outcome {
    let tree = host_tree()?;
    let run = tree.run(shell, &["audit", "--no-download"], &[], b"")?;

    run.refused(&[
        "is not in the cache",
        "--no-download forbids downloading it",
    ])?;
    ensure(tree.requests().is_empty(), || {
        format!("requests {:?}", tree.requests())
    })?;
    ensure(!tree.cache().exists(), || "the cache was made".to_owned())?;
    // After `--` it is an argument of another program, not relkit's option.
    let run = tree.run(shell, &["audit", "--", "--no-download"], &[], b"")?;
    ensure(run.code == Some(0), || format!("{run}"))
}

/// The cache of the user a run in an isolated profile was started by: filled by an
/// ordinary run of the wrapper, and the variable that names it.
fn shared_cache(tree: &Tree, shell: &Shell) -> Result<PathBuf, String> {
    let run = tree.run(shell, &["fill"], &[], b"")?;
    ensure(run.code == Some(0), || format!("{run}"))?;
    let shared = tree.scratch.base.join("shared-cache");
    std::fs::rename(tree.cache(), &shared).map_err(|error| error.to_string())?;
    Ok(shared)
}

fn a_shared_cache_gives_its_archive_without_a_request(shell: &Shell) -> Outcome {
    let tree = host_tree()?;
    let shared = shared_cache(&tree, shell)?;
    let kept = shared
        .join(&tree.archive().sha256)
        .join(&tree.archive().file);
    ensure(kept.is_file(), || {
        format!("{} was not kept", kept.display())
    })?;
    // What the shared cache runs is not what this run may trust: only the archive is
    // checked against the pin.
    let executable = shared
        .join(&tree.archive().sha256)
        .join(tree.entry().file_name().expect("a name"));
    std::fs::write(&executable, "not relkit").map_err(|error| error.to_string())?;
    let requests = tree.requests().len();
    let shared = shared.to_string_lossy().into_owned();
    let arguments = ["audit", "--no-download"];
    let run = tree.run(
        shell,
        &arguments,
        &[("RELKIT_PINNED_CACHE", Some(&shared))],
        b"",
    )?;

    ensure(run.code == Some(0), || format!("{run}"))?;
    ran_entry(&run, &tree.entry(), &arguments)?;
    ensure(tree.requests().len() == requests, || {
        format!("requests {:?}", tree.requests())
    })?;
    let untouched = std::fs::read(&executable).map_err(|error| error.to_string())?;
    ensure(untouched == b"not relkit", || {
        "the shared cache was written".to_owned()
    })
}

fn a_replaced_archive_of_a_shared_cache_is_refused(shell: &Shell) -> Outcome {
    let tree = host_tree()?;
    let shared = shared_cache(&tree, shell)?;
    let kept = shared
        .join(&tree.archive().sha256)
        .join(&tree.archive().file);
    let requests = tree.requests().len();
    let shared = shared.to_string_lossy().into_owned();
    let size = tree.archive().size as usize;
    for (bytes, said) in [
        (vec![0; size], "has SHA-256 "),
        (vec![0; 10], "is 10 bytes"),
    ] {
        std::fs::write(&kept, bytes).map_err(|error| error.to_string())?;
        // Even a run that may download stops: the cache it was told to trust is wrong.
        for arguments in [&["audit", "--no-download"][..], &["audit"]] {
            let run = tree.run(
                shell,
                arguments,
                &[("RELKIT_PINNED_CACHE", Some(&shared))],
                b"",
            )?;
            run.refused(&["RELKIT_PINNED_CACHE does not hold the pinned relkit", said])?;
            nothing_published(&tree)?;
        }
    }
    ensure(tree.requests().len() == requests, || {
        format!("requests {:?}", tree.requests())
    })
}

fn a_foreign_digest_is_refused(shell: &Shell) -> Outcome {
    let tree = host_tree()?;
    let archive = tree.archive().clone();
    tree.mirror.set(
        &archive.file,
        Behaviour::Replace(vec![0; archive.size as usize]),
    );
    let run = tree.run(shell, &["--json"], &[], b"")?;

    run.refused(&[
        "after 3 attempts",
        &format!(
            "has SHA-256 {}",
            wrapper_suite_sha256(&vec![0; archive.size as usize])
        ),
        &format!("names {}", archive.sha256),
    ])?;
    ensure(tree.requests() == vec![get(&tree, 200); 3], || {
        format!("requests {:?}", tree.requests())
    })?;
    nothing_published(&tree)
}

fn wrapper_suite_sha256(bytes: &[u8]) -> String {
    conformance::sha256::hex_digest(bytes)
}

fn a_foreign_size_is_refused_before_the_digest(shell: &Shell) -> Outcome {
    let tree = host_tree()?;
    let archive = tree.archive().clone();
    tree.mirror
        .set(&archive.file, Behaviour::Replace(vec![0; 100]));
    let run = tree.run(shell, &["--json"], &[], b"")?;

    run.refused(&[
        "after 3 attempts",
        // The pin as the wrapper names it: relative from sh, absolute from PowerShell.
        "is 100 bytes, and ",
        &format!("relkit.pin names {}", archive.size),
    ])?;
    ensure(!run.stderr_text().contains("SHA-256 0"), || {
        format!("the digest was checked first: {run}")
    })?;
    ensure(tree.requests() == vec![get(&tree, 200); 3], || {
        format!("requests {:?}", tree.requests())
    })?;
    nothing_published(&tree)
}

fn a_cut_body_is_refused(shell: &Shell) -> Outcome {
    let tree = host_tree()?;
    let archive = tree.archive().clone();
    tree.mirror.set(
        &archive.file,
        Behaviour::Truncate(archive.size as usize / 2),
    );
    let run = tree.run(shell, &["--json"], &[], b"")?;

    run.refused(&[
        &format!("could not download {}", archive.file),
        "after 3 attempts",
    ])?;
    ensure(tree.requests() == vec![get(&tree, 200); 3], || {
        format!("requests {:?}", tree.requests())
    })?;
    nothing_published(&tree)
}

fn two_failures_then_success_take_three_attempts(shell: &Shell) -> Outcome {
    let tree = host_tree()?;
    tree.mirror
        .set(&tree.archive().file, Behaviour::FailFirst(2));
    let run = tree.run(shell, &["retried"], &[], b"")?;

    ensure(run.code == Some(0), || format!("{run}"))?;
    ran_entry(&run, &tree.entry(), &["retried"])?;
    let wanted = vec![get(&tree, 500), get(&tree, 500), get(&tree, 200)];
    ensure(tree.requests() == wanted, || {
        format!("requests {:?}", tree.requests())
    })?;
    // The pauses between the attempts: 1 s, then 2 s.
    ensure(run.elapsed >= Duration::from_millis(2900), || {
        format!("no pauses between attempts: {run}")
    })
}

fn a_refused_connection_is_tried_three_times(shell: &Shell) -> Outcome {
    let tree = host_tree()?;
    let address = refused_address()?;
    let run = tree.run(
        shell,
        &["--json"],
        &[("RELKIT_DOWNLOAD_URL", Some(address.as_str()))],
        b"",
    )?;

    run.refused(&["from RELKIT_DOWNLOAD_URL after 3 attempts"])?;
    ensure(!run.stderr_text().contains(&address[7..]), || {
        format!("the address was shown: {run}")
    })?;
    ensure(run.elapsed >= Duration::from_millis(2900), || {
        format!("no pauses between attempts: {run}")
    })?;
    nothing_published(&tree)
}

fn a_run_killed_mid_download_leaves_staging_that_a_later_miss_removes(shell: &Shell) -> Outcome {
    let tree = host_tree()?;
    let archive = tree.archive().clone();
    tree.mirror
        .set(&archive.file, Behaviour::Stall(archive.size as usize / 2));
    let mut child = tree.spawn(shell, &["killed"], &[])?;
    let waited = wait_for(RUN_LIMIT, "the download", || {
        !tree.requests().is_empty() && !tree.staged().is_empty()
    });
    // Let bytes of the body arrive before the kill.
    std::thread::sleep(Duration::from_millis(300));
    kill_tree(&mut child);
    waited?;

    let left = tree.staged();
    ensure(left.len() == 1, || format!("the killed run left {left:?}"))?;
    let directory = tree.cache().join(&archive.sha256);
    ensure(!directory.exists(), || {
        "the killed run created the entry's directory".to_owned()
    })?;

    // A day later the leftover is stale; another run's directory, created now, is not.
    let leftover = tree.partial().join(&left[0]);
    for entry in std::fs::read_dir(&leftover)
        .map_err(|e| e.to_string())?
        .flatten()
    {
        age(&entry.path(), Duration::from_secs(2 * 86_400))?;
    }
    age(&leftover, Duration::from_secs(2 * 86_400))?;
    let young = tree.partial().join("run.another-live-run");
    std::fs::create_dir_all(&young).map_err(|e| e.to_string())?;
    tree.mirror.set(&archive.file, Behaviour::Serve);
    let run = tree.run(shell, &["after"], &[], b"")?;

    ensure(run.code == Some(0), || format!("{run}"))?;
    ran_entry(&run, &tree.entry(), &["after"])?;
    let staged = tree.staged();
    ensure(staged == ["run.another-live-run"], || {
        format!("staged after the miss: {staged:?}")
    })
}

fn an_entry_published_during_a_download_is_kept_and_run(shell: &Shell) -> Outcome {
    let tree = host_tree()?;
    let archive = tree.archive().clone();
    tree.mirror
        .set(&archive.file, Behaviour::Pause(Duration::from_secs(3)));
    let child = tree.spawn_capturing(shell, &["raced"])?;
    // Once the run stages, it has looked for the entry and not found it.
    wait_for(RUN_LIMIT, "staging", || !tree.staged().is_empty())?;
    let winner = b"published by another run";
    place_entry(&tree.entry(), winner)?;
    let run = child.finish()?;

    ensure(run.code == Some(0), || format!("{run}"))?;
    ran_entry(&run, &tree.entry(), &["raced"])?;
    let mut expected = std::fs::read(program()).map_err(|e| e.to_string())?;
    expected.extend_from_slice(winner);
    let bytes = std::fs::read(tree.entry()).map_err(|e| e.to_string())?;
    ensure(bytes == expected, || {
        "the existing entry was written over".to_owned()
    })?;
    ensure(tree.requests() == [get(&tree, 200)], || {
        format!("requests {:?}", tree.requests())
    })?;
    let staged = tree.staged();
    ensure(staged.is_empty(), || {
        format!("staged entries left: {staged:?}")
    })
}

/// The signal a shell that crashed ends with.
const SIGSEGV: i32 = 11;

fn twelve_runs_race_to_one_entry(shell: &Shell) -> Outcome {
    // A shell that crashes before the wrapper says anything fails as a shell, not as a
    // wrapper: on a hosted macOS arm64 runner PowerShell 7 has ended one of a case's 120
    // racing starts with SIGSEGV and no output, in two runs of two. Such a round runs
    // again, once per case, and says so; a second crash fails the case.
    let mut crashed = false;
    let mut round = 0;
    while round < 10 {
        let tree = host_tree()?;
        let runs: Vec<_> = (0..12)
            .map(|_| tree.spawn_capturing(shell, &["race"]))
            .collect::<Result<_, _>>()?;
        let mut finished = Vec::new();
        for (index, run) in runs.into_iter().enumerate() {
            let run = run
                .finish()
                .map_err(|problem| format!("round {round}, run {index}: {problem}"))?;
            finished.push(run);
        }
        let crash = finished.iter().position(|run| {
            run.signal == Some(SIGSEGV) && run.stdout.is_empty() && run.stderr.is_empty()
        });
        if let Some(index) = crash {
            let run = &finished[index];
            if crashed {
                return Err(format!(
                    "round {round}, run {index}: the shell crashed again: {run}"
                ));
            }
            eprintln!(
                "round {round}, run {index}: the shell crashed before the wrapper spoke ({run}); \
                 the round runs again"
            );
            crashed = true;
            continue;
        }
        for (index, run) in finished.iter().enumerate() {
            ensure(run.code == Some(0), || {
                format!("round {round}, run {index}: {run}")
            })?;
            ran_entry(run, &tree.entry(), &["race"])
                .map_err(|problem| format!("round {round}, run {index}: {problem}"))?;
        }
        let mut names: Vec<String> = std::fs::read_dir(tree.cache())
            .map_err(|e| e.to_string())?
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        ensure(
            names == [".partial".to_owned(), tree.archive().sha256.clone()],
            || format!("round {round}: the cache holds {names:?}"),
        )?;
        let staged = tree.staged();
        ensure(staged.is_empty(), || {
            format!("round {round}: staged entries left: {staged:?}")
        })?;
        let requests = tree.requests().len();
        ensure((1..=12).contains(&requests), || {
            format!("round {round}: {requests} requests")
        })?;
        round += 1;
    }
    Ok(())
}

fn musl_without_a_pinned_build_is_refused_by_name(shell: &Shell) -> Outcome {
    let mut tree = Tree::new(
        &program(),
        Options {
            movable_loader: true,
            ..Options::default()
        },
    )?;
    if cfg!(windows) {
        // Git Bash stands for Linux by `uname`, the one fact the sh wrapper asks.
        let fake = tree.scratch.base.join("fake-bin");
        std::fs::create_dir_all(&fake).map_err(|e| e.to_string())?;
        std::fs::write(fake.join("uname"), "#!/bin/sh\necho \"Linux x86_64\"\n")
            .map_err(|e| e.to_string())?;
        tree.path_first.push(fake);
    }
    let architecture = std::env::consts::ARCH;
    std::fs::create_dir_all(tree.loader.parent().expect("a directory"))
        .map_err(|e| e.to_string())?;
    std::fs::write(&tree.loader, b"").map_err(|e| e.to_string())?;
    let run = tree.run(shell, &["--json"], &[], b"")?;
    run.refused(&[&format!(
        "no build for {architecture}-unknown-linux-musl is pinned in"
    )])?;
    ensure(tree.requests().is_empty(), || {
        format!("requests {:?}", tree.requests())
    })?;

    // Without the loader the same system is glibc.
    std::fs::remove_file(&tree.loader).map_err(|e| e.to_string())?;
    let run = tree.run(shell, &["glibc"], &[], b"")?;
    if cfg!(windows) {
        run.refused(&[&format!(
            "no build for {architecture}-unknown-linux-gnu is pinned in"
        )])
    } else {
        ensure(run.code == Some(0), || format!("{run}"))?;
        ran_entry(&run, &tree.entry(), &["glibc"])
    }
}

fn a_target_the_pin_does_not_name_is_refused_by_name(shell: &Shell) -> Outcome {
    let other = if cfg!(target_os = "macos") {
        "x86_64-unknown-linux-gnu"
    } else {
        "aarch64-apple-darwin"
    };
    let tree = Tree::new(
        &program(),
        Options {
            targets: vec![other.to_owned()],
            ..Options::default()
        },
    )?;
    let run = tree.run(shell, &["--json"], &[], b"")?;

    run.refused(&[&format!(
        "no build for {} is pinned in",
        pack::host_target()
    )])?;
    ensure(tree.requests().is_empty(), || {
        format!("requests {:?}", tree.requests())
    })
}

fn windows_on_arm_runs_the_arm_build_only_when_the_pin_names_it(shell: &Shell) -> Outcome {
    let arm = "aarch64-pc-windows-msvc";
    let x64 = "x86_64-pc-windows-msvc";
    let both = Tree::new(
        &program(),
        Options {
            targets: vec![x64.into(), arm.into()],
            ..Options::default()
        },
    )?;
    let run = both.run(
        shell,
        &["arm"],
        &[("PROCESSOR_ARCHITECTURE", Some("ARM64"))],
        b"",
    )?;
    ensure(run.code == Some(0), || format!("{run}"))?;
    let wanted = format!("GET {} 200", pack::archive_name(arm));
    ensure(both.requests() == [wanted.clone()], || {
        format!("requests {:?}, not [{wanted}]", both.requests())
    })?;
    let entry = both.cache().join(&both.packed[1].sha256).join("relkit.exe");
    ran_entry(&run, &entry, &["arm"])?;

    let only_x64 = host_tree()?;
    let run = only_x64.run(
        shell,
        &["x64"],
        &[("PROCESSOR_ARCHITECTURE", Some("ARM64"))],
        b"",
    )?;
    ensure(run.code == Some(0), || format!("{run}"))?;
    ran_entry(&run, &only_x64.entry(), &["x64"])?;

    // An x64 system never takes the ARM build.
    let intel = Tree::new(
        &program(),
        Options {
            targets: vec![x64.into(), arm.into()],
            ..Options::default()
        },
    )?;
    let run = intel.run(
        shell,
        &["x64"],
        &[("PROCESSOR_ARCHITECTURE", Some("AMD64"))],
        b"",
    )?;
    ensure(run.code == Some(0), || format!("{run}"))?;
    ran_entry(&run, &intel.entry(), &["x64"])
}

fn a_malformed_pin_is_refused_as_relkit_refuses_it(shell: &Shell) -> Outcome {
    let tree = host_tree()?;
    let asset = tree.archive().asset_line();
    let header = "format 1\nversion 1.0.0\nurl https://example.invalid/download\n";
    let twice = format!("pins {} twice", pack::host_target());
    let variants: [(String, &str); 8] = [
        (
            format!("{header}{asset}\r\n"),
            "line 4 has a carriage return",
        ),
        (
            format!("format 1\r\nversion 1.0.0\n{asset}\n"),
            "line 1 has a carriage return",
        ),
        (
            format!("{header}version 2.0.0\n{asset}\n"),
            "line 4 repeats version",
        ),
        (
            format!("{header}url https://example.invalid/other\n{asset}\n"),
            "line 4 repeats url",
        ),
        (
            format!("{header}{asset}"),
            "the last line does not end with LF",
        ),
        (
            format!("{header}mirror https://example.invalid\n{asset}\n"),
            "has an unknown key: mirror",
        ),
        (format!("{header}{asset}\n{asset}\n"), &twice),
        (
            format!("{header}# caf\u{e9}\n{asset}\n"),
            "line 4 has a carriage return, another control character or a byte that is not ASCII",
        ),
    ];
    for (text, phrase) in variants {
        tree.write(PIN, text.as_bytes())?;
        let run = tree.run(shell, &["--json"], &[], b"")?;
        run.refused(&[phrase])
            .map_err(|problem| format!("pin {text:?}: {problem}"))?;
    }
    ensure(tree.requests().is_empty(), || {
        format!("requests {:?}", tree.requests())
    })
}

fn standard_error_is_utf8_when_redirected(shell: &Shell) -> Outcome {
    let name = "\u{43f}\u{440}\u{43e}\u{435}\u{43a}\u{442}-\u{fc}";
    let tree = Tree::new(
        &program(),
        Options {
            parent: Some(name.to_owned()),
            ..Options::default()
        },
    )?;
    std::fs::remove_file(tree.root.join(PIN)).map_err(|e| e.to_string())?;
    let run = tree.run_command(tree.command(shell, &["--json"], &[], true)?, b"")?;

    run.refused(&["no pin beside the wrapper"])?;
    let text = String::from_utf8(run.stderr.clone())
        .map_err(|_| format!("standard error is not UTF-8: {:?}", run.stderr))?;
    ensure(text.contains(name), || {
        format!("standard error does not name {name}: {text:?}")
    })
}

/// Without curl the sh wrapper downloads with wget, through the same three attempts:
/// wget's own retries, up to 20 by default, are off.
fn wget_downloads_when_there_is_no_curl(shell: &Shell) -> Outcome {
    #[cfg(unix)]
    {
        let tree = host_tree()?;
        tree.remove_tool("curl")?;
        tree.mirror
            .set(&tree.archive().file, Behaviour::FailFirst(2));
        let run = tree.run(shell, &["wget"], &[], b"")?;
        ensure(run.code == Some(0), || format!("{run}"))?;
        ran_entry(&run, &tree.entry(), &["wget"])?;
        let wanted = vec![get(&tree, 500), get(&tree, 500), get(&tree, 200)];
        ensure(tree.requests() == wanted, || {
            format!("requests {:?}", tree.requests())
        })?;

        let cut = host_tree()?;
        cut.remove_tool("curl")?;
        let archive = cut.archive().clone();
        cut.mirror.set(
            &archive.file,
            Behaviour::Truncate(archive.size as usize / 2),
        );
        let run = cut.run(shell, &["--json"], &[], b"")?;
        run.refused(&["after 3 attempts", "wget exit"])?;
        ensure(cut.requests() == vec![get(&cut, 200); 3], || {
            format!("requests {:?}", cut.requests())
        })?;
        nothing_published(&cut)
    }
    #[cfg(not(unix))]
    {
        let _ = shell;
        Err("wget runs only off Windows".to_owned())
    }
}

/// Where a case applies: every shell, or the shells of some platforms.
#[derive(Clone, Copy)]
enum Applies {
    Everywhere,
    PowerShell,
    /// Linux, and Git Bash standing for it.
    LinuxSystems,
    Linux,
    /// The sh shells of Linux.
    LinuxSh,
    Windows,
}

type CaseFn = fn(&Shell) -> Outcome;

const CASES: &[(&str, CaseFn, Applies)] = &[
    (
        "redirects_a_release_plan_and_diagnostics",
        redirects_a_release_plan_and_diagnostics,
        Applies::PowerShell,
    ),
    (
        "standard_error_reads_as_relkit_wrote_it",
        standard_error_reads_as_relkit_wrote_it,
        Applies::PowerShell,
    ),
    (
        "runs_in_the_pushed_location",
        runs_in_the_pushed_location,
        Applies::PowerShell,
    ),
    (
        "refuses_a_non_filesystem_location",
        refuses_a_non_filesystem_location,
        Applies::PowerShell,
    ),
    (
        "a_miss_downloads_checks_publishes_and_runs_the_entry",
        a_miss_downloads_checks_publishes_and_runs_the_entry,
        Applies::Everywhere,
    ),
    (
        "a_hit_runs_the_entry_without_the_network",
        a_hit_runs_the_entry_without_the_network,
        Applies::Everywhere,
    ),
    (
        "xdg_cache_home_moves_the_cache",
        xdg_cache_home_moves_the_cache,
        Applies::Linux,
    ),
    (
        "no_cache_and_no_network_is_refused",
        no_cache_and_no_network_is_refused,
        Applies::Everywhere,
    ),
    (
        "no_download_and_no_cache_is_refused_before_any_request",
        no_download_and_no_cache_is_refused_before_any_request,
        Applies::Everywhere,
    ),
    (
        "a_shared_cache_gives_its_archive_without_a_request",
        a_shared_cache_gives_its_archive_without_a_request,
        Applies::Everywhere,
    ),
    (
        "a_replaced_archive_of_a_shared_cache_is_refused",
        a_replaced_archive_of_a_shared_cache_is_refused,
        Applies::Everywhere,
    ),
    (
        "a_foreign_digest_is_refused",
        a_foreign_digest_is_refused,
        Applies::Everywhere,
    ),
    (
        "a_foreign_size_is_refused_before_the_digest",
        a_foreign_size_is_refused_before_the_digest,
        Applies::Everywhere,
    ),
    (
        "a_cut_body_is_refused",
        a_cut_body_is_refused,
        Applies::Everywhere,
    ),
    (
        "two_failures_then_success_take_three_attempts",
        two_failures_then_success_take_three_attempts,
        Applies::Everywhere,
    ),
    (
        "a_refused_connection_is_tried_three_times",
        a_refused_connection_is_tried_three_times,
        Applies::Everywhere,
    ),
    (
        "a_run_killed_mid_download_leaves_staging_that_a_later_miss_removes",
        a_run_killed_mid_download_leaves_staging_that_a_later_miss_removes,
        Applies::Everywhere,
    ),
    (
        "an_entry_published_during_a_download_is_kept_and_run",
        an_entry_published_during_a_download_is_kept_and_run,
        Applies::Everywhere,
    ),
    (
        "twelve_runs_race_to_one_entry",
        twelve_runs_race_to_one_entry,
        Applies::Everywhere,
    ),
    (
        "musl_without_a_pinned_build_is_refused_by_name",
        musl_without_a_pinned_build_is_refused_by_name,
        Applies::LinuxSystems,
    ),
    (
        "a_target_the_pin_does_not_name_is_refused_by_name",
        a_target_the_pin_does_not_name_is_refused_by_name,
        Applies::Everywhere,
    ),
    (
        "windows_on_arm_runs_the_arm_build_only_when_the_pin_names_it",
        windows_on_arm_runs_the_arm_build_only_when_the_pin_names_it,
        Applies::Windows,
    ),
    (
        "a_malformed_pin_is_refused_as_relkit_refuses_it",
        a_malformed_pin_is_refused_as_relkit_refuses_it,
        Applies::Everywhere,
    ),
    (
        "standard_error_is_utf8_when_redirected",
        standard_error_is_utf8_when_redirected,
        Applies::Everywhere,
    ),
    (
        "wget_downloads_when_there_is_no_curl",
        wget_downloads_when_there_is_no_curl,
        Applies::LinuxSh,
    ),
];

fn applies(applies: Applies, shell: &Shell) -> bool {
    match applies {
        Applies::Everywhere => true,
        Applies::PowerShell => shell.kind == Kind::PowerShell,
        Applies::Linux => cfg!(target_os = "linux"),
        Applies::LinuxSh => cfg!(target_os = "linux") && shell.kind == Kind::Sh,
        Applies::LinuxSystems => {
            cfg!(target_os = "linux") || (cfg!(windows) && shell.kind == Kind::Sh)
        }
        Applies::Windows => cfg!(windows),
    }
}

fn main() {
    let arguments = Arguments::from_args();
    let mut trials = Vec::new();
    for shell in shells() {
        for &(name, case, scope) in CASES {
            if !applies(scope, shell) {
                continue;
            }
            let shell = shell.clone();
            trials.push(Trial::test(format!("{}::{name}", shell.name), move || {
                if let Err(missing) = &shell.program {
                    return Err(Failed::from(format!(
                        "{} is a shell of this platform and the machine has none: {missing}",
                        shell.name
                    )));
                }
                case(&shell).map_err(Failed::from)
            }));
        }
    }
    libtest_mimic::run(&arguments, trials).exit();
}

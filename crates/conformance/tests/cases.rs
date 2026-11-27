//! One test per file in `cases/`, named by the file without `.toml`, against the relkit
//! named by `RELKIT_UNDER_TEST`. Filter like any test: `cargo test --test cases -- push`,
//! or with several filters, a case running when it matches one of them.
//!
//! With `RELKIT_CONFORMANCE_LEDGER` naming a ledger in `ledgers/`, a case it lists is
//! shown as `[pending]` or `[differs]` and passes while its result still differs; see
//! `conformance::ledger`. Without it every case must be met.

use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::Arc;

use conformance::ledger::{LEDGER, Ledger};
use conformance::{Tools, UNDER_TEST, case_files, case_name, run_case, under_test};
use libtest_mimic::{Arguments, Failed, Trial};

/// The options libtest-mimic reads whose value is the next argument.
const VALUED_OPTIONS: [&str; 6] = [
    "--test-threads",
    "--logfile",
    "--skip",
    "--color",
    "--format",
    "-Z",
];

/// The command line split into what libtest-mimic parses and the filters. libtest-mimic
/// takes one positional filter, where libtest takes any number.
fn split_filters(command_line: impl IntoIterator<Item = OsString>) -> (Vec<OsString>, Vec<String>) {
    let mut options = Vec::new();
    let mut filters = Vec::new();
    let mut rest = command_line.into_iter();
    options.extend(rest.next());
    let mut only_filters = false;
    while let Some(argument) = rest.next() {
        match argument.to_str() {
            Some("--") if !only_filters => only_filters = true,
            Some(option) if !only_filters && option.len() > 1 && option.starts_with('-') => {
                let valued = VALUED_OPTIONS.contains(&option);
                options.push(argument);
                if valued {
                    options.extend(rest.next());
                }
            }
            Some(filter) => filters.push(filter.to_owned()),
            // Not UTF-8: libtest-mimic refuses it with its own message.
            None => options.push(argument),
        }
    }
    (options, filters)
}

/// The trials at least one of `filters` selects, each applied as libtest-mimic applies
/// its one filter, `--exact` and `--skip` included.
fn selected(trials: Vec<Trial>, arguments: &Arguments, filters: &[String]) -> Vec<Trial> {
    let each: Vec<Arguments> = filters
        .iter()
        .map(|filter| Arguments {
            filter: Some(filter.clone()),
            ..arguments.clone()
        })
        .collect();
    trials
        .into_iter()
        .filter(|trial| each.iter().any(|one| !one.is_filtered_out(trial)))
        .collect()
}

fn main() {
    let (options, mut filters) = split_filters(std::env::args_os());
    let mut arguments = Arguments::from_iter(options);
    if filters.len() <= 1 {
        arguments.filter = filters.pop();
    }
    let cases = case_files().unwrap_or_else(|problem| panic!("{problem}"));
    let names: Vec<String> = cases.iter().map(|path| case_name(path)).collect();

    let relkit = under_test(std::env::var_os(UNDER_TEST));
    match &relkit {
        Ok(path) => eprintln!("conformance: relkit under test: {}", path.display()),
        Err(problem) => eprintln!("conformance: {problem}"),
    }
    let ledger = Arc::new(Ledger::load(std::env::var_os(LEDGER), &names));
    match ledger.as_ref() {
        Ok(ledger) if ledger.name.is_empty() => {
            eprintln!("conformance: no ledger, every case must pass");
        }
        Ok(ledger) => {
            let (pending, differs) = ledger.counts();
            eprintln!(
                "conformance: ledger {}: {pending} pending, {differs} differs",
                ledger.name
            );
        }
        // Every case fails with the reason; a broken ledger never relaxes a run.
        Err(problem) => eprintln!("conformance: {problem}"),
    }

    let trials: Vec<Trial> = cases
        .into_iter()
        .zip(names)
        .map(|(path, name)| {
            let relkit = relkit.clone();
            let ledger = Arc::clone(&ledger);
            let kind = match ledger.as_ref() {
                Ok(ledger) => ledger.listing(&name).map(|listing| listing.table()),
                Err(_) => None,
            };
            let trial = Trial::test(name.clone(), move || {
                let relkit = relkit.map_err(Failed::from)?;
                let ledger = ledger.as_ref().as_ref().map_err(Failed::from)?;
                let tools = Tools {
                    stand_in_betterleaks: PathBuf::from(env!("CARGO_BIN_EXE_stand-in-betterleaks")),
                    stand_in_lychee: PathBuf::from(env!("CARGO_BIN_EXE_stand-in-lychee")),
                    stand_in_gh: PathBuf::from(env!("CARGO_BIN_EXE_stand-in-gh")),
                    stand_in_ssh: PathBuf::from(env!("CARGO_BIN_EXE_stand-in-ssh")),
                    case_command: PathBuf::from(env!("CARGO_BIN_EXE_stand-in-case-command")),
                    stand_in_git_cliff: PathBuf::from(env!("CARGO_BIN_EXE_stand-in-git-cliff")),
                };
                // A harness error ends the test here, whatever the ledger lists.
                let verdict = run_case(&path, &relkit, &tools).map_err(Failed::from)?;
                ledger.judge(&name, verdict).map_err(Failed::from)
            });
            match kind {
                Some(kind) => trial.with_kind(kind),
                None => trial,
            }
        })
        .collect();
    // Several filters are applied here; one is left to libtest-mimic, which then counts
    // the cases it filtered out.
    let trials = if filters.is_empty() {
        trials
    } else {
        selected(trials, &arguments, &filters)
    };
    libtest_mimic::run(&arguments, trials).exit();
}

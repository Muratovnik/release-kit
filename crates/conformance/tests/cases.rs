//! One test per file in `cases/`, named by the file without `.toml`, against the relkit
//! named by `RELKIT_UNDER_TEST`. Filter like any test: `cargo test --test cases -- push`.
//!
//! With `RELKIT_CONFORMANCE_LEDGER` naming a ledger in `ledgers/`, a case it lists is
//! shown as `[pending]` or `[differs]` and passes while its result still differs; see
//! `conformance::ledger`. Without it every case must be met.

use std::path::PathBuf;
use std::sync::Arc;

use conformance::ledger::{LEDGER, Ledger};
use conformance::{Tools, UNDER_TEST, case_files, case_name, run_case, under_test};
use libtest_mimic::{Arguments, Failed, Trial};

fn main() {
    let arguments = Arguments::from_args();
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

    let trials = cases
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
    libtest_mimic::run(&arguments, trials).exit();
}

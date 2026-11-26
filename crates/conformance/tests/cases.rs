//! One test per file in `cases/`, named by the file without `.toml`, against the relkit
//! named by `RELKIT_UNDER_TEST`. Filter like any test: `cargo test --test cases -- push`.

use std::path::{Path, PathBuf};

use conformance::{Tools, UNDER_TEST, run_case, under_test};
use libtest_mimic::{Arguments, Failed, Trial};

fn main() {
    let arguments = Arguments::from_args();
    let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join("cases");
    let mut cases: Vec<PathBuf> = std::fs::read_dir(&directory)
        .unwrap_or_else(|error| panic!("cannot read {}: {error}", directory.display()))
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "toml")
        })
        .collect();
    cases.sort();
    assert!(!cases.is_empty(), "no case in {}", directory.display());

    let relkit = under_test(std::env::var_os(UNDER_TEST));
    match &relkit {
        Ok(path) => eprintln!("conformance: relkit under test: {}", path.display()),
        Err(problem) => eprintln!("conformance: {problem}"),
    }
    let trials = cases
        .into_iter()
        .map(|path| {
            let name = path
                .file_stem()
                .expect("a case file has a name")
                .to_string_lossy()
                .into_owned();
            let relkit = relkit.clone();
            Trial::test(name, move || {
                let relkit = relkit.map_err(Failed::from)?;
                let tools = Tools {
                    stand_in_betterleaks: PathBuf::from(env!("CARGO_BIN_EXE_stand-in-betterleaks")),
                    stand_in_lychee: PathBuf::from(env!("CARGO_BIN_EXE_stand-in-lychee")),
                };
                run_case(&path, &relkit, &tools).map_err(Failed::from)
            })
        })
        .collect();
    libtest_mimic::run(&arguments, trials).exit();
}

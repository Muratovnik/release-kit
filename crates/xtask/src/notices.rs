//! `cargo xtask notices`: THIRD-PARTY-LICENSES.md, generated or checked.
//!
//! The released `relkit` executable statically links its dependencies, whose licenses
//! require their notices to travel with every copy; dist ships this file in each archive.
//! cargo-about writes it from `about.toml` and the template `about.hbs`, over the graph of
//! the `relkit` package alone (`--manifest-path crates/relkit/Cargo.toml`, no
//! `--workspace`): the conformance crate and the other workspace members do not ship.
//!
//!     cargo xtask notices generate    # after a dependency change
//!     cargo xtask notices check       # the gate: exits 1 on a stale file
//!     cargo xtask notices provision   # only fetch cargo-about
//!
//! Each action first provisions cargo-about when the engine cache has no copy, under
//! `cargo-about/<version>/`: its official release archive for this platform, refused
//! unless it has the digest pinned here, and never built with `cargo install`. A copy
//! that cannot be provisioned (no network, a platform without an archive, another
//! digest) fails the action, naming the cause. `check` regenerates into a scratch
//! directory and fails when the result differs from the committed file by a single byte.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use relkit::engines::{Asset, Pin};
use relkit::fault::Fault;
use relkit::process;

use crate::check;

pub const NOTICES: &str = "THIRD-PARTY-LICENSES.md";
const CONFIG: &str = "about.toml";
const TEMPLATE: &str = "about.hbs";
const MANIFEST: &str = "crates/relkit/Cargo.toml";
const GENERATE: &str = "cargo xtask notices generate";
pub const PROVISION: &str = "cargo xtask notices provision";
/// cargo metadata may download the locked crates the first time.
const GENERATE_TIMEOUT: Duration = Duration::from_secs(900);
/// How much of a difference `check` prints.
const DIFF_LINES: usize = 40;

#[derive(Clone, Copy, clap::ValueEnum)]
pub enum Action {
    Check,
    Generate,
    Provision,
}

const fn asset(
    platform: (&'static str, &'static str),
    filename: &'static str,
    sha256: &'static str,
    executable_sha256: &'static str,
) -> Asset {
    Asset {
        platform,
        filename,
        sha256,
        executable_sha256,
    }
}

/// The archive digests are those the release's per-archive `.sha256` files publish. The
/// executable digests were taken from those verified archives, so a cached copy is
/// checked against a stated value on every run.
pub const CARGO_ABOUT: Pin = Pin {
    name: "cargo-about",
    version: "0.9.3",
    repository: "EmbarkStudios/cargo-about",
    release: "0.9.3",
    assets: &[
        asset(
            ("darwin", "arm64"),
            "cargo-about-0.9.3-aarch64-apple-darwin.tar.gz",
            "45520df8680978a6e7c4023ace0e3f311c73efc208cd68e5a7f4ed4822fa0349",
            "d43f3ad43c48c36eb6c7a5abb2c7104396bea6117273cf0e6b74ad58add27af6",
        ),
        asset(
            ("linux", "arm64"),
            "cargo-about-0.9.3-aarch64-unknown-linux-musl.tar.gz",
            "eb4d9ff6ebd2518152a8308729431a04b3836e71d2bd5ead7aea69f91a71162e",
            "fcd4948a2b6bffbfc83112de0e6057ff664e23fb4da8fae37c51889e6770b792",
        ),
        asset(
            ("linux", "x64"),
            "cargo-about-0.9.3-x86_64-unknown-linux-musl.tar.gz",
            "3ad1e94ea1e63d69d1961f4fb15ccbbe9575d906111f96d2cb4dce6df48f71b4",
            "e902609296601f873c08ca912acea0c37b375128ea3940eb307a76080afb8211",
        ),
        asset(
            ("windows", "arm64"),
            "cargo-about-0.9.3-aarch64-pc-windows-msvc.tar.gz",
            "f05a79c38eeffa45098091f6325682ef0801a1078b4e706e024585fa2bfb641b",
            "445f03a8487ace635f88e059e2ea9ce44ded6f3a1665b884bfa9276a43a7d321",
        ),
        asset(
            ("windows", "x64"),
            "cargo-about-0.9.3-x86_64-pc-windows-msvc.tar.gz",
            "9e2942533ef1c592c4a70bdb384cae1550a3f5fc9ae40379b6662e3d2f16fe02",
            "1d865e2cd72823b466a64831462046e6c9f7b6fb5d2984abfc186ccba1df9d89",
        ),
    ],
    superseded: &[],
};

/// The verified cargo-about executable, downloading its archive when the cache lacks it.
pub fn cargo_about(root: &Path, command: &'static str) -> Result<PathBuf, Fault> {
    crate::engines::provisioned(&CARGO_ABOUT, root, command)
}

pub fn run(root: &Path, action: Action) -> i32 {
    let executable = match cargo_about(root, "notices") {
        Ok(executable) => executable,
        Err(fault) => {
            eprintln!("xtask notices: {fault}");
            return 1;
        }
    };
    match action {
        Action::Provision => {
            println!("{}", executable.display());
            0
        }
        Action::Check => check(&executable, root, &std::env::temp_dir()),
        Action::Generate => generate(&executable, root, &root.join(NOTICES)),
    }
}

/// Run cargo-about over the `relkit` package's graph into `output`; its exit code.
pub fn generate(cargo_about: &Path, root: &Path, output: &Path) -> i32 {
    let mut command = Command::new(cargo_about);
    command
        .args(["generate", "--locked", "--fail", "--manifest-path"])
        .arg(root.join(MANIFEST))
        .arg("--config")
        .arg(root.join(CONFIG))
        .arg("--output-file")
        .arg(output)
        .arg(root.join(TEMPLATE))
        .current_dir(root);
    let code = match process::run(command, check::passed_on(GENERATE_TIMEOUT)) {
        Ok(finished) => finished.returncode() as i32,
        Err(error) => {
            eprintln!(
                "xtask notices: {} {}",
                cargo_about.display(),
                check::described(&error, GENERATE_TIMEOUT)
            );
            return check::failed(&error);
        }
    };
    if code != 0 {
        eprintln!("xtask notices: cargo-about failed with exit {code}");
    }
    code
}

/// 0 when a fresh generation, in a directory below `scratch`, is byte for byte the
/// committed file, else 1.
pub fn check(cargo_about: &Path, root: &Path, scratch: &Path) -> i32 {
    let directory = match tempfile::Builder::new()
        .prefix("third-party-licenses-")
        .tempdir_in(scratch)
    {
        Ok(directory) => directory,
        Err(error) => {
            eprintln!("xtask notices: {}: {error}", scratch.display());
            return 1;
        }
    };
    let fresh = directory.path().join(NOTICES);
    if generate(cargo_about, root, &fresh) != 0 {
        return 1;
    }
    let fresh = match std::fs::read(&fresh) {
        Ok(bytes) => bytes,
        Err(error) => {
            eprintln!("xtask notices: {}: {error}", fresh.display());
            return 1;
        }
    };
    compare(std::fs::read(root.join(NOTICES)).ok().as_deref(), &fresh)
}

/// The verdict on the committed file (`None` when missing) against a fresh one.
fn compare(committed: Option<&[u8]>, fresh: &[u8]) -> i32 {
    let Some(committed) = committed else {
        eprintln!("xtask notices: {NOTICES} is missing; run `{GENERATE}`");
        return 1;
    };
    if committed == fresh {
        println!("xtask notices: {NOTICES} is current");
        return 0;
    }
    eprintln!(
        "xtask notices: {NOTICES} differs from what cargo-about generates now; \
         run `{GENERATE}` and commit the result"
    );
    for line in difference(committed, fresh) {
        eprintln!("{line}");
    }
    1
}

/// The first lines of the one region where the committed file and the fresh one differ:
/// everything between their common first and last lines.
fn difference(committed: &[u8], fresh: &[u8]) -> Vec<String> {
    let committed = String::from_utf8_lossy(committed);
    let fresh = String::from_utf8_lossy(fresh);
    let old: Vec<&str> = committed.split_inclusive('\n').collect();
    let new: Vec<&str> = fresh.split_inclusive('\n').collect();
    let head = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
    let tail = old[head..]
        .iter()
        .rev()
        .zip(new[head..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let shown = |line: &str| {
        line.trim_end_matches('\n')
            .trim_end_matches('\r')
            .to_owned()
    };
    let mut lines = vec![
        format!("--- {NOTICES} (committed)"),
        format!("+++ {NOTICES} (generated)"),
        format!("@@ from line {} @@", head + 1),
    ];
    lines.extend(
        old[head..old.len() - tail]
            .iter()
            .map(|line| format!("-{}", shown(line))),
    );
    lines.extend(
        new[head..new.len() - tail]
            .iter()
            .map(|line| format!("+{}", shown(line))),
    );
    lines.truncate(DIFF_LINES);
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The `.sha256` files of the cargo-about 0.9.3 release, as it publishes them.
    const PUBLISHED: &str = "\
45520df8680978a6e7c4023ace0e3f311c73efc208cd68e5a7f4ed4822fa0349 *cargo-about-0.9.3-aarch64-apple-darwin.tar.gz
eb4d9ff6ebd2518152a8308729431a04b3836e71d2bd5ead7aea69f91a71162e *cargo-about-0.9.3-aarch64-unknown-linux-musl.tar.gz
3ad1e94ea1e63d69d1961f4fb15ccbbe9575d906111f96d2cb4dce6df48f71b4 *cargo-about-0.9.3-x86_64-unknown-linux-musl.tar.gz
f05a79c38eeffa45098091f6325682ef0801a1078b4e706e024585fa2bfb641b *cargo-about-0.9.3-aarch64-pc-windows-msvc.tar.gz
9e2942533ef1c592c4a70bdb384cae1550a3f5fc9ae40379b6662e3d2f16fe02 *cargo-about-0.9.3-x86_64-pc-windows-msvc.tar.gz
";

    #[test]
    fn the_pin_is_the_sums_its_release_publishes() {
        let mut published: Vec<&str> = PUBLISHED.lines().collect();
        let mut pinned: Vec<String> = CARGO_ABOUT
            .assets
            .iter()
            .map(|asset| format!("{} *{}", asset.sha256, asset.filename))
            .collect();
        published.sort_unstable();
        pinned.sort_unstable();
        assert_eq!(pinned, published);
        assert!(
            CARGO_ABOUT
                .assets
                .iter()
                .all(|asset| asset.filename.contains(CARGO_ABOUT.version))
        );
    }

    #[test]
    fn a_current_file_passes_and_a_missing_or_stale_one_fails() {
        assert_eq!(compare(Some(b"a\nb\n"), b"a\nb\n"), 0);
        assert_eq!(compare(None, b"a\n"), 1);
        assert_eq!(compare(Some(b"a\nb\n"), b"a\nb"), 1);
    }

    #[test]
    fn the_difference_shows_the_changed_region_alone() {
        let lines = difference(b"same\nold\nend\n", b"same\nnew\nadded\nend\n");
        assert_eq!(
            lines[2..],
            ["@@ from line 2 @@", "-old", "+new", "+added"].map(String::from)
        );
        // A long difference is cut.
        let fresh: String = (0..100).map(|number| format!("{number}\n")).collect();
        assert_eq!(difference(b"", fresh.as_bytes()).len(), DIFF_LINES);
    }
}

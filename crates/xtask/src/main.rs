//! This repository's developer and release gates, run as `cargo xtask <command>` through
//! the alias in `.cargo/config.toml`, with nothing but the pinned Rust toolchain, Git and
//! a network connection for the first download of each pinned tool.
//!
//! - `check` runs every gate of this repository, the `integration` level (see
//!   [`check`]);
//! - `engines` provisions the pinned engines whose archives the conformance cases copy;
//! - `notices` generates THIRD-PARTY-LICENSES.md, checks that it is current, or only
//!   provisions cargo-about.
//!
//! Each tool is provisioned by relkit's own engine provisioning: its official release
//! archive, refused unless it has the pinned digest, into the engine cache
//! (`RELKIT_CACHE_DIR` when set, an external path needing
//! `RELKIT_APPROVED_EXTERNAL_CACHE` naming it, else the ignored `.cache/release-kit/`).
//! cargo-about, which only these gates run, goes into the project's cache when an external
//! one is neither approved nor holds it.

mod check;
mod engines;
mod notices;
mod search;
mod shell;
mod temporary;

use std::path::PathBuf;

use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(
    name = "cargo xtask",
    about = "This repository's developer and release gates"
)]
struct Arguments {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Run the Rust gates: cargo fmt, the license notices, cargo clippy, the build of
    /// relkit and cargo test of the workspace against that build.
    Check,
    /// Provision the pinned engines into the engine cache, where the conformance cases
    /// copy their archives from.
    Engines,
    /// Generate THIRD-PARTY-LICENSES.md, check that it is current, or only provision
    /// cargo-about.
    Notices {
        #[arg(value_enum)]
        action: notices::Action,
    },
}

/// The repository root: two levels above this crate.
fn root() -> PathBuf {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    dunce::canonicalize(&root).unwrap_or(root)
}

fn main() {
    let arguments = Arguments::parse();
    let root = root();
    let code = match arguments.command {
        Command::Check => check::run(&root),
        Command::Engines => engines::run(&root),
        Command::Notices { action } => notices::run(&root, action),
    };
    std::process::exit(code);
}

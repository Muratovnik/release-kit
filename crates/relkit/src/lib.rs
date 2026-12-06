//! relkit, the publication gate: the library behind the `relkit` executable.
//!
//! Every module of the implementation is declared here once, so work on one module
//! never edits a manifest another depends on.
//!
//! Where a comment names *the reference*, it means release-kit 0.37.x, the Python
//! implementation relkit replaces, which is no longer in this repository (the tree of
//! tag `v1.0.0` keeps it). relkit reproduces its behaviour except where
//! `crates/conformance/DIFFERENCES.md` records a difference.

pub mod audit;
pub mod binary_cache;
pub mod canonical;
pub mod changelog;
pub mod cli;
pub mod config;
pub mod delegate;
pub mod engines;
pub mod exposure;
pub mod fault;
pub mod git;
pub mod guard;
pub mod inventory;
pub mod notes;
pub mod output;
pub mod owner;
pub mod pin;
pub mod process;
pub mod protect;
pub mod release;
pub mod rules;
pub mod storage;
pub mod text;
pub mod update;
pub mod wrappers;

// The conformance suite's digest, which its JSON writer that `canonical`'s tests compare
// against names as `crate::sha256`.
#[cfg(test)]
#[path = "../../conformance/src/sha256.rs"]
mod sha256;

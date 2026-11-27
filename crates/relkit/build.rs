//! The version relkit reports, as `RELKIT_VERSION`.
//!
//! Until the native relkit is released under a version of its own, every build reports
//! a pre-release of 1.0.0, the version its first release is meant to carry. No published
//! release of release-kit has that version: those are the Python implementation's 0.x
//! releases. A pin or a cache entry naming this build can therefore never be taken for
//! one of them, and semantic versioning orders the pre-release after every 0.x release
//! and before 1.0.0 itself. The release that publishes the native relkit replaces this
//! with the package's own version.

const PILOT: &str = "1.0.0-pilot";

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rustc-env=RELKIT_VERSION={PILOT}");
}

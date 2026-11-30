//! The version `relkit` reports is the one its package declares in
//! `crates/relkit/Cargo.toml`, which the release reads through `[release] version_file`.
//! A build that reported another, say one fixed in the source, would publish archives
//! whose `--version` names a release they are not.

use std::path::Path;
use std::process::Command;

/// `version` of `[package]`, read from the manifest text itself.
fn declared_version() -> String {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
    let text = std::fs::read_to_string(&manifest).expect("the package manifest");
    let manifest: toml::Table = toml::from_str(&text).expect("a TOML manifest");
    manifest["package"]["version"]
        .as_str()
        .expect("a literal package version")
        .to_owned()
}

fn stdout(arguments: &[&str]) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_relkit"))
        .args(arguments)
        // This build, not the release the repository's pin names.
        .env("RELKIT_DELEGATE", "0")
        .output()
        .expect("relkit runs");
    assert!(output.status.success(), "relkit {arguments:?} failed");
    String::from_utf8(output.stdout).expect("UTF-8 output")
}

#[test]
fn version_names_the_package_version() {
    let version = declared_version();
    let first = stdout(&["--version"]);
    let first = first.lines().next().expect("a version line");
    assert!(
        first.starts_with(&format!("release-kit {version} (")),
        "{first:?} does not name {version}"
    );
}

#[test]
fn json_version_reports_the_package_version() {
    let version = declared_version();
    let text = stdout(&["--json", "--version"]);
    let envelope: serde_json::Value = serde_json::from_str(&text).expect("a JSON envelope");
    assert_eq!(envelope["tool_version"], version.as_str(), "{text}");
}

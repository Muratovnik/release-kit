//! What a release's files are judged for. The names, values and accounts are invented.

use std::io::Write;

use super::*;
use crate::config;
use crate::owner::OwnerRules;

const VALUE: &str = "invented-private-value";

fn policy() -> Policy {
    Policy {
        config: config::parse(std::path::Path::new("."), "").expect("relkit.toml"),
        owner: None,
        rules: OwnerRules {
            private_values: vec![VALUE.to_owned()],
            ..OwnerRules::default()
        },
    }
}

fn zip(members: &[(&str, &[u8])]) -> Vec<u8> {
    let mut archive = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, content) in members {
        archive
            .start_file(*name, zip::write::SimpleFileOptions::default())
            .expect("member");
        archive.write_all(content).expect("content");
    }
    archive.finish().expect("archive").into_inner()
}

fn tar_gz(members: &[(&str, &[u8])]) -> Vec<u8> {
    let encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    let mut archive = tar::Builder::new(encoder);
    for (name, content) in members {
        let mut header = tar::Header::new_gnu();
        header.set_size(content.len() as u64);
        header.set_mode(0o644);
        archive
            .append_data(&mut header, name, *content)
            .expect("member");
    }
    archive
        .into_inner()
        .and_then(flate2::write::GzEncoder::finish)
        .expect("archive")
}

/// The findings and unread notes of the release file `name`, and the names of what the
/// secret scanner is given.
fn judged(name: &str, content: &[u8]) -> (Vec<String>, Vec<String>, Vec<String>) {
    let policy = policy();
    let mut judge = ReleaseFiles::new(&policy, &["builder".to_owned(), "runner".to_owned()]);
    judge.commits(b"a committed fixture of invented-private-value\n");
    let mut made = Vec::new();
    judge
        .judge(name, content, &mut |file: Made| {
            made.push(file.name.to_owned());
            Ok::<_, ()>(())
        })
        .expect("judged");
    (
        judge.findings.iter().map(ToString::to_string).collect(),
        judge.unread,
        made,
    )
}

#[test]
fn a_private_value_and_the_machines_home_are_found_in_every_container() {
    let inner = zip(&[("deep/build.json", b"{\"by\": \"invented-private-value\"}")]);
    let outer = tar_gz(&[
        ("app/run.sh", b"#!/bin/sh\ncd /home/builder/src\n"),
        ("app/data.zip", &inner),
    ]);
    let (findings, unread, made) = judged("app.tar.gz", &outer);
    assert_eq!(
        findings,
        [
            "app.tar.gz/app/run.sh: home-directory (this machine's user, line 2)",
            "app.tar.gz/app/data.zip!/deep/build.json: private-value",
        ]
    );
    assert_eq!(unread, Vec::<String>::new());
    assert_eq!(made.len(), 2);
}

#[test]
fn a_committed_file_is_not_judged_again_whatever_its_line_endings() {
    let archive = zip(&[
        (
            "src/tests/fixture.txt",
            b"a committed fixture of invented-private-value\n",
        ),
        (
            "win/fixture.txt",
            b"a committed fixture of invented-private-value\r\n",
        ),
        ("generated.txt", b"nothing private\n"),
    ]);
    let (findings, _, made) = judged("source.zip", &archive);
    assert_eq!(findings, Vec::<String>::new());
    assert_eq!(made, ["source.zip/generated.txt"]);
}

#[test]
fn a_program_is_judged_by_its_text_in_bytes_and_in_utf_16() {
    let wide = |text: &str| -> Vec<u8> { text.encode_utf16().flat_map(u16::to_le_bytes).collect() };
    for text in [
        &b"C:\\Users\\builder\\src\\main.c"[..],
        &wide("C:\\Users\\builder\\src\\main.c"),
        &[&[1u8][..], &wide("C:\\Users\\builder\\src\\main.c")].concat(),
    ] {
        let program = [&b"\x7fELF\0\x01\0"[..], text, b"\0\xff\0"].concat();
        let (findings, _, _) = judged("app", &program);
        assert_eq!(findings, ["app: home-directory (this machine's user)"]);
    }
    let shared = b"\x7fELF\0/home/runner/work\0/home/other/dependency.c\0/users/builders/all\0";
    assert_eq!(judged("app", shared).0, Vec::<String>::new());
}

#[test]
fn a_private_name_is_reported_without_it() {
    let archive = zip(&[("invented-private-value/readme.txt", b"text\n")]);
    let (findings, _, made) = judged("app.zip", &archive);
    assert_eq!(
        findings,
        ["app.zip/(a private name): private-value (its name)"]
    );
    assert_eq!(made, ["app.zip/(a private name)"]);
}

#[test]
fn what_cannot_be_opened_is_a_finding_or_named_as_unread() {
    let archive = zip(&[("a.txt", &b"0123456789".repeat(400))]);
    let (findings, _, _) = judged("app.zip", &archive[..archive.len() / 2]);
    assert_eq!(findings, ["app.zip: archive-limit (could not be unpacked)"]);
    let mut nested = zip(&[("a.txt", b"text\n")]);
    for _ in 0..MAX_DEPTH {
        nested = zip(&[("n.zip", &nested)]);
    }
    let (findings, _, _) = judged("app.zip", &nested);
    assert_eq!(findings.len(), 1);
    assert!(findings[0].ends_with("archive-limit (archives nested too deeply)"));
    for (content, reason) in [
        (&b"7z\xbc\xaf\x27\x1c\0\0"[..], "app: 7z content"),
        (
            &b"MZ\0\0Inno Setup Setup Data\0"[..],
            "app: Inno Setup installer",
        ),
    ] {
        let (findings, unread, _) = judged("app", content);
        assert_eq!(findings, Vec::<String>::new());
        assert_eq!(unread, [reason]);
    }
}

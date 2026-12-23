//! Unit tests of what a payload's bytes carry besides its text: Git LFS pointers,
//! compressed formats the audit does not open, Git bundles and PNG metadata.

use super::*;

const OBJECT: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

fn pointer(oid_line: &str, size_line: &str, ending: &str) -> Vec<u8> {
    format!(
        "version https://git-lfs.github.com/spec/v1{ending}{oid_line}{ending}{size_line}{ending}"
    )
    .into_bytes()
}

fn found(relative: &str, payload: &[u8], forbid_png_metadata: bool) -> Vec<(String, String)> {
    let checks = Checks {
        text: TextOptions {
            relative_path: relative,
            ..TextOptions::default()
        },
        path: PathOptions::default(),
        forbid_png_metadata,
    };
    details(payload, &checks).details.into_iter().collect()
}

fn kinds(relative: &str, payload: &[u8]) -> Vec<String> {
    found(relative, payload, false)
        .into_iter()
        .map(|(kind, _)| kind)
        .collect()
}

#[test]
fn a_git_lfs_pointer_is_external_content() {
    let oid = format!("oid sha256:{OBJECT}");
    assert_eq!(
        found("asset.bin", &pointer(&oid, "size 123", "\n"), false),
        [(
            "external-content".to_owned(),
            "Git LFS object is outside the audited Git blob".to_owned()
        )]
    );
    // Any line ending str.splitlines() knows ends a line.
    assert!(is_lfs_pointer(&pointer(&oid, "size 0", "\r\n")));
    assert!(is_lfs_pointer(&pointer(&oid, "size 0", "\u{b}")));
}

#[test]
fn what_only_looks_like_a_git_lfs_pointer_is_not_one() {
    let oid = format!("oid sha256:{OBJECT}");
    let upper = format!("oid sha256:{}", OBJECT.to_uppercase());
    let short = format!("oid sha256:{}", &OBJECT[1..]);
    assert!(!is_lfs_pointer(&pointer(&upper, "size 1", "\n")));
    assert!(!is_lfs_pointer(&pointer(&short, "size 1", "\n")));
    assert!(!is_lfs_pointer(&pointer(&oid, "size 1k", "\n")));
    assert!(!is_lfs_pointer(&pointer(&oid, "size ", "\n")));
    assert!(!is_lfs_pointer(&pointer(&oid, "size 1", "\n")[1..]));
    // Larger than any pointer, or not ASCII.
    let mut large = pointer(&oid, "size 1", "\n");
    large.resize(4097, b'\n');
    assert!(!is_lfs_pointer(&large));
    let mut accented = pointer(&oid, "size 1", "\n");
    accented.extend_from_slice("é\n".as_bytes());
    assert!(!is_lfs_pointer(&accented));
    assert!(!is_lfs_pointer(b""));
}

#[test]
fn a_compressed_format_the_audit_does_not_open_is_external_content() {
    let gzip = b"\x1f\x8b\x08\x00\x00\x00\x00\x00\x00\xff";
    let mut tar = vec![b'x'; 300];
    tar[257..262].copy_from_slice(b"ustar");
    let detail = "compressed archive format is not safely inspected";
    for (relative, payload) in [
        ("asset.bin", &gzip[..]),
        ("notes.txt", &tar[..]),
        ("bundle.tar.GZ", b"plain text\n"),
        // A long s folds to s, as str.casefold() folds it.
        ("bundle.z\u{17f}t", b"plain text\n"),
    ] {
        assert_eq!(
            found(relative, payload, false),
            [("external-content".to_owned(), detail.to_owned())],
            "{relative}"
        );
    }
    assert!(found("asset.bin", b"\x1f", false).is_empty());
}

#[test]
fn a_zip_is_read_whatever_its_name_ends_in() {
    // An empty ZIP: its end record alone.
    let empty_zip = [b"PK\x05\x06".as_slice(), &[0; 18]].concat();
    assert!(found("asset.gz", &empty_zip, false).is_empty());
}

#[test]
fn an_embedded_git_bundle_is_an_external_repository() {
    assert_eq!(
        kinds("history/Old.BUNDLE", b"# v2 git bundle\n"),
        ["external-repository"]
    );
    assert_eq!(
        kinds("history/old.gitbundle", b"# v2 git bundle\n"),
        ["external-repository"]
    );
}

fn png(chunks: &[(&[u8; 4], &[u8])]) -> Vec<u8> {
    let mut bytes = PNG_SIGNATURE.to_vec();
    for (kind, data) in chunks {
        bytes.extend_from_slice(&u32::try_from(data.len()).expect("small").to_be_bytes());
        bytes.extend_from_slice(*kind);
        bytes.extend_from_slice(data);
        bytes.extend_from_slice(&[0; 4]);
    }
    bytes
}

#[test]
fn a_png_with_a_metadata_chunk_names_the_first_one() {
    let image = png(&[
        (b"IHDR", &[0; 13]),
        (b"zTXt", b"k\0\0x"),
        (b"tEXt", b"k\0v"),
    ]);
    assert_eq!(
        found("docs/Shot.PNG", &image, true),
        [("png-metadata".to_owned(), "PNG zTXt chunk".to_owned())]
    );
    // Only when forbidden, and only for a path that ends in .png.
    assert!(found("docs/shot.png", &image, false).is_empty());
    assert!(found("docs/shot.bin", &image, true).is_empty());
}

#[test]
fn a_png_ends_at_iend_and_a_cut_chunk_stream_cannot_rule_metadata_out() {
    let clean = png(&[(b"IHDR", &[0; 13]), (b"IEND", b""), (b"tEXt", b"k\0v")]);
    assert!(found("shot.png", &clean, true).is_empty());
    let mut cut = png(&[(b"IHDR", &[0; 13]), (b"IDAT", &[0; 64])]);
    cut.truncate(cut.len() - 10);
    assert_eq!(
        found("shot.png", &cut, true),
        [(
            "png-metadata".to_owned(),
            "PNG chunk stream is truncated; metadata cannot be ruled out".to_owned()
        )]
    );
    // Fewer than a chunk header's bytes after the signature end the stream.
    let mut short = png(&[(b"IHDR", &[0; 13])]);
    short.extend_from_slice(&[0; 11]);
    assert!(found("shot.png", &short, true).is_empty());
}

#[test]
fn the_owner_checks_keep_only_what_no_exclusion_suppresses() {
    let names = vec!["Someservice".to_owned()];
    let text = TextOptions {
        relative_path: "tests/fixture.toml",
        names: &names,
        ..TextOptions::default()
    };
    // A machine path and a climb out of the repository are public rules; the private
    // value is the owner's. The drive and the profile directory are split, so that this
    // source is no machine path to the repository's own audit.
    let content = concat!(
        "Someservice at C:",
        "\\Users\\someone\\x and ../../outside\n"
    );
    let all = Checks {
        text,
        path: PathOptions::default(),
        forbid_png_metadata: false,
    };
    assert_eq!(
        details(content.as_bytes(), &all)
            .details
            .keys()
            .collect::<Vec<_>>(),
        ["escapes-repository", "home-directory", "private-value"]
    );
    let found = owner_details(content.as_bytes(), text).details;
    assert_eq!(found.keys().collect::<Vec<_>>(), ["private-value"]);
    let gzip = b"\x1f\x8b\x08\x00";
    let found = owner_details(gzip, text).details;
    assert_eq!(found.keys().collect::<Vec<_>>(), ["external-content"]);
}

/// A ZIP of `members`, each a name and its content, as the `zip` crate writes it.
fn zip(members: &[(&str, &[u8])]) -> Vec<u8> {
    use std::io::Write as _;
    let mut writer = ::zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, content) in members {
        let options = ::zip::write::SimpleFileOptions::default();
        writer.start_file(*name, options).expect("a member");
        writer.write_all(content).expect("content");
    }
    writer.finish().expect("an archive").into_inner()
}

#[test]
fn an_archive_member_is_judged_by_the_checks_of_its_bytes() {
    let metadata = png(&[(b"IHDR", &[0; 13]), (b"tEXt", b"a\0b"), (b"IEND", b"")]);
    let payload = zip(&[
        ("clean.txt", b"clean\n"),
        ("data.gz", b"\x1f\x8b\x08\x00"),
        ("other.tgz", b"\x1f\x8b\x08\x00"),
        ("history.bundle", b"clean\n"),
        ("shot.png", &metadata),
    ]);
    // The first member to carry a kind names it.
    assert_eq!(
        found("release.zip", &payload, true),
        [
            (
                EXTERNAL_CONTENT.to_owned(),
                "archive entry data.gz; compressed archive format is not safely inspected"
                    .to_owned()
            ),
            (
                EXTERNAL_REPOSITORY.to_owned(),
                "archive entry history.bundle; embedded Git bundle history is not audited"
                    .to_owned()
            ),
            // The name of a bundle is a forbidden kind of file too.
            (
                crate::rules::FORBIDDEN_KIND.to_owned(),
                "archive entry history.bundle".to_owned()
            ),
            (
                PNG_METADATA.to_owned(),
                "archive entry shot.png; PNG tEXt chunk".to_owned()
            ),
        ]
    );
    // A member's PNG metadata is judged only where the policy forbids it.
    assert_eq!(
        kinds("release.zip", &payload),
        [
            EXTERNAL_CONTENT,
            EXTERNAL_REPOSITORY,
            crate::rules::FORBIDDEN_KIND
        ]
    );
}

#[test]
fn an_excluded_archive_is_judged_by_the_owners_rules_alone() {
    let names = vec!["Someservice".to_owned()];
    let private_paths = vec!["secret".to_owned()];
    let payload = zip(&[
        ("notes.txt", b"uses Someservice\n"),
        ("secret/plan.txt", b"clean\n"),
        ("Someservice/a.txt", b"clean\n"),
        ("data.gz", b"\x1f\x8b\x08\x00"),
        ("src/run.sh", b"cat ../../../outside\n"),
    ]);
    let text = TextOptions {
        relative_path: "fixtures/a.zip",
        names: &names,
        ..TextOptions::default()
    };
    let owner = owner_details(&payload, text);
    assert_eq!(
        owner.details.into_iter().collect::<Vec<_>>(),
        [
            (
                EXTERNAL_CONTENT.to_owned(),
                "archive entry data.gz; compressed archive format is not safely inspected"
                    .to_owned()
            ),
            (
                crate::rules::DECLARED_NAME.to_owned(),
                "archive entry notes.txt".to_owned()
            ),
        ]
    );
    assert!(!owner.owner_policy_member);
    // The repository's own rules find more in the same archive when it is not excluded.
    let checks = Checks {
        text,
        path: PathOptions {
            names: &names,
            private_paths: &private_paths,
            ..PathOptions::default()
        },
        forbid_png_metadata: false,
    };
    let all = details(&payload, &checks).details;
    assert_eq!(
        all.get(PRIVATE_PATH).map(String::as_str),
        Some("archive entry secret/plan.txt")
    );
    assert!(all.contains_key(crate::rules::ESCAPES_REPOSITORY));
}

#[test]
fn an_owner_policy_file_inside_an_archive_is_reported() {
    let payload = zip(&[("conf/.publication-owner.toml", b"clean\n")]);
    let text = TextOptions {
        relative_path: "fixtures/a.zip",
        ..TextOptions::default()
    };
    let owner = owner_details(&payload, text);
    assert!(owner.owner_policy_member);
    assert_eq!(
        owner.details.get(PRIVATE_PATH).map(String::as_str),
        Some("archive entry conf/.publication-owner.toml")
    );
    let plain = owner_details(&zip(&[("conf/owner.toml", b"clean\n")]), text);
    assert!(!plain.owner_policy_member);
}

#[test]
fn a_home_directory_is_placed_only_by_the_lines_of_the_file() {
    let home = concat!("/ho", "me/someone/src");
    let place = |payload: &[u8]| {
        let checks = Checks {
            text: TextOptions {
                relative_path: "notes.dat",
                ..TextOptions::default()
            },
            path: PathOptions::default(),
            forbid_png_metadata: false,
        };
        details(payload, &checks).details.remove("home-directory")
    };
    let text = format!("one\ntwo {home}\n");
    let placed = Some("line 2, column 5".to_owned());
    assert_eq!(place(text.as_bytes()), placed);
    let utf16: Vec<u8> = std::iter::once(0xFEFF)
        .chain(text.encode_utf16())
        .flat_map(u16::to_le_bytes)
        .collect();
    assert_eq!(place(&utf16), placed);
    // The invalid byte is replaced and the line stands; the ASCII runs repeat it.
    let invalid = [b"one \xff\n".as_slice(), &text.as_bytes()[4..]].concat();
    assert_eq!(place(&invalid), placed);
    // Binary, and UTF-16 without its mark, are read as text put together from them.
    let binary = [[0xff, 0x00].repeat(40), text.clone().into_bytes()].concat();
    assert_eq!(place(&binary), Some(String::new()));
    assert_eq!(place(&utf16[2..]), Some(String::new()));
    // A member of an archive is placed in the member.
    let archive = zip(&[("inner.txt", text.as_bytes())]);
    assert_eq!(
        place(&archive).as_deref(),
        Some("archive entry inner.txt; line 2, column 5")
    );
}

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
        forbid_png_metadata,
    };
    details(payload, &checks).into_iter().collect()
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
    // value is the owner's.
    let content = concat!(
        "Someservice at C:\\Users\\some",
        "one\\x and ../../outside\n"
    );
    let all = Checks {
        text,
        forbid_png_metadata: false,
    };
    assert_eq!(
        details(content.as_bytes(), &all).keys().collect::<Vec<_>>(),
        ["escapes-repository", "home-directory", "private-value"]
    );
    let found = owner_details(content.as_bytes(), text);
    assert_eq!(found.keys().collect::<Vec<_>>(), ["private-value"]);
    let gzip = b"\x1f\x8b\x08\x00";
    let found = owner_details(gzip, text);
    assert_eq!(found.keys().collect::<Vec<_>>(), ["external-content"]);
}

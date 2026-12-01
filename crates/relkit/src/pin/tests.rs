use super::*;

const LINUX: &str = "asset x86_64-unknown-linux-gnu relkit-x86_64-unknown-linux-gnu.tar.gz 4096 \
     0000000000000000000000000000000000000000000000000000000000000001";
const WINDOWS: &str = "asset x86_64-pc-windows-msvc relkit-x86_64-pc-windows-msvc.zip 8192 \
     00000000000000000000000000000000000000000000000000000000000000ff";

/// A pin as `update` writes it, with `lines` after the version and the URL.
fn pin(lines: &[&str]) -> String {
    let mut text = String::from(
        "# relkit pin: written by `relkit update`; review a change like code.\n\
         format 1\n\
         version 1.0.0\n\
         url https://example.invalid/release-kit/releases/download/v1.0.0\n",
    );
    for line in lines {
        text.push_str(line);
        text.push('\n');
    }
    text
}

fn refusal(text: &str) -> String {
    parse(text.as_bytes())
        .expect_err("the pin must be refused")
        .to_string()
}

#[test]
fn a_pin_as_update_writes_it_is_read_target_by_target() {
    let parsed = parse(pin(&[LINUX, WINDOWS]).as_bytes()).expect("a valid pin");

    assert_eq!(parsed.version, "1.0.0");
    assert_eq!(
        parsed.url,
        "https://example.invalid/release-kit/releases/download/v1.0.0"
    );
    assert_eq!(parsed.assets.len(), 2);
    let linux = parsed.asset("x86_64-unknown-linux-gnu").expect("pinned");
    assert_eq!(linux.file, "relkit-x86_64-unknown-linux-gnu.tar.gz");
    assert_eq!(linux.size, 4096);
    assert_eq!(linux.sha256, format!("{}1", "0".repeat(63)));
    assert_eq!(linux.archive(), Archive::TarGz);
    assert_eq!(
        linux.member("relkit"),
        "relkit-x86_64-unknown-linux-gnu/relkit"
    );
    let windows = parsed.asset("x86_64-pc-windows-msvc").expect("pinned");
    assert_eq!(windows.archive(), Archive::Zip);
    assert_eq!(windows.member("relkit.exe"), "relkit.exe");
    assert!(parsed.asset("aarch64-unknown-linux-musl").is_none());
}

#[test]
fn comments_blank_lines_and_runs_of_spaces_or_tabs_are_read_as_the_wrappers_read_them() {
    let text = "\n# a comment before the format\n   # an indented comment\nformat\t1\n\n\
                version  1.0.0-pilot\nurl https://example.invalid/d\n  \t\n"
        .to_owned()
        + &LINUX.replace(' ', " \t ")
        + "\n";

    let parsed = parse(text.as_bytes()).expect("a valid pin");

    assert_eq!(parsed.version, "1.0.0-pilot");
    assert_eq!(parsed.assets[0].target, "x86_64-unknown-linux-gnu");
}

#[test]
fn an_unknown_key_is_refused_by_name_and_line() {
    assert_eq!(
        refusal(&pin(&[LINUX, "mirror https://example.invalid/m"])),
        "line 6: unknown key `mirror`"
    );
}

#[test]
fn a_repeated_target_is_refused_by_name_with_its_first_line() {
    let again = LINUX.replace("4096", "4097");
    assert_eq!(
        refusal(&pin(&[LINUX, WINDOWS, &again])),
        "line 7: target `x86_64-unknown-linux-gnu` is pinned twice, first on line 5"
    );
}

#[test]
fn format_must_come_first_and_be_format_1() {
    assert_eq!(
        refusal(&format!("version 1.0.0\nformat 1\n{LINUX}\n")),
        "line 1: the first line is `format 1`, not `version`"
    );
    assert_eq!(
        refusal("# only a comment\nformat 2\n"),
        "line 2: pin format 2 is not one this relkit reads (format 1)"
    );
    assert_eq!(
        refusal(&pin(&[LINUX, "format 1"])),
        "line 6: `format` is repeated"
    );
    assert_eq!(
        refusal("# nothing but comments\n\n"),
        "the pin names no format"
    );
    assert_eq!(
        refusal(""),
        "the pin is empty; its first line is `format 1`"
    );
}

#[test]
fn a_carriage_return_is_refused_on_its_line() {
    let crlf = pin(&[LINUX]).replace('\n', "\r\n");
    assert_eq!(
        refusal(&crlf),
        "line 1: carriage return; the pin is written with LF line ends"
    );
    let one = pin(&[&format!("{LINUX}\r")]);
    assert_eq!(
        refusal(&one),
        "line 5: carriage return; the pin is written with LF line ends"
    );
}

#[test]
fn a_byte_that_is_not_ascii_and_a_control_character_are_refused() {
    let mut bytes = pin(&[LINUX]).into_bytes();
    let at = bytes.len() - 3;
    bytes[at] = 0xe9;
    assert_eq!(
        parse(&bytes).expect_err("not ASCII").to_string(),
        "line 5: byte 0xe9 is not ASCII"
    );
    assert_eq!(
        refusal(&pin(&["version\u{0b}1.0.0"])),
        "line 5: control character 0x0b"
    );
}

#[test]
fn a_last_line_without_its_line_end_is_refused() {
    let text = pin(&[LINUX]);
    assert_eq!(
        refusal(text.trim_end_matches('\n')),
        "line 5: the last line does not end with LF"
    );
}

#[test]
fn version_url_and_asset_are_each_required_and_version_and_url_appear_once() {
    let only_format = "format 1\n";
    assert_eq!(refusal(only_format), "the pin names no version");
    assert_eq!(
        refusal(&format!("format 1\nversion 1.0.0\n{LINUX}\n")),
        "the pin names no url"
    );
    assert_eq!(refusal(&pin(&[])), "the pin names no asset");
    assert_eq!(
        refusal(&pin(&[LINUX, "version 1.0.1"])),
        "line 6: `version` is repeated, first on line 3"
    );
    assert_eq!(
        refusal(&pin(&["url https://example.invalid/other"])),
        "line 5: `url` is repeated, first on line 4"
    );
}

#[test]
fn malformed_values_are_refused_by_value() {
    let digest = "0".repeat(64);
    for (line, expected) in [
        (
            "version 1.0.0 extra",
            "line 5: `version` takes one value".to_owned(),
        ),
        (
            "version 1.0.0;rm",
            "line 5: `1.0.0;rm` is not a version".to_owned(),
        ),
        (
            "asset x86_64-unknown-linux-gnu relkit.tar.gz 10",
            "line 5: `asset` takes a target, an archive, its size and its SHA-256 digest"
                .to_owned(),
        ),
        (
            &format!("asset x86/64 relkit.tar.gz 10 {digest}"),
            "line 5: `x86/64` is not a target".to_owned(),
        ),
        (
            &format!("asset t ../relkit.tar.gz 10 {digest}"),
            "line 5: `../relkit.tar.gz` is not an archive's file name".to_owned(),
        ),
        (
            &format!("asset t relkit.tar.xz 10 {digest}"),
            "line 5: archive `relkit.tar.xz` is neither a .tar.gz nor a .zip".to_owned(),
        ),
        (
            &format!("asset t relkit.zip +10 {digest}"),
            "line 5: `+10` is not a size in bytes".to_owned(),
        ),
        (
            &format!("asset t relkit.zip 0 {digest}"),
            "line 5: `0` is not a size in bytes".to_owned(),
        ),
        (
            &format!(
                "asset t relkit.zip 10 {}",
                digest.to_uppercase().replace('0', "A")
            ),
            format!(
                "line 5: `{}` is not a SHA-256 digest in lowercase hexadecimal",
                "A".repeat(64)
            ),
        ),
        (
            "asset t relkit.zip 10 abc",
            "line 5: `abc` is not a SHA-256 digest in lowercase hexadecimal".to_owned(),
        ),
    ] {
        assert_eq!(refusal(&pin(&[line])), expected, "{line}");
    }
}

#[test]
fn a_url_template_is_refused_rather_than_downloaded_as_written() {
    let text = "format 1\nversion 1.0.0\n\
                url https://example.invalid/download/v{version}/relkit-{target}\n";
    let message = refusal(text);
    assert!(message.starts_with("line 3: `url` is literal"), "{message}");
}

/// A pin names a build by its version, so the build this source makes must not claim a
/// version a Python release has: those are the Python implementation's 0.x releases.
/// The version is the one `crates/relkit/Cargo.toml` declares, read from its text.
#[test]
fn this_builds_version_orders_after_every_python_release() {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
    let manifest = std::fs::read_to_string(manifest).expect("the package manifest");
    let manifest: toml::Table = toml::from_str(&manifest).expect("a TOML manifest");
    let declared = manifest["package"]["version"]
        .as_str()
        .expect("a literal package version");

    let version = crate::output::VERSION;

    assert_eq!(version, declared);
    assert!(!version.contains('+'), "{version}");
    let release = version
        .split_once('-')
        .map_or(version, |(release, _)| release);
    let major: u64 = release
        .split('.')
        .next()
        .expect("major")
        .parse()
        .expect("number");
    assert!(major >= 1, "{version} must order after every 0.x release");
}

#[test]
fn the_layout_marker_tells_pin_zipapp_and_neither_apart() {
    let directory = tempfile::tempdir().expect("a tree");
    let root = directory.path();
    assert_eq!(layout(root).expect("examined"), Layout::Neither);

    std::fs::create_dir(root.join(".github")).expect(".github");
    std::fs::write(root.join(ZIPAPP_PATH), b"PK").expect("zipapp");
    assert_eq!(layout(root).expect("examined"), Layout::Zipapp);

    // The pin decides once it is there, whatever else the tree still carries.
    std::fs::write(root.join(PIN_PATH), pin(&[LINUX])).expect("pin");
    assert_eq!(layout(root).expect("examined"), Layout::Pin);

    std::fs::remove_file(root.join(ZIPAPP_PATH)).expect("remove the zipapp");
    assert_eq!(layout(root).expect("examined"), Layout::Pin);
}

#[test]
fn a_layout_file_that_is_not_a_file_is_refused_not_taken_for_absent() {
    let directory = tempfile::tempdir().expect("a tree");
    let root = directory.path();
    std::fs::create_dir_all(root.join(PIN_PATH)).expect("a directory in the pin's place");
    std::fs::write(root.join(ZIPAPP_PATH), b"PK").expect("zipapp");

    let refused = layout(root).expect_err("a directory is not an absent pin");

    assert_eq!(
        refused.to_string(),
        ".github/relkit.pin is not a file, so the tree's layout cannot be told"
    );
}

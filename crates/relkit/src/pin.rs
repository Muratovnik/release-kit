//! The pin file `.github/relkit.pin`: the release of relkit a repository runs, and for
//! each target the archive of that release with its size and SHA-256 digest.
//!
//! Format 1 is ASCII with LF line ends. Each line is a key and its values separated by
//! spaces or tabs; a line whose first visible character is `#` is a comment and a blank
//! line is ignored. The first line that is neither is `format 1`; then `version`, the
//! literal `url` of the release's downloads, and one
//! `asset <target> <file> <size> <sha256>` per target, the file a `.tar.gz` or `.zip`
//! archive. An unknown key, a repeated key or a repeated target is refused by name, as
//! is anything that would make the wrappers, which read the same file with `read`,
//! understand it differently: a carriage return, a byte that is not ASCII, a last line
//! without its line end.
//!
//! [`layout`] tells which tool layout a tree carries: the pin, the zipapp of the Python
//! implementation, or neither.

use std::fmt;
use std::path::Path;

use crate::fault::Fault;

/// Where a tree on the pin layout keeps its pin, relative to its root.
pub const PIN_PATH: &str = ".github/relkit.pin";
/// Where a tree on the zipapp layout keeps the Python implementation it runs.
pub const ZIPAPP_PATH: &str = ".github/relkit.pyz";

/// The only format this implementation reads.
pub const FORMAT: &str = "1";

/// A parsed pin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pin {
    pub version: String,
    /// The address the archives are downloaded from, as written: nothing is substituted.
    pub url: String,
    /// In the order the pin lists them.
    pub assets: Vec<Asset>,
}

/// One target's release archive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asset {
    /// The Rust target triple, such as `x86_64-unknown-linux-gnu`.
    pub target: String,
    /// The archive's file name at the download address.
    pub file: String,
    pub size: u64,
    /// The archive's digest in lowercase hexadecimal, as `sha256.sum` lists it: also the
    /// name of its entry in the binary cache.
    pub sha256: String,
}

/// How an archive is packed, from its file name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Archive {
    /// A gzipped tar with the executable in a directory named after the archive.
    TarGz,
    /// A ZIP archive with the executable at its root.
    Zip,
}

impl Asset {
    pub fn archive(&self) -> Archive {
        if self.file.ends_with(".zip") {
            Archive::Zip
        } else {
            Archive::TarGz
        }
    }

    /// The member of the archive that is the executable named `executable`, where the
    /// release puts it: `relkit-<target>/relkit` in `relkit-<target>.tar.gz`, `relkit.exe`
    /// at the root of `relkit-<target>.zip`.
    pub fn member(&self, executable: &str) -> String {
        match self.archive() {
            Archive::Zip => executable.to_owned(),
            Archive::TarGz => {
                let directory = self.file.strip_suffix(".tar.gz").unwrap_or(&self.file);
                format!("{directory}/{executable}")
            }
        }
    }
}

impl Pin {
    /// The archive pinned for `target`.
    pub fn asset(&self, target: &str) -> Option<&Asset> {
        self.assets.iter().find(|asset| asset.target == target)
    }

    /// The pin's text as `relkit update` writes it: ASCII with LF line ends, a comment
    /// saying what reads it, then `format`, `version`, `url` and one `asset` line per
    /// target in this pin's order. [`parse`] reads it back as the same pin.
    pub fn to_text(&self) -> String {
        let mut text = format!(
            "# relkit pin: written by `relkit update`; review a change like code.\n\
             # .github/relkit and .github/relkit.ps1 read it.\n\
             format {FORMAT}\nversion {}\nurl {}\n",
            self.version, self.url
        );
        for asset in &self.assets {
            text.push_str(&format!(
                "asset {} {} {} {}\n",
                asset.target, asset.file, asset.size, asset.sha256
            ));
        }
        text
    }
}

/// Why a pin was refused, with the line it was refused on when there is one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PinError {
    pub line: Option<usize>,
    pub message: String,
}

impl fmt::Display for PinError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.line {
            Some(line) => write!(formatter, "line {line}: {}", self.message),
            None => formatter.write_str(&self.message),
        }
    }
}

impl std::error::Error for PinError {}

fn refused(line: usize, message: impl Into<String>) -> PinError {
    PinError {
        line: Some(line),
        message: message.into(),
    }
}

/// Parse a pin of format 1 from its bytes.
pub fn parse(bytes: &[u8]) -> Result<Pin, PinError> {
    if bytes.is_empty() {
        return Err(PinError {
            line: None,
            message: format!("the pin is empty; its first line is `format {FORMAT}`"),
        });
    }
    if let Some(position) = bytes.iter().position(|byte| !byte.is_ascii()) {
        return Err(refused(
            line_of(bytes, position),
            format!("byte 0x{:02x} is not ASCII", bytes[position]),
        ));
    }
    // ASCII, so this cannot fail; the checks below work on characters.
    let text = std::str::from_utf8(bytes).expect("ASCII is UTF-8");
    let Some(body) = text.strip_suffix('\n') else {
        return Err(refused(
            text.split('\n').count(),
            "the last line does not end with LF",
        ));
    };

    let mut format_seen = false;
    let mut version: Option<(usize, String)> = None;
    let mut url: Option<(usize, String)> = None;
    let mut assets: Vec<(usize, Asset)> = Vec::new();
    for (index, line) in body.split('\n').enumerate() {
        let number = index + 1;
        if line.contains('\r') {
            return Err(refused(
                number,
                "carriage return; the pin is written with LF line ends",
            ));
        }
        if let Some(control) = line.chars().find(|c| c.is_ascii_control() && *c != '\t') {
            return Err(refused(
                number,
                format!("control character 0x{:02x}", u32::from(control)),
            ));
        }
        let fields: Vec<&str> = line.split([' ', '\t']).filter(|f| !f.is_empty()).collect();
        let Some((&key, values)) = fields.split_first() else {
            continue;
        };
        if key.starts_with('#') {
            continue;
        }
        if !format_seen {
            if key != "format" {
                return Err(refused(
                    number,
                    format!("the first line is `format {FORMAT}`, not `{key}`"),
                ));
            }
            match values {
                [FORMAT] => {}
                [other] => {
                    return Err(refused(
                        number,
                        format!(
                            "pin format {other} is not one this relkit reads (format {FORMAT})"
                        ),
                    ));
                }
                _ => return Err(refused(number, "`format` takes one value")),
            }
            format_seen = true;
            continue;
        }
        match key {
            "format" => return Err(refused(number, "`format` is repeated")),
            "version" => {
                let value = single(number, key, values)?;
                if !value
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || ".+-".contains(c))
                {
                    return Err(refused(number, format!("`{value}` is not a version")));
                }
                once(number, key, &mut version, value)?;
            }
            "url" => {
                let value = single(number, key, values)?;
                if value.contains(['{', '}']) {
                    return Err(refused(
                        number,
                        format!(
                            "`url` is literal, so `{value}` would be downloaded as written; \
                             write the release's address without placeholders"
                        ),
                    ));
                }
                once(number, key, &mut url, value)?;
            }
            "asset" => {
                let asset = asset(number, values)?;
                if let Some((first, _)) = assets.iter().find(|(_, a)| a.target == asset.target) {
                    return Err(refused(
                        number,
                        format!(
                            "target `{}` is pinned twice, first on line {first}",
                            asset.target
                        ),
                    ));
                }
                assets.push((number, asset));
            }
            other => return Err(refused(number, format!("unknown key `{other}`"))),
        }
    }
    let missing = |what: &str| PinError {
        line: None,
        message: format!("the pin names no {what}"),
    };
    if !format_seen {
        return Err(missing("format"));
    }
    let (_, version) = version.ok_or_else(|| missing("version"))?;
    let (_, url) = url.ok_or_else(|| missing("url"))?;
    if assets.is_empty() {
        return Err(missing("asset"));
    }
    Ok(Pin {
        version,
        url,
        assets: assets.into_iter().map(|(_, asset)| asset).collect(),
    })
}

fn single<'a>(number: usize, key: &str, values: &[&'a str]) -> Result<&'a str, PinError> {
    match values {
        [value] => Ok(value),
        _ => Err(refused(number, format!("`{key}` takes one value"))),
    }
}

fn once(
    number: usize,
    key: &str,
    slot: &mut Option<(usize, String)>,
    value: &str,
) -> Result<(), PinError> {
    if let Some((first, _)) = slot {
        return Err(refused(
            number,
            format!("`{key}` is repeated, first on line {first}"),
        ));
    }
    *slot = Some((number, value.to_owned()));
    Ok(())
}

fn asset(number: usize, values: &[&str]) -> Result<Asset, PinError> {
    let [target, file, size, sha256] = values else {
        return Err(refused(
            number,
            "`asset` takes a target, an archive, its size and its SHA-256 digest",
        ));
    };
    let plain = |value: &str| {
        !value.is_empty()
            && value
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "._+-".contains(c))
    };
    if !plain(target) {
        return Err(refused(number, format!("`{target}` is not a target")));
    }
    if !plain(file) || *file == "." || *file == ".." {
        return Err(refused(
            number,
            format!("`{file}` is not an archive's file name"),
        ));
    }
    if !(file.ends_with(".tar.gz") || file.ends_with(".zip")) {
        return Err(refused(
            number,
            format!("archive `{file}` is neither a .tar.gz nor a .zip"),
        ));
    }
    let size = size
        .bytes()
        .all(|byte| byte.is_ascii_digit())
        .then(|| size.parse::<u64>().ok())
        .flatten()
        .filter(|size| *size > 0)
        .ok_or_else(|| refused(number, format!("`{size}` is not a size in bytes")))?;
    if sha256.len() != 64
        || !sha256
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    {
        return Err(refused(
            number,
            format!("`{sha256}` is not a SHA-256 digest in lowercase hexadecimal"),
        ));
    }
    Ok(Asset {
        target: (*target).to_owned(),
        file: (*file).to_owned(),
        size,
        sha256: (*sha256).to_owned(),
    })
}

/// The 1-based line of the byte at `position`.
fn line_of(bytes: &[u8], position: usize) -> usize {
    bytes[..position]
        .iter()
        .filter(|byte| **byte == b'\n')
        .count()
        + 1
}

/// The tool layout a tree carries, as a release command needs to know it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layout {
    /// `.github/relkit.pin`: the tree runs the pinned native relkit, whatever else it has.
    Pin,
    /// `.github/relkit.pyz` and no pin: the tree runs the Python implementation's zipapp.
    Zipapp,
    /// Neither: the tree has not adopted a pinned relkit.
    Neither,
}

/// The layout of the tree at `root`. Only a file that is not there counts as absent;
/// any other answer, such as a directory in the file's place or a permission error, is
/// refused with the file's name, so a tree is never judged by a layout it may not have.
pub fn layout(root: &Path) -> Result<Layout, Fault> {
    if present(&root.join(PIN_PATH), PIN_PATH)? {
        return Ok(Layout::Pin);
    }
    if present(&root.join(ZIPAPP_PATH), ZIPAPP_PATH)? {
        return Ok(Layout::Zipapp);
    }
    Ok(Layout::Neither)
}

fn present(path: &Path, shown: &str) -> Result<bool, Fault> {
    match std::fs::metadata(path) {
        Ok(metadata) if metadata.is_file() => Ok(true),
        Ok(_) => Err(Fault::Failed(format!(
            "{shown} is not a file, so the tree's layout cannot be told"
        ))),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(Fault::Failed(format!(
            "{shown} cannot be examined, so the tree's layout cannot be told: {error}"
        ))),
    }
}

#[cfg(test)]
mod tests;

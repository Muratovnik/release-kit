//! Release archives of an executable, packed as relkit's release publishes them, so a
//! case can serve the relkit under test the way a release serves the real one.
//!
//! The layout is dist's: `relkit-<target>.tar.gz` holds the executable in a directory
//! named after the archive (`relkit-<target>/relkit`), `relkit-<target>.zip` holds it at
//! its root (`relkit.exe`), each beside a README; Windows targets get the ZIP, every
//! other target the tar.gz; and `sha256.sum` lists `<digest> *<file>` for each archive.
//!
//! The suite has no archive dependency, and it needs none: the members are stored, not
//! compressed (deflate's stored blocks inside the gzip, method 0 in the ZIP), which
//! every reader accepts and which keeps the packer a few dozen lines. The stand-in
//! zipapp of the legacy layout is deflated with the fixed codes, each byte a literal.

use std::path::Path;

use crate::sha256;

/// The checksum file the release publishes beside its archives.
pub const SUMS: &str = "sha256.sum";

/// One packed archive, as a pin's `asset` line names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Packed {
    pub target: String,
    pub file: String,
    pub size: u64,
    pub sha256: String,
}

impl Packed {
    /// The pin line for this archive: `asset <target> <file> <size> <sha256>`.
    pub fn asset_line(&self) -> String {
        format!(
            "asset {} {} {} {}",
            self.target, self.file, self.size, self.sha256
        )
    }
}

/// The target triple this suite was built for, in the names a release uses.
pub fn host_target() -> String {
    let architecture = std::env::consts::ARCH;
    let environment = if cfg!(target_env = "musl") {
        "musl"
    } else if cfg!(target_env = "gnu") {
        "gnu"
    } else {
        "msvc"
    };
    match std::env::consts::OS {
        "windows" => format!("{architecture}-pc-windows-{environment}"),
        "macos" => format!("{architecture}-apple-darwin"),
        "linux" => format!("{architecture}-unknown-linux-{environment}"),
        other => format!("{architecture}-unknown-{other}"),
    }
}

fn is_windows(target: &str) -> bool {
    target.contains("-windows-")
}

/// The executable's name inside an archive for `target`.
pub fn executable_name(target: &str) -> &'static str {
    if is_windows(target) {
        "relkit.exe"
    } else {
        "relkit"
    }
}

/// The archive's file name for `target`.
pub fn archive_name(target: &str) -> String {
    if is_windows(target) {
        format!("relkit-{target}.zip")
    } else {
        format!("relkit-{target}.tar.gz")
    }
}

/// The README every archive of the first release carries beside the executable.
pub const README: &[u8] = b"# relkit\n\nPacked by the conformance suite.\n";

/// Pack `executable` as the release archive for `target` into `directory`.
pub fn pack(executable: &Path, target: &str, directory: &Path) -> Result<Packed, String> {
    pack_with_readme(executable, target, directory, README)
}

/// [`pack`] with `readme` beside the executable: another README makes another archive,
/// and another digest, of the same executable.
pub fn pack_with_readme(
    executable: &Path,
    target: &str,
    directory: &Path,
    readme: &[u8],
) -> Result<Packed, String> {
    let bytes = std::fs::read(executable)
        .map_err(|error| format!("cannot read {}: {error}", executable.display()))?;
    let file = archive_name(target);
    let name = executable_name(target);
    let archive = if is_windows(target) {
        zip(&[("README.md", readme, 0o644), (name, &bytes, 0o755)])?
    } else {
        let directory = file.trim_end_matches(".tar.gz");
        let tar = tar(&[
            (&format!("{directory}/README.md"), readme, 0o644),
            (&format!("{directory}/{name}"), &bytes, 0o755),
        ])?;
        gzip(&tar)
    };
    std::fs::create_dir_all(directory)
        .map_err(|error| format!("cannot create {}: {error}", directory.display()))?;
    let path = directory.join(&file);
    std::fs::write(&path, &archive)
        .map_err(|error| format!("cannot write {}: {error}", path.display()))?;
    Ok(Packed {
        target: target.to_owned(),
        file,
        size: archive.len() as u64,
        sha256: sha256::hex_digest(&archive),
    })
}

/// Write `sha256.sum` for `packed` into `directory`, one `<digest> *<file>` line each,
/// as the release writes it.
pub fn write_sums(directory: &Path, packed: &[Packed]) -> Result<(), String> {
    let text: String = packed
        .iter()
        .map(|archive| format!("{} *{}\n", archive.sha256, archive.file))
        .collect();
    let path = directory.join(SUMS);
    std::fs::write(&path, text).map_err(|error| format!("cannot write {}: {error}", path.display()))
}

// CRC-32 (IEEE 802.3, reflected), which both gzip and ZIP carry.

const fn crc_table() -> [u32; 256] {
    let mut table = [0u32; 256];
    let mut index = 0;
    while index < 256 {
        let mut value = index as u32;
        let mut bit = 0;
        while bit < 8 {
            value = if value & 1 == 1 {
                0xedb8_8320 ^ (value >> 1)
            } else {
                value >> 1
            };
            bit += 1;
        }
        table[index] = value;
        index += 1;
    }
    table
}

const CRC_TABLE: [u32; 256] = crc_table();

pub fn crc32(bytes: &[u8]) -> u32 {
    !bytes.iter().fold(!0u32, |crc, byte| {
        CRC_TABLE[((crc ^ u32::from(*byte)) & 0xff) as usize] ^ (crc >> 8)
    })
}

/// `bytes` as one gzip member of stored deflate blocks.
fn gzip(bytes: &[u8]) -> Vec<u8> {
    // Magic, deflate, no flags, no time, no extra flags, an unknown system.
    let mut out = vec![0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 255];
    let mut blocks = bytes.chunks(0xffff).peekable();
    if blocks.peek().is_none() {
        out.extend_from_slice(&[1, 0, 0, 0xff, 0xff]);
    }
    while let Some(block) = blocks.next() {
        let last = blocks.peek().is_none();
        let length = block.len() as u16;
        out.push(u8::from(last));
        out.extend_from_slice(&length.to_le_bytes());
        out.extend_from_slice(&(!length).to_le_bytes());
        out.extend_from_slice(block);
    }
    out.extend_from_slice(&crc32(bytes).to_le_bytes());
    out.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
    out
}

/// A POSIX ustar archive of regular files (name, bytes, mode), with an entry for each
/// directory before the first file in it, as release tooling writes one.
fn tar(files: &[(&str, &[u8], u32)]) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let mut directories: Vec<String> = Vec::new();
    for (name, bytes, mode) in files {
        if let Some((directory, _)) = name.rsplit_once('/') {
            let directory = format!("{directory}/");
            if !directories.contains(&directory) {
                out.extend_from_slice(&tar_header(&directory, 0o755, 0, b'5')?);
                directories.push(directory);
            }
        }
        out.extend_from_slice(&tar_header(name, *mode, bytes.len() as u64, b'0')?);
        out.extend_from_slice(bytes);
        out.resize(out.len().next_multiple_of(512), 0);
    }
    out.resize(out.len() + 1024, 0);
    Ok(out)
}

fn tar_header(name: &str, mode: u32, size: u64, kind: u8) -> Result<[u8; 512], String> {
    let mut header = [0u8; 512];
    if name.len() > 100 {
        return Err(format!("{name} is longer than a tar name may be"));
    }
    let octal = |field: &mut [u8], value: u64| {
        let digits = format!("{value:0width$o}", width = field.len() - 1);
        field[..digits.len()].copy_from_slice(digits.as_bytes());
    };
    header[..name.len()].copy_from_slice(name.as_bytes());
    octal(&mut header[100..108], u64::from(mode));
    octal(&mut header[108..116], 0);
    octal(&mut header[116..124], 0);
    octal(&mut header[124..136], size);
    octal(&mut header[136..148], 0);
    header[148..156].fill(b' ');
    header[156] = kind;
    header[257..263].copy_from_slice(b"ustar\0");
    header[263..265].copy_from_slice(b"00");
    octal(&mut header[329..337], 0);
    octal(&mut header[337..345], 0);
    let sum: u32 = header.iter().map(|byte| u32::from(*byte)).sum();
    let digits = format!("{sum:06o}\0 ");
    header[148..156].copy_from_slice(digits.as_bytes());
    Ok(header)
}

/// A ZIP archive of deflated files (name, bytes, Unix mode), each under its own name, as
/// the zipapps of release-kit 0.37.x were built: no member's text can be read in the
/// archive's bytes, so an audit of a tree that tracks it judges it as it judges a real one.
pub fn deflated_zip(files: &[(&str, &[u8], u32)]) -> Result<Vec<u8>, String> {
    zip_of(files, true)
}

/// A ZIP archive of stored files (name, bytes, Unix mode) at its root.
fn zip(files: &[(&str, &[u8], u32)]) -> Result<Vec<u8>, String> {
    zip_of(files, false)
}

/// A ZIP archive of `files`, each stored or, with `deflate`, deflated.
fn zip_of(files: &[(&str, &[u8], u32)], deflate: bool) -> Result<Vec<u8>, String> {
    let too_large = || "a member is too large for a ZIP without ZIP64".to_owned();
    let mut out = Vec::new();
    let mut central = Vec::new();
    for (name, bytes, mode) in files {
        let offset = u32::try_from(out.len()).map_err(|_| too_large())?;
        let size = u32::try_from(bytes.len()).map_err(|_| too_large())?;
        let data = if deflate {
            fixed_deflate(bytes)
        } else {
            bytes.to_vec()
        };
        let packed = u32::try_from(data.len()).map_err(|_| too_large())?;
        let crc = crc32(bytes);
        let name_length = name.len() as u16;
        // Version 1.0 and stored, or version 2.0 and deflated; no flags, 1980-01-01 00:00.
        let (version, method) = if deflate { (20u16, 8u16) } else { (10, 0) };
        let common = |record: &mut Vec<u8>| {
            for value in [version, 0, method, 0, 0x21] {
                record.extend_from_slice(&value.to_le_bytes());
            }
            record.extend_from_slice(&crc.to_le_bytes());
            record.extend_from_slice(&packed.to_le_bytes());
            record.extend_from_slice(&size.to_le_bytes());
            record.extend_from_slice(&name_length.to_le_bytes());
            record.extend_from_slice(&0u16.to_le_bytes());
        };
        out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        common(&mut out);
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(&data);

        central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        // Made by Unix, so the mode in the external attributes is read.
        central.extend_from_slice(&0x0314u16.to_le_bytes());
        common(&mut central);
        for value in [0u16, 0, 0] {
            central.extend_from_slice(&value.to_le_bytes());
        }
        central.extend_from_slice(&((0o100000 | mode) << 16).to_le_bytes());
        central.extend_from_slice(&offset.to_le_bytes());
        central.extend_from_slice(name.as_bytes());
    }
    let start = u32::try_from(out.len()).map_err(|_| too_large())?;
    let length = central.len() as u32;
    let count = files.len() as u16;
    out.extend_from_slice(&central);
    out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    for value in [0u16, 0, count, count] {
        out.extend_from_slice(&value.to_le_bytes());
    }
    out.extend_from_slice(&length.to_le_bytes());
    out.extend_from_slice(&start.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    Ok(out)
}

/// `bytes` as one final raw deflate block with the fixed Huffman codes, each byte a
/// literal: no back-references, so the packer stays short, and every byte's code is cut
/// across the bit stream.
fn fixed_deflate(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len() + bytes.len() / 8 + 3);
    let mut held = 0u32;
    let mut count = 0u32;
    // Bits go in from the least significant; a Huffman code goes in from its first bit.
    let mut put = |value: u32, length: u32, out: &mut Vec<u8>| {
        held |= value << count;
        count += length;
        while count >= 8 {
            out.push(held as u8);
            held >>= 8;
            count -= 8;
        }
    };
    let code = |value: u32, length: u32| value.reverse_bits() >> (32 - length);
    // The last block, with the fixed codes.
    put(1, 1, &mut out);
    put(1, 2, &mut out);
    for byte in bytes {
        let literal = u32::from(*byte);
        if literal < 144 {
            put(code(0x30 + literal, 8), 8, &mut out);
        } else {
            put(code(0x190 + literal - 144, 9), 9, &mut out);
        }
    }
    // The end of the block, code 256: seven zero bits, then the last byte's padding.
    put(0, 7, &mut out);
    put(0, 7, &mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixed_deflate_writes_each_byte_as_its_literal_code() {
        // What zlib writes for these inputs at its fixed-code level.
        assert_eq!(fixed_deflate(b""), [0x03, 0x00]);
        assert_eq!(fixed_deflate(b"a"), [0x4b, 0x04, 0x00]);
        // A byte from 144 takes the nine-bit codes: 0xff is 111111111.
        assert_eq!(fixed_deflate(&[0xff]), [0xfb, 0x0f, 0x00]);
    }

    #[test]
    fn crc32_is_the_ieee_checksum() {
        // The check value every CRC-32/ISO-HDLC implementation publishes.
        assert_eq!(crc32(b"123456789"), 0xcbf4_3926);
        assert_eq!(crc32(b""), 0);
    }

    #[test]
    fn a_stored_gzip_splits_into_blocks_and_ends_with_the_checksum_and_size() {
        let data = vec![7u8; 0xffff + 3];
        let out = gzip(&data);
        assert_eq!(&out[..3], &[0x1f, 0x8b, 8]);
        // The first block is not the last; the second is, and holds the rest.
        assert_eq!(out[10], 0);
        assert_eq!(&out[11..15], &[0xff, 0xff, 0, 0]);
        let second = 10 + 5 + 0xffff;
        assert_eq!(out[second], 1);
        assert_eq!(&out[second + 1..second + 5], &[3, 0, 0xfc, 0xff]);
        let tail = &out[out.len() - 8..];
        assert_eq!(&tail[..4], &crc32(&data).to_le_bytes());
        assert_eq!(&tail[4..], &((0xffff + 3) as u32).to_le_bytes());
    }

    #[test]
    fn a_tar_header_carries_its_name_mode_size_and_checksum() {
        let header = tar_header("relkit-t/relkit", 0o755, 10, b'0').expect("header");
        assert_eq!(&header[..15], b"relkit-t/relkit");
        assert_eq!(&header[100..108], b"0000755\0");
        assert_eq!(&header[124..136], b"00000000012\0");
        let mut blank = header;
        blank[148..156].fill(b' ');
        let sum: u32 = blank.iter().map(|byte| u32::from(*byte)).sum();
        assert_eq!(&header[148..156], format!("{sum:06o}\0 ").as_bytes());
        assert!(tar_header(&"x".repeat(101), 0o644, 0, b'0').is_err());
    }

    #[test]
    fn targets_name_their_archive_and_executable_as_the_release_does() {
        assert_eq!(
            archive_name("x86_64-pc-windows-msvc"),
            "relkit-x86_64-pc-windows-msvc.zip"
        );
        assert_eq!(executable_name("x86_64-pc-windows-msvc"), "relkit.exe");
        assert_eq!(
            archive_name("aarch64-apple-darwin"),
            "relkit-aarch64-apple-darwin.tar.gz"
        );
        assert_eq!(executable_name("x86_64-unknown-linux-gnu"), "relkit");
        let host = host_target();
        assert!(host.starts_with(std::env::consts::ARCH), "{host}");
    }
}

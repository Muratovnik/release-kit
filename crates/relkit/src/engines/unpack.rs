//! The one executable a release archive carries, written out and hashed in one pass.
//!
//! Only the one member asked for is read: for an engine, the member whose base name is
//! the executable's; for a pinned relkit, the member at the place its release puts it.
//! Nothing else in the archive is unpacked, and no path the archive names is created.

use std::fs::File;
use std::io::{self, Read, Write};
use std::path::Path;

use sha2::{Digest, Sha256};

use crate::fault::Fault;

/// Hex SHA-256 of everything `reader` yields.
pub fn sha256(mut reader: impl Read) -> io::Result<String> {
    let mut digest = Sha256::new();
    let mut buffer = vec![0; 1024 * 1024];
    loop {
        let read = reader.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        digest.update(&buffer[..read]);
    }
    Ok(hex(&digest.finalize()))
}

/// Hex SHA-256 of the file at `path`.
pub fn file_sha256(path: &Path) -> Result<String, Fault> {
    File::open(path)
        .and_then(sha256)
        .map_err(|error| Fault::Failed(format!("{}: {error}", path.display())))
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// A writer that hashes what passes through it.
pub struct Hashing<W> {
    inner: W,
    digest: Sha256,
}

impl<W: Write> Hashing<W> {
    pub fn new(inner: W) -> Hashing<W> {
        Hashing {
            inner,
            digest: Sha256::new(),
        }
    }

    /// The writer back, flushed, and the hex digest of what it was given.
    pub fn finish(mut self) -> io::Result<(W, String)> {
        self.inner.flush()?;
        Ok((self.inner, hex(&self.digest.finalize())))
    }
}

impl<W: Write> Write for Hashing<W> {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        let written = self.inner.write(buffer)?;
        self.digest.update(&buffer[..written]);
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

/// The last component of an archive member's name, as Python's `PurePosixPath` names
/// it: backslashes read as separators, and empty and `.` components dropped, so a
/// trailing slash does not hide the name.
fn base_name(member: &str) -> &str {
    member
        .split(['/', '\\'])
        .rfind(|part| !part.is_empty() && *part != ".")
        .unwrap_or("")
}

/// Write the one member of `archive` named `executable` into `output` and return the
/// digest of what was written. An archive without that member, or with more than one
/// of it, is refused by name; `.zip` names a ZIP archive, anything else a gzipped tar.
pub fn executable(archive: &Path, executable: &str, output: &mut File) -> Result<String, Fault> {
    member(
        archive,
        executable,
        |member| base_name(member) == executable,
        output,
    )
}

/// Write the one member of `archive` that `wanted` accepts by its full name into
/// `output` and return the digest of what was written; `shown` names that member in a
/// refusal. Only regular files of a tar are considered.
pub fn member(
    archive: &Path,
    shown: &str,
    wanted: impl Fn(&str) -> bool,
    output: &mut File,
) -> Result<String, Fault> {
    let name = archive
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let failed = |error: &dyn std::fmt::Display| Fault::Failed(format!("{name}: {error}"));
    let copies = |count: usize| Fault::Failed(format!("{name} contains {count} copies of {shown}"));
    let source = File::open(archive).map_err(|error| failed(&error))?;
    let mut writer = Hashing::new(output);
    if name.ends_with(".zip") {
        let mut zip = zip::ZipArchive::new(source).map_err(|error| failed(&error))?;
        let mut candidates = Vec::new();
        for (index, member) in zip.file_names().enumerate() {
            if wanted(&member.map_err(|error| failed(&error))?) {
                candidates.push(index);
            }
        }
        let [member] = candidates[..] else {
            return Err(copies(candidates.len()));
        };
        let mut entry = zip.by_index(member).map_err(|error| failed(&error))?;
        io::copy(&mut entry, &mut writer).map_err(|error| failed(&error))?;
    } else {
        // One pass over the compressed stream: the first copy is written while the rest
        // of the archive is still counted, and discarded by the caller if it is not alone.
        let mut tar = tar::Archive::new(flate2::read::MultiGzDecoder::new(source));
        let mut count = 0;
        for entry in tar.entries().map_err(|error| failed(&error))? {
            let mut entry = entry.map_err(|error| failed(&error))?;
            let kind = entry.header().entry_type();
            if !(kind.is_file() || kind.is_contiguous()) {
                continue;
            }
            let path = entry.path_bytes();
            if !wanted(&String::from_utf8_lossy(&path)) {
                continue;
            }
            count += 1;
            if count == 1 {
                io::copy(&mut entry, &mut writer).map_err(|error| failed(&error))?;
            }
        }
        if count != 1 {
            return Err(copies(count));
        }
    }
    let (_, digest) = writer.finish().map_err(|error| failed(&error))?;
    Ok(digest)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_member_is_named_by_its_last_component() {
        assert_eq!(base_name("lychee"), "lychee");
        assert_eq!(base_name("dist/lychee"), "lychee");
        assert_eq!(base_name("dist\\lychee.exe"), "lychee.exe");
        assert_eq!(base_name("dist/lychee/"), "lychee");
        assert_eq!(base_name("dist/lychee/."), "lychee");
        assert_eq!(base_name("./"), "");
    }

    #[test]
    fn the_digest_is_sha256_in_lowercase_hex() {
        assert_eq!(
            sha256(&b"abc"[..]).expect("read"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        let mut hashing = Hashing::new(Vec::new());
        hashing.write_all(b"abc").expect("write");
        let (written, digest) = hashing.finish().expect("finish");
        assert_eq!(written, b"abc");
        assert_eq!(digest, sha256(&b"abc"[..]).expect("read"));
    }
}

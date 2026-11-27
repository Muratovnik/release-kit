//! One file's payload and what its content carries (`audit._payload` and
//! `audit._payload_details`): the bytes the scan judges, decoded once and read by the
//! text rules. The content checks of images, Git LFS pointers and archives join them
//! here.

use std::io;
use std::path::Path;

use crate::inventory::GitPath;
use crate::rules::{Findings, PreparedText, TextOptions};
use crate::storage::{self, Entry};
use crate::text::decode::decode_text;

/// What the scan reads for one listed path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Payload {
    pub bytes: Vec<u8>,
    /// Whether the path is a symbolic link, whose payload is the target it records.
    pub symlink: bool,
}

/// The payload of `relative` in the worktree at `root` (`audit._payload`): a symbolic
/// link's recorded target, not what it points to; any other entry's content, read
/// through a junction as the reference reads it.
pub fn read(root: &Path, relative: &GitPath) -> io::Result<Payload> {
    let path = relative.under(root);
    if storage::entry(&path)? == Entry::Symlink {
        return Ok(Payload {
            bytes: link_target(&path)?,
            symlink: true,
        });
    }
    Ok(Payload {
        bytes: std::fs::read(&path)?,
        symlink: false,
    })
}

/// The target a symbolic link records, as bytes: as the file system holds it on Unix,
/// as UTF-8 on Windows, where the reference encodes the text `os.readlink` returns.
fn link_target(path: &Path) -> io::Result<Vec<u8>> {
    let target = std::fs::read_link(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        Ok(target.as_os_str().as_bytes().to_vec())
    }
    #[cfg(not(unix))]
    {
        Ok(target.to_string_lossy().into_owned().into_bytes())
    }
}

/// What a payload's content carries (`audit._payload_details`), each kind with its
/// detail, in the order the rules find them. Content that decodes to no text carries
/// nothing the text rules can see.
pub fn content_findings(payload: &[u8], options: &TextOptions<'_>) -> Findings {
    let text = decode_text(payload);
    if text.is_empty() {
        return Findings::default();
    }
    PreparedText::new(&text).findings(options)
}

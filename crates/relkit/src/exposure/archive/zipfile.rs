//! ZIP archives as Python's `zipfile` 3.15 reads them: which bytes are an archive
//! (`is_zipfile`), the members `ZipFile.infolist()` lists, and the content
//! `ZipFile.read` returns for one of them.
//!
//! What the audit judges is defined by what the reference's `zipfile` reads: which
//! payloads are archives, the members' names, sizes and modes, and which archives cannot
//! be read. So the container is read here, field by field as `zipfile` reads it, and the
//! `zip` crate only decompresses a member's bytes. The crate reads the same container
//! differently in places: it decodes an unflagged name as UTF-8 when it can, where
//! `zipfile` always takes code page 437, and it checks the local header against the
//! central directory where `zipfile` compares only the names.
//!
//! Where `zipfile` raises something other than the errors the reference treats as an
//! unreadable archive (a name flagged as UTF-8 that is not, a corrupt compressed stream,
//! compressed data cut short, a negative offset), the member is unreadable here too.
//!
//! A backslash in a name is a separator, as `zipfile` reads names on Windows.

use std::io::{Cursor, Read};

/// Why an archive or a member cannot be read; the audit reports one finding for all.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Unreadable;

const END_SIGNATURE: &[u8] = b"PK\x05\x06";
const END_SIZE: usize = 22;
const LOCATOR_SIGNATURE: &[u8] = b"PK\x06\x07";
const LOCATOR_SIZE: i128 = 20;
const END64_SIGNATURE: &[u8] = b"PK\x06\x06";
const END64_SIZE: i128 = 56;
const DIRECTORY_SIGNATURE: &[u8] = b"PK\x01\x02";
const DIRECTORY_SIZE: usize = 46;
const HEADER_SIGNATURE: &[u8] = b"PK\x03\x04";
const HEADER_SIZE: usize = 30;
const MAX_COMMENT: usize = 0xFFFF;
const MAX_EXTRACT_VERSION: u8 = 63;

const ENCRYPTED: u16 = 1 << 0;
const COMPRESSED_PATCH: u16 = 1 << 5;
const STRONG_ENCRYPTION: u16 = 1 << 6;
const UTF8_NAME: u16 = 1 << 11;

const STORED: u16 = 0;
/// The compression methods `zipfile` 3.15 decompresses besides storing: deflate, bzip2,
/// LZMA and Zstandard.
const COMPRESSED: [u16; 4] = [8, 12, 14, 93];

/// One member as `zipfile` lists it (`ZipInfo`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Member {
    /// `filename`: the name cut at its first NUL, with `/` for each backslash.
    pub filename: String,
    /// `orig_filename`: the name as the central directory spells it.
    orig_filename: String,
    flags: u16,
    method: u16,
    crc: u32,
    compressed_size: u64,
    pub file_size: u64,
    /// Where the member's local header starts, data prepended to the archive included.
    header_offset: i128,
    pub external_attr: u32,
    /// Where the next member's header, or the central directory, starts.
    end_offset: i128,
}

impl Member {
    pub fn is_dir(&self) -> bool {
        self.filename.ends_with('/')
    }
}

/// The end of central directory record (`_EndRecData`), with what a ZIP64 record
/// replaces in it.
#[derive(Debug, Clone, Copy)]
struct End {
    disk_number: u64,
    disk_start: u64,
    entries_total: u64,
    size: u64,
    offset: u64,
    location: i128,
}

/// `zipfile.is_zipfile`: an end record whose central directory starts where it says,
/// with a directory entry's signature, or an empty archive.
///
/// An end record that places the directory before the payload's first byte makes the
/// 3.15 `is_zipfile` raise instead of answering (`ValueError`, a negative seek), and the
/// reference's audit stops; the 3.13 one answers yes. Such a payload is taken for an
/// archive here: its members cannot be listed, so it is reported as an archive that
/// cannot be read, and a file not named as an archive cannot pass by it
/// (`crates/conformance/DIFFERENCES.md`). A ZIP64 locator that is corrupt or names
/// another disk makes `is_zipfile` answer no, as here.
pub fn is_zipfile(payload: &[u8]) -> bool {
    let Ok(Some(end)) = end_record(payload) else {
        return false;
    };
    if end.entries_total == 0 && end.size == 0 && end.offset == 0 {
        return true;
    }
    if end.disk_number != end.disk_start {
        return false;
    }
    // `_handle_prepended_data`: the directory sits `size` bytes before the end record.
    let start = end.location - i128::from(end.size);
    if start < 0 {
        return true;
    }
    end.size >= DIRECTORY_SIZE as u64
        && at(payload, start, DIRECTORY_SIZE).is_some_and(|data| {
            data.len() == DIRECTORY_SIZE && data.starts_with(DIRECTORY_SIGNATURE)
        })
}

/// The members of an archive in central directory order (`ZipFile.infolist()`).
pub fn members(payload: &[u8]) -> Result<Vec<Member>, Unreadable> {
    let end = end_record(payload)?.ok_or(Unreadable)?;
    let size = i128::from(end.size);
    let concat = end.location - size - i128::from(end.offset);
    let start = i128::from(end.offset) + concat;
    if start < 0 {
        return Err(Unreadable);
    }
    let directory = at(payload, start, end.size as usize).ok_or(Unreadable)?;
    let mut reader = Bytes::new(directory);
    let mut members = Vec::new();
    let mut total: i128 = 0;
    while total < size {
        let record = reader.take(DIRECTORY_SIZE);
        if record.len() != DIRECTORY_SIZE || !record.starts_with(DIRECTORY_SIGNATURE) {
            return Err(Unreadable);
        }
        let name_length = u16_at(record, 28);
        let extra_length = u16_at(record, 30);
        let comment_length = u16_at(record, 32);
        let raw_name = reader.take(usize::from(name_length));
        let flags = u16_at(record, 8);
        let orig_filename = decode_name(raw_name, flags)?;
        let mut filename = sanitize(&orig_filename);
        let extra = reader.take(usize::from(extra_length));
        reader.take(usize::from(comment_length));
        if record[6] > MAX_EXTRACT_VERSION {
            return Err(Unreadable);
        }
        let mut compressed_size = u64::from(u32_at(record, 20));
        let mut file_size = u64::from(u32_at(record, 24));
        let mut header_offset = u64::from(u32_at(record, 42));
        decode_extra(
            extra,
            crc32(raw_name),
            &mut Sizes {
                file_size: &mut file_size,
                compressed_size: &mut compressed_size,
                header_offset: &mut header_offset,
            },
            &mut filename,
        )?;
        members.push(Member {
            filename,
            orig_filename,
            flags,
            method: u16_at(record, 10),
            crc: u32_at(record, 16),
            compressed_size,
            file_size,
            header_offset: i128::from(header_offset) + concat,
            external_attr: u32_at(record, 38),
            end_offset: 0,
        });
        total += (DIRECTORY_SIZE
            + usize::from(name_length)
            + usize::from(extra_length)
            + usize::from(comment_length)) as i128;
    }
    // Each member ends where the next header by offset starts; the last at the directory.
    // Of members sharing an offset, the earlier ends where the later starts.
    let mut order: Vec<usize> = (0..members.len()).collect();
    order.sort_by_key(|&index| members[index].header_offset);
    let mut end_offset = start;
    for &index in order.iter().rev() {
        members[index].end_offset = end_offset;
        end_offset = members[index].header_offset;
    }
    Ok(members)
}

/// A member's content (`ZipFile.read`): read from its local header, decompressed, cut at
/// its declared size and checked against its CRC.
pub fn read(payload: &[u8], member: &Member) -> Result<Vec<u8>, Unreadable> {
    let header = at(payload, member.header_offset, HEADER_SIZE).ok_or(Unreadable)?;
    if header.len() != HEADER_SIZE || !header.starts_with(HEADER_SIGNATURE) {
        return Err(Unreadable);
    }
    let local_flags = u16_at(header, 6);
    let name_start = member.header_offset + HEADER_SIZE as i128;
    let local_name = at(payload, name_start, usize::from(u16_at(header, 26))).ok_or(Unreadable)?;
    let data_start = name_start + local_name.len() as i128 + i128::from(u16_at(header, 28));
    if member.flags & (COMPRESSED_PATCH | STRONG_ENCRYPTION) != 0
        || decode_name(local_name, local_flags)? != member.orig_filename
    {
        return Err(Unreadable);
    }
    // An entry that overlaps the next one is read only when it shares its offset.
    if data_start + i128::from(member.compressed_size) > member.end_offset
        && member.end_offset != member.header_offset
    {
        return Err(Unreadable);
    }
    if member.flags & ENCRYPTED != 0 {
        return Err(Unreadable);
    }
    let available = at(payload, data_start, member.compressed_size as usize).unwrap_or(&[]);
    let content = if member.method == STORED {
        stored(available, member)?
    } else if COMPRESSED.contains(&member.method) {
        decompress(available, member)?
    } else {
        return Err(Unreadable);
    };
    if crc32(&content) != member.crc {
        return Err(Unreadable);
    }
    Ok(content)
}

/// A stored member's bytes, cut at its declared size; it cannot be read when the archive
/// ends before both its declared sizes are reached.
fn stored(available: &[u8], member: &Member) -> Result<Vec<u8>, Unreadable> {
    let short = (available.len() as u64) < member.compressed_size;
    if short && (available.is_empty() || (available.len() as u64) < member.file_size) {
        return Err(Unreadable);
    }
    Ok(available[..available.len().min(member.file_size as usize)].to_vec())
}

/// A compressed member's content, decompressed by the `zip` crate from a local header
/// that states the central directory's method and sizes, and cut at the declared size.
fn decompress(available: &[u8], member: &Member) -> Result<Vec<u8>, Unreadable> {
    let compressed_size = u32::try_from(available.len()).map_err(|_| Unreadable)?;
    let file_size = u32::try_from(member.file_size).map_err(|_| Unreadable)?;
    let mut header = Vec::with_capacity(HEADER_SIZE);
    header.extend_from_slice(HEADER_SIGNATURE);
    header.extend_from_slice(&20u16.to_le_bytes());
    header.extend_from_slice(&0u16.to_le_bytes());
    header.extend_from_slice(&member.method.to_le_bytes());
    header.extend_from_slice(&[0; 4]);
    header.extend_from_slice(&member.crc.to_le_bytes());
    header.extend_from_slice(&compressed_size.to_le_bytes());
    header.extend_from_slice(&file_size.to_le_bytes());
    header.extend_from_slice(&[0; 4]);
    let mut source = Cursor::new(header).chain(available);
    let options = zip::ZipReadOptions::new()
        .ignore_crc32(true)
        .override_uncompressed_size(member.file_size);
    let mut file = zip::read::read_zipfile_from_stream_with_options(&mut source, options)
        .map_err(|_| Unreadable)?
        .ok_or(Unreadable)?;
    let mut content = Vec::new();
    (&mut file)
        .take(member.file_size)
        .read_to_end(&mut content)
        .map_err(|_| Unreadable)?;
    Ok(content)
}

/// `_EndRecData`: the end record at the very end, or else the last signature in the
/// final 64 KiB that a whole record follows.
fn end_record(payload: &[u8]) -> Result<Option<End>, Unreadable> {
    if payload.len() >= END_SIZE {
        let record = &payload[payload.len() - END_SIZE..];
        if record.starts_with(END_SIGNATURE) && record[20..] == [0, 0] {
            let location = payload.len() - END_SIZE;
            return end_record_64(payload, location, parse_end(record, location));
        }
    }
    let search_start = payload.len().saturating_sub(MAX_COMMENT + END_SIZE);
    let data = &payload[search_start..];
    let Some(start) = data
        .windows(END_SIGNATURE.len())
        .rposition(|window| window == END_SIGNATURE)
    else {
        return Ok(None);
    };
    let Some(record) = data.get(start..start + END_SIZE) else {
        return Ok(None);
    };
    let location = search_start + start;
    end_record_64(payload, location, parse_end(record, location))
}

fn parse_end(record: &[u8], location: usize) -> End {
    End {
        disk_number: u64::from(u16_at(record, 4)),
        disk_start: u64::from(u16_at(record, 6)),
        entries_total: u64::from(u16_at(record, 10)),
        size: u64::from(u32_at(record, 12)),
        offset: u64::from(u32_at(record, 16)),
        location: location as i128,
    }
}

/// `_EndRecData64`: the ZIP64 record a locator before the end record names, which then
/// states the directory's place and size.
fn end_record_64(payload: &[u8], location: usize, end: End) -> Result<Option<End>, Unreadable> {
    let locator_at = location as i128 - LOCATOR_SIZE;
    if locator_at < 0 {
        return Ok(Some(end));
    }
    let locator = &payload[locator_at as usize..location];
    if !locator.starts_with(LOCATOR_SIGNATURE) {
        return Ok(Some(end));
    }
    let disk = u32_at(locator, 4);
    let relative = i128::from(u64_at(locator, 8));
    let disks = u32_at(locator, 16);
    if disk != 0 || disks > 1 {
        return Err(Unreadable);
    }
    let record_at = locator_at - END64_SIZE;
    if relative > record_at {
        return Err(Unreadable);
    }
    let mut extra = record_at - relative;
    let mut record = at(payload, relative, END64_SIZE as usize).ok_or(Unreadable)?;
    if !record.starts_with(END64_SIGNATURE) && relative != record_at {
        // Data prepended to the archive moved the record; assume no extensible data.
        record = at(payload, record_at, END64_SIZE as usize).ok_or(Unreadable)?;
        extra = 0;
    }
    if record.len() != END64_SIZE as usize || !record.starts_with(END64_SIGNATURE) {
        return Err(Unreadable);
    }
    let size = u64_at(record, 40);
    let offset = u64_at(record, 48);
    if i128::from(offset) + i128::from(size) != relative
        || i128::from(u64_at(record, 4)) + 12 != END64_SIZE + extra
    {
        return Err(Unreadable);
    }
    Ok(Some(End {
        disk_number: u64::from(u32_at(record, 16)),
        disk_start: u64::from(u32_at(record, 20)),
        entries_total: u64_at(record, 32),
        size,
        offset,
        location: record_at - extra,
    }))
}

/// The fields a ZIP64 extra field can replace.
struct Sizes<'s> {
    file_size: &'s mut u64,
    compressed_size: &'s mut u64,
    header_offset: &'s mut u64,
}

/// `ZipInfo._decodeExtra`: the ZIP64 sizes and offset, and a Unicode path whose CRC
/// matches the stored name.
fn decode_extra(
    mut extra: &[u8],
    name_crc: u32,
    sizes: &mut Sizes<'_>,
    filename: &mut String,
) -> Result<(), Unreadable> {
    while extra.len() >= 4 {
        let kind = u16_at(extra, 0);
        let length = usize::from(u16_at(extra, 2));
        let data = extra.get(4..4 + length).ok_or(Unreadable)?;
        if kind == 0x0001 {
            let mut fields = Bytes::new(data);
            let mut replace = |field: &mut u64| -> Result<(), Unreadable> {
                let value = fields.take(8);
                *field = u64::from_le_bytes(value.try_into().map_err(|_| Unreadable)?);
                Ok(())
            };
            if matches!(*sizes.file_size, 0xFFFF_FFFF | 0xFFFF_FFFF_FFFF_FFFF) {
                replace(sizes.file_size)?;
            }
            if *sizes.compressed_size == 0xFFFF_FFFF {
                replace(sizes.compressed_size)?;
            }
            if *sizes.header_offset == 0xFFFF_FFFF {
                replace(sizes.header_offset)?;
            }
        } else if kind == 0x7075 {
            if data.len() < 5 {
                return Err(Unreadable);
            }
            if data[0] == 1 && u32_at(data, 1) == name_crc {
                let name = std::str::from_utf8(&data[5..]).map_err(|_| Unreadable)?;
                if !name.is_empty() {
                    *filename = sanitize(name);
                }
            }
        }
        extra = &extra[4 + length..];
    }
    Ok(())
}

/// A stored name as text: UTF-8 when its flag says so, code page 437 otherwise.
fn decode_name(raw: &[u8], flags: u16) -> Result<String, Unreadable> {
    if flags & UTF8_NAME != 0 {
        return String::from_utf8(raw.to_vec()).map_err(|_| Unreadable);
    }
    Ok(raw
        .iter()
        .map(|&byte| match byte {
            0..=0x7F => char::from(byte),
            _ => CP437_HIGH[usize::from(byte - 0x80)],
        })
        .collect())
}

/// `_sanitize_filename`: cut at the first NUL, each backslash a `/`.
fn sanitize(name: &str) -> String {
    name.split('\0')
        .next()
        .unwrap_or_default()
        .replace('\\', "/")
}

/// Code page 437 from 0x80, as Python's codec decodes it; below 0x80 it is ASCII.
const CP437_HIGH: [char; 128] = [
    'Ç', 'ü', 'é', 'â', 'ä', 'à', 'å', 'ç', 'ê', 'ë', 'è', 'ï', 'î', 'ì', 'Ä', 'Å', //
    'É', 'æ', 'Æ', 'ô', 'ö', 'ò', 'û', 'ù', 'ÿ', 'Ö', 'Ü', '¢', '£', '¥', '₧', 'ƒ', //
    'á', 'í', 'ó', 'ú', 'ñ', 'Ñ', 'ª', 'º', '¿', '⌐', '¬', '½', '¼', '¡', '«', '»', //
    '░', '▒', '▓', '│', '┤', '╡', '╢', '╖', '╕', '╣', '║', '╗', '╝', '╜', '╛', '┐', //
    '└', '┴', '┬', '├', '─', '┼', '╞', '╟', '╚', '╔', '╩', '╦', '╠', '═', '╬', '╧', //
    '╨', '╤', '╥', '╙', '╘', '╒', '╓', '╫', '╪', '┘', '┌', '█', '▄', '▌', '▐', '▀', //
    'α', 'ß', 'Γ', 'π', 'Σ', 'σ', 'µ', 'τ', 'Φ', 'Θ', 'Ω', 'δ', '∞', 'φ', 'ε', '∩', //
    '≡', '±', '≥', '≤', '⌠', '⌡', '÷', '≈', '°', '∙', '·', '√', 'ⁿ', '²', '■', '\u{a0}',
];

/// The CRC-32 of ZIP and `zlib.crc32`.
fn crc32(bytes: &[u8]) -> u32 {
    const TABLE: [u32; 256] = {
        let mut table = [0u32; 256];
        let mut index = 0;
        while index < 256 {
            let mut value = index as u32;
            let mut bit = 0;
            while bit < 8 {
                value = if value & 1 != 0 {
                    0xEDB8_8320 ^ (value >> 1)
                } else {
                    value >> 1
                };
                bit += 1;
            }
            table[index] = value;
            index += 1;
        }
        table
    };
    !bytes.iter().fold(!0u32, |crc, &byte| {
        TABLE[usize::from((crc as u8) ^ byte)] ^ (crc >> 8)
    })
}

/// Up to `length` bytes from `position`, as a read after a seek returns them: fewer at
/// the end, none past it. A negative position cannot be read.
fn at(payload: &[u8], position: i128, length: usize) -> Option<&[u8]> {
    let start = usize::try_from(position).ok()?.min(payload.len());
    Some(&payload[start..start.saturating_add(length).min(payload.len())])
}

/// Successive reads from a byte string, each as long as what is left allows.
struct Bytes<'b> {
    rest: &'b [u8],
}

impl<'b> Bytes<'b> {
    fn new(bytes: &'b [u8]) -> Bytes<'b> {
        Bytes { rest: bytes }
    }

    fn take(&mut self, length: usize) -> &'b [u8] {
        let (taken, rest) = self.rest.split_at(length.min(self.rest.len()));
        self.rest = rest;
        taken
    }
}

fn u16_at(bytes: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes([bytes[offset], bytes[offset + 1]])
}

fn u32_at(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(bytes[offset..offset + 4].try_into().expect("four bytes"))
}

fn u64_at(bytes: &[u8], offset: usize) -> u64 {
    u64::from_le_bytes(bytes[offset..offset + 8].try_into().expect("eight bytes"))
}

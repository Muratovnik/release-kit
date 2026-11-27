//! Archives in the tree and their members.

const END_OF_ARCHIVE: &[u8] = b"PK\x05\x06";
const END_OF_ARCHIVE_SIZE: usize = 22;
const ZIP64_LOCATOR: &[u8] = b"PK\x06\x07";
const ZIP64_LOCATOR_SIZE: usize = 20;
const ZIP64_END: &[u8] = b"PK\x06\x06";
const ZIP64_END_SIZE: usize = 56;
const CENTRAL_DIRECTORY: &[u8] = b"PK\x01\x02";
const CENTRAL_DIRECTORY_SIZE: u64 = 46;
const MAX_COMMENT: usize = 65535;

/// The fields of the end-of-central-directory record `is_zipfile` reads.
#[derive(Debug, Clone, Copy)]
struct EndRecord {
    disk_number: u64,
    disk_start: u64,
    entries_total: u64,
    size: u64,
    offset: u64,
    /// Where the record starts in the payload.
    location: i128,
}

/// `zipfile.is_zipfile` of Python 3.15 on these bytes: an end-of-central-directory
/// record is found and, unless the archive is empty, its central directory starts
/// with the right signature. Where the reference would seek before the start of the
/// payload and fail with an uncaught error, this answers that it is not a ZIP.
pub fn is_zipfile(payload: &[u8]) -> bool {
    let Some(end) = end_record(payload) else {
        return false;
    };
    if end.entries_total == 0 && end.size == 0 && end.offset == 0 {
        return true;
    }
    if end.disk_number != end.disk_start || end.size < CENTRAL_DIRECTORY_SIZE {
        return false;
    }
    let start = end.location - i128::from(end.size);
    let Ok(start) = usize::try_from(start) else {
        return false;
    };
    payload
        .get(start..)
        .and_then(|rest| rest.get(..CENTRAL_DIRECTORY_SIZE as usize))
        .is_some_and(|directory| directory.starts_with(CENTRAL_DIRECTORY))
}

/// `zipfile._EndRecData`: the record at the very end, or the last one within the
/// longest comment from the end. `None` also stands for the errors `is_zipfile`
/// catches.
fn end_record(payload: &[u8]) -> Option<EndRecord> {
    let length = payload.len();
    if length >= END_OF_ARCHIVE_SIZE {
        let data = &payload[length - END_OF_ARCHIVE_SIZE..];
        if data.starts_with(END_OF_ARCHIVE) && data.ends_with(b"\0\0") {
            let location = length - END_OF_ARCHIVE_SIZE;
            return zip64_record(payload, location, parse_end(data, location));
        }
    }
    let comment_start = length.saturating_sub(MAX_COMMENT + END_OF_ARCHIVE_SIZE);
    let data = &payload[comment_start..];
    let start = data
        .windows(END_OF_ARCHIVE.len())
        .rposition(|window| window == END_OF_ARCHIVE)?;
    let record = data.get(start..start + END_OF_ARCHIVE_SIZE)?;
    let location = comment_start + start;
    zip64_record(payload, location, parse_end(record, location))
}

/// The structure `<4s4H2LH` of the end record.
fn parse_end(data: &[u8], location: usize) -> EndRecord {
    let short = |at: usize| u64::from(u16::from_le_bytes([data[at], data[at + 1]]));
    let long = |at: usize| u64::from(u32::from_le_bytes(data[at..at + 4].try_into().unwrap()));
    EndRecord {
        disk_number: short(4),
        disk_start: short(6),
        entries_total: short(10),
        size: long(12),
        offset: long(16),
        location: location as i128,
    }
}

/// `zipfile._EndRecData64`: the record a ZIP64 locator before it overrides, or the
/// record as it is when there is none. `None` stands for a corrupt ZIP64 record, which
/// `is_zipfile` answers as not a ZIP.
fn zip64_record(payload: &[u8], location: usize, mut end: EndRecord) -> Option<EndRecord> {
    let Some(locator) = location.checked_sub(ZIP64_LOCATOR_SIZE) else {
        return Some(end);
    };
    let data = payload.get(locator..locator + ZIP64_LOCATOR_SIZE)?;
    if !data.starts_with(ZIP64_LOCATOR) {
        return Some(end);
    }
    let disk = u32::from_le_bytes(data[4..8].try_into().unwrap());
    let relative = u64::from_le_bytes(data[8..16].try_into().unwrap());
    let disks = u32::from_le_bytes(data[16..20].try_into().unwrap());
    if disk != 0 || disks > 1 {
        return None;
    }
    let offset = locator as i128 - ZIP64_END_SIZE as i128;
    if i128::from(relative) > offset {
        return None;
    }
    // Both are within the payload from here on: 0 <= relative <= offset.
    let (relative_at, offset_at) = (relative as usize, offset as usize);
    let mut extra = offset - i128::from(relative);
    let mut data = payload.get(relative_at..relative_at + ZIP64_END_SIZE)?;
    if !data.starts_with(ZIP64_END) && relative_at != offset_at {
        extra = 0;
        data = payload.get(offset_at..offset_at + ZIP64_END_SIZE)?;
    }
    if !data.starts_with(ZIP64_END) {
        return None;
    }
    // The structure `<4sQ2H2L4Q`.
    let quad = |at: usize| u64::from_le_bytes(data[at..at + 8].try_into().unwrap());
    let long = |at: usize| u64::from(u32::from_le_bytes(data[at..at + 4].try_into().unwrap()));
    let record_size = quad(4);
    let (disk_number, disk_start) = (long(16), long(20));
    let (entries_total, size, directory_offset) = (quad(32), quad(40), quad(48));
    if i128::from(directory_offset) + i128::from(size) != i128::from(relative)
        || i128::from(record_size) + 12 != ZIP64_END_SIZE as i128 + extra
    {
        return None;
    }
    end.disk_number = disk_number;
    end.disk_start = disk_start;
    end.entries_total = entries_total;
    end.size = size;
    end.offset = directory_offset;
    end.location = offset - extra;
    Some(end)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A ZIP of one stored member `a.txt` holding `hi`, as Python 3.15.2's `zipfile`
    /// writes it with a fixed date.
    const ONE_MEMBER: &str = concat!(
        "504b03041400000000000000215cac2a93d8020000000200000005000000612e74787468",
        "69504b010214001400000000000000215cac2a93d8020000000200000005000000000000",
        "0000000000800100000000612e747874504b050600000000010001003300000025000000",
        "0000",
    );

    fn hex(digits: &str) -> Vec<u8> {
        let digits: Vec<u8> = digits.bytes().filter(u8::is_ascii_hexdigit).collect();
        digits
            .chunks(2)
            .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
            .collect()
    }

    #[test]
    fn answers_as_python_3_15_is_zipfile() {
        let zip = hex(ONE_MEMBER);
        assert_eq!(zip.len(), 110);
        // Each verdict is CPython 3.15.2's `zipfile.is_zipfile(io.BytesIO(bytes))`.
        let empty = [END_OF_ARCHIVE, &[0; 18]].concat();
        let mut commented = zip.clone();
        let comment_at = commented.len() - 2;
        commented[comment_at] = 3;
        commented.extend_from_slice(b"abc");
        let prefixed = [b"#!/bin/sh\n".as_slice(), &zip].concat();
        let mut wrong_directory = zip.clone();
        wrong_directory[40] = b'X';
        let mut other_disk = zip.clone();
        let disk_at = zip.len() - 18;
        other_disk[disk_at] = 1;
        let cases: [(&str, &[u8], bool); 8] = [
            ("one member", &zip, true),
            ("empty archive", &empty, true),
            ("archive comment", &commented, true),
            ("data before the archive", &prefixed, true),
            (
                "central directory signature broken",
                &wrong_directory,
                false,
            ),
            ("end record on another disk", &other_disk, false),
            ("too short", b"PK\x05\x06", false),
            ("gzip", b"\x1f\x8b\x08\x00\x00\x00\x00\x00", false),
        ];
        for (name, bytes, expected) in cases {
            assert_eq!(is_zipfile(bytes), expected, "{name}");
        }
    }

    #[test]
    fn a_directory_that_would_start_before_the_payload_is_not_a_zip() {
        // An end record that claims a central directory larger than what precedes it.
        let mut end = END_OF_ARCHIVE.to_vec();
        end.extend_from_slice(&[0, 0, 0, 0, 1, 0, 1, 0]);
        end.extend_from_slice(&100u32.to_le_bytes());
        end.extend_from_slice(&0u32.to_le_bytes());
        end.extend_from_slice(&[0, 0]);
        assert!(!is_zipfile(&end));
    }
}

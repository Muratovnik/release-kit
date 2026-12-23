//! A file's bytes as the text the rules read (`audit._decode_text`).
//!
//! Portable text encodings are decoded, and arbitrary binary is not read as prose: what
//! the rules see of it is its runs of printable ASCII, and of text in UTF-16 or UTF-32
//! without a byte order mark the decodings its byte pattern suggests.

/// Every C0 control except tab, line feed and carriage return: a UTF-8 decoding that
/// holds one is treated as binary.
fn suspicious_control(character: char) -> bool {
    matches!(character, '\u{0}'..='\u{8}' | '\u{b}' | '\u{c}' | '\u{e}'..='\u{1f}')
}

fn printable(byte: u8) -> bool {
    matches!(byte, b'\t' | b'\n' | b'\r' | 0x20..=0x7e)
}

/// The runs of at least four printable ASCII bytes, one per line
/// (`rb"[\t\n\r\x20-\x7e]{4,}"`).
fn ascii_runs(payload: &[u8]) -> String {
    let runs: Vec<&str> = payload
        .split(|&byte| !printable(byte))
        .filter(|run| run.len() >= 4)
        .map(|run| std::str::from_utf8(run).expect("printable ASCII"))
        .collect();
    runs.join("\n")
}

/// Strict UTF-16 in the given byte order; `None` where Python's codec raises.
fn utf16(payload: &[u8], big_endian: bool) -> Option<String> {
    if !payload.len().is_multiple_of(2) {
        return None;
    }
    let units = payload.as_chunks::<2>().0.iter().map(|&pair| {
        if big_endian {
            u16::from_be_bytes(pair)
        } else {
            u16::from_le_bytes(pair)
        }
    });
    char::decode_utf16(units)
        .collect::<Result<String, _>>()
        .ok()
}

/// Strict UTF-32 in the given byte order; `None` where Python's codec raises.
fn utf32(payload: &[u8], big_endian: bool) -> Option<String> {
    if !payload.len().is_multiple_of(4) {
        return None;
    }
    payload
        .as_chunks::<4>()
        .0
        .iter()
        .map(|&quad| {
            let point = if big_endian {
                u32::from_be_bytes(quad)
            } else {
                u32::from_le_bytes(quad)
            };
            char::from_u32(point)
        })
        .collect()
}

/// Whether one byte value fills at least 30 percent of a lane, as the NUL half of
/// UTF-16 text does.
fn repetitive(lane: &[u8]) -> bool {
    let mut counts = [0usize; 256];
    for &byte in lane {
        counts[usize::from(byte)] += 1;
    }
    let most = counts.into_iter().max().unwrap_or(0);
    // The reference compares the float quotient with 0.30; both operands are exact in
    // a double and the quotient is correctly rounded, so this is the same comparison.
    most as f64 / lane.len() as f64 >= 0.30
}

/// Text with at most one invalid UTF-8 sequence per this many bytes is also read with
/// each sequence replaced. Binary in real repositories (archives, fonts, icons, zip
/// applications) measures one invalid sequence per 1.3 to 4 bytes.
const NEARLY_UTF8_BYTES_PER_INVALID: usize = 16;

/// The UTF-8 text with each maximal invalid sequence replaced by U+FFFD, as Python's
/// `errors="replace"` does, or empty for binary.
fn nearly_utf8(payload: &[u8]) -> String {
    let invalid = payload
        .utf8_chunks()
        .filter(|chunk| !chunk.invalid().is_empty())
        .count();
    let allowed = payload.len().max(NEARLY_UTF8_BYTES_PER_INVALID) / NEARLY_UTF8_BYTES_PER_INVALID;
    if invalid <= allowed {
        String::from_utf8_lossy(payload).into_owned()
    } else {
        String::new()
    }
}

/// The text a byte order mark declares, or `None` without a mark or when its encoding
/// does not decode.
fn marked(payload: &[u8]) -> Option<String> {
    if let Some(rest) = payload.strip_prefix(b"\xef\xbb\xbf") {
        return String::from_utf8(rest.to_vec()).ok();
    }
    if payload.starts_with(b"\xff\xfe\x00\x00") || payload.starts_with(b"\x00\x00\xfe\xff") {
        return utf32(&payload[4..], payload[0] == 0);
    }
    if payload.starts_with(b"\xff\xfe") || payload.starts_with(b"\xfe\xff") {
        return utf16(&payload[2..], payload[0] == 0xfe);
    }
    None
}

/// A file's text as the rules read it, and how much of it reads as the file does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Decoded {
    pub text: String,
    /// How many lines of `text`, from its start, are the file's own lines, by number:
    /// every line of text decoded whole, none of the runs taken out of binary.
    pub lines: usize,
}

impl Decoded {
    fn whole(text: String) -> Decoded {
        Decoded {
            lines: line_count(&text),
            text,
        }
    }
}

fn line_count(text: &str) -> usize {
    text.split('\n').count()
}

/// A file's text as the rules read it (`audit._decode_text`).
pub fn decode_text(payload: &[u8]) -> String {
    decode(payload).text
}

/// [`decode_text`] with the lines it has in common with the file. A byte order mark
/// whose encoding then fails to decode is read as if it were absent: an input that
/// cannot be read as declared is never read as empty.
pub fn decode(payload: &[u8]) -> Decoded {
    if let Some(text) = marked(payload) {
        return Decoded::whole(text);
    }
    // Binary is read as its runs of printable ASCII; text with a few invalid bytes is
    // also read with them replaced, so its non-ASCII words are not lost.
    let texts = match std::str::from_utf8(payload) {
        Ok(utf8) if !utf8.chars().any(suspicious_control) => {
            return Decoded::whole(utf8.to_owned());
        }
        Ok(utf8) => vec![utf8.to_owned()],
        Err(_) => vec![nearly_utf8(payload), ascii_runs(payload)],
    };
    let mut candidates: Vec<String> = Vec::new();
    if payload.len() >= 4 && payload.len().is_multiple_of(2) {
        let even: Vec<u8> = payload.iter().step_by(2).copied().collect();
        let odd: Vec<u8> = payload.iter().skip(1).step_by(2).copied().collect();
        if repetitive(&even) || repetitive(&odd) {
            if payload.len().is_multiple_of(4) {
                candidates.extend(utf32(payload, false));
                candidates.extend(utf32(payload, true));
            }
            candidates.extend(utf16(payload, false));
            candidates.extend(utf16(payload, true));
        }
    }
    let lines = match (candidates.is_empty(), texts.first()) {
        (true, Some(text)) if !text.is_empty() => line_count(text),
        _ => 0,
    };
    candidates.extend(texts);
    candidates.retain(|text| !text.is_empty());
    Decoded {
        text: candidates.join("\n"),
        lines,
    }
}

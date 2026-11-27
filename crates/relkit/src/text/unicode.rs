//! Unicode normalisation, case mapping and the format category, from ICU4X.
//!
//! ICU4X carries Unicode 18.0 and the reference's Python 3.15.2 Unicode 17.0; the
//! results differ only for characters added after 17.0 (the record on Unicode versions
//! in `crates/conformance/DIFFERENCES.md`).

use std::borrow::Cow;

use icu_casemap::CaseMapper;
use icu_normalizer::ComposingNormalizerBorrowed;
use icu_properties::CodePointMapData;
use icu_properties::props::GeneralCategory;

/// `unicodedata.normalize("NFKC", text)`.
pub fn nfkc(text: &str) -> Cow<'_, str> {
    ComposingNormalizerBorrowed::new_nfkc().normalize(text)
}

/// `str.casefold()`: full case folding without the Turkic special cases.
pub fn casefold(text: &str) -> Cow<'_, str> {
    if text.is_ascii() {
        return ascii_lower(text);
    }
    CaseMapper::new().fold_string(text)
}

/// `str.lower()`: the full lowercase mapping, final sigma included.
pub fn lower(text: &str) -> Cow<'_, str> {
    if text.is_ascii() {
        return ascii_lower(text);
    }
    // The root locale, `und`: Python's mapping is the language-independent one. The
    // identifier's type belongs to a crate this one does not name, so it is parsed.
    let root = "und".parse().expect("the root locale parses");
    CaseMapper::new().lowercase_to_string(text, &root)
}

fn ascii_lower(text: &str) -> Cow<'_, str> {
    if text.bytes().any(|byte| byte.is_ascii_uppercase()) {
        Cow::Owned(text.to_ascii_lowercase())
    } else {
        Cow::Borrowed(text)
    }
}

/// `unicodedata.category(character) == "Cf"`.
pub fn is_format(character: char) -> bool {
    CodePointMapData::<GeneralCategory>::new().get(character) == GeneralCategory::Format
}

/// NFKC without format characters, so neither compatibility forms nor invisible
/// formatting can split a value the rules look for (`rules._normalized`).
pub fn normalized(text: &str) -> Cow<'_, str> {
    // ASCII is already in NFKC form and holds no format character: the Cf category
    // starts at U+00AD, and ASCII controls are Cc. Most scanned text is ASCII.
    if text.is_ascii() {
        return Cow::Borrowed(text);
    }
    let normalized = nfkc(text);
    if !normalized.chars().any(is_format) {
        return normalized;
    }
    Cow::Owned(normalized.chars().filter(|&c| !is_format(c)).collect())
}

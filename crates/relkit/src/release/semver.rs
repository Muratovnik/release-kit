//! Semantic Versioning 2.0.0 identity and precedence, as the reference's `semver.py`
//! parses them. Identity keeps build metadata; precedence does not, so a new build label
//! is never read as an upgrade.

use std::cmp::Ordering;
use std::fmt;

/// One parsed version, its identifiers as written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Version {
    pub core: [u64; 3],
    pub prerelease: Vec<String>,
    pub build: Vec<String>,
}

/// One prerelease identifier in precedence order: every numeric identifier ranks below
/// every alphanumeric one, numbers compare as numbers and the others by their bytes.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Identifier<'a> {
    /// Digits without a leading zero compare by length first, then as text: as numbers
    /// of any size.
    Numeric(usize, &'a str),
    Alphanumeric(&'a str),
}

impl Version {
    /// Parse an unprefixed version; whitespace and non-ASCII identifiers are refused.
    pub fn parse(value: &str) -> Result<Version, String> {
        let invalid = || {
            format!(
                "invalid SemVer version: {}",
                crate::text::pystr::repr(value)
            )
        };
        let (rest, build) = match value.split_once('+') {
            Some((rest, build)) => (rest, Some(build)),
            None => (value, None),
        };
        let (core, prerelease) = match rest.split_once('-') {
            Some((core, prerelease)) => (core, Some(prerelease)),
            None => (rest, None),
        };
        let parts: Vec<&str> = core.split('.').collect();
        let numeric = |part: &str| {
            !part.is_empty()
                && part.bytes().all(|byte| byte.is_ascii_digit())
                && (part == "0" || !part.starts_with('0'))
        };
        let identifiers = |text: Option<&str>| -> Option<Vec<String>> {
            let Some(text) = text else {
                return Some(Vec::new());
            };
            text.split('.')
                .map(|part| {
                    (!part.is_empty()
                        && part
                            .bytes()
                            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-'))
                    .then(|| part.to_owned())
                })
                .collect()
        };
        if parts.len() != 3 || !parts.iter().all(|part| numeric(part)) {
            return Err(invalid());
        }
        let (Some(prerelease), Some(build)) = (identifiers(prerelease), identifiers(build)) else {
            return Err(invalid());
        };
        if prerelease
            .iter()
            .any(|part| is_numeric(part) && part.len() > 1 && part.starts_with('0'))
        {
            return Err(format!(
                "numeric SemVer prerelease identifiers cannot have leading zeroes: {}",
                crate::text::pystr::repr(value)
            ));
        }
        let mut core = [0u64; 3];
        for (slot, part) in core.iter_mut().zip(&parts) {
            *slot = part.parse().map_err(|_| invalid())?;
        }
        Ok(Version {
            core,
            prerelease,
            build,
        })
    }

    pub fn is_prerelease(&self) -> bool {
        !self.prerelease.is_empty()
    }

    /// The order of precedence: the core, then a release above its prereleases, then
    /// the prerelease identifiers in turn, a shorter list below a longer one it starts.
    pub fn precedence(&self, other: &Version) -> Ordering {
        self.key().cmp(&other.key())
    }

    fn key(&self) -> ([u64; 3], bool, Vec<Identifier<'_>>) {
        let identifiers = self
            .prerelease
            .iter()
            .map(|part| {
                if is_numeric(part) {
                    Identifier::Numeric(part.len(), part)
                } else {
                    Identifier::Alphanumeric(part)
                }
            })
            .collect();
        (self.core, !self.is_prerelease(), identifiers)
    }
}

/// Python's `str.isdigit` on an identifier, which holds only ASCII here.
fn is_numeric(part: &str) -> bool {
    !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit())
}

impl fmt::Display for Version {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let [major, minor, patch] = self.core;
        write!(formatter, "{major}.{minor}.{patch}")?;
        if !self.prerelease.is_empty() {
            write!(formatter, "-{}", self.prerelease.join("."))?;
        }
        if !self.build.is_empty() {
            write!(formatter, "+{}", self.build.join("."))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(value: &str) -> Version {
        Version::parse(value).expect(value)
    }

    #[test]
    fn a_version_is_parsed_and_written_back_as_given() {
        for text in [
            "0.0.0",
            "1.2.3",
            "10.20.30-rc.1+build.5",
            "1.0.0-0a.x-y",
            "1.0.0+001",
        ] {
            assert_eq!(parse(text).to_string(), text);
        }
        assert_eq!(parse("1.2.3-rc.1").prerelease, ["rc", "1"]);
        assert!(parse("1.2.3-rc.1").is_prerelease() && !parse("1.2.3+b").is_prerelease());
    }

    #[test]
    fn what_semver_refuses_is_refused() {
        for text in [
            "",
            "1.2",
            "1.2.3.4",
            "01.2.3",
            "1.02.3",
            "v1.2.3",
            " 1.2.3",
            "1.2.3 ",
            "1.2.3-",
            "1.2.3-a..b",
            "1.2.3+",
            "1.2.3-01",
            "1.2.3-\u{e9}",
            "1.2.-3",
            "1.2.3-a_b",
        ] {
            assert!(Version::parse(text).is_err(), "{text:?}");
        }
        assert_eq!(
            Version::parse("1.2.3-01").unwrap_err(),
            "numeric SemVer prerelease identifiers cannot have leading zeroes: '1.2.3-01'"
        );
        assert_eq!(
            Version::parse("1.2").unwrap_err(),
            "invalid SemVer version: '1.2'"
        );
    }

    /// The order the SemVer 2.0.0 specification lists as its example, with numbers longer
    /// than any machine integer among the identifiers.
    #[test]
    fn precedence_is_the_specifications() {
        let ordered = [
            "1.0.0-alpha",
            "1.0.0-alpha.1",
            "1.0.0-alpha.99999999999999999999999",
            "1.0.0-alpha.beta",
            "1.0.0-beta",
            "1.0.0-beta.2",
            "1.0.0-beta.11",
            "1.0.0-rc.1",
            "1.0.0",
            "1.0.1",
            "1.1.0",
            "2.0.0",
            "10.0.0",
        ];
        for pair in ordered.windows(2) {
            assert_eq!(
                parse(pair[0]).precedence(&parse(pair[1])),
                Ordering::Less,
                "{pair:?}"
            );
        }
        assert_eq!(
            parse("1.0.0+a").precedence(&parse("1.0.0+b")),
            Ordering::Equal
        );
    }
}

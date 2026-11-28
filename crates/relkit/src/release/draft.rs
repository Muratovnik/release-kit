//! The check a draft passes before it is published: it is the unpublished draft of the
//! planned tag with the planned prerelease status, its body is the committed notes, and
//! its files are exactly the candidate's by name, size and digest.
//!
//! One check serves every step that leads to publication: the `github` publisher before
//! it publishes the draft it filled, `release draft` in the tag's workflow, and `release
//! run` before it publishes the draft that workflow left.

use serde_json::{Value, json};

use super::semver::Version;
use super::{Published, Result, publication, refused};
use crate::text::pystr;

/// What a draft must hold to be published.
pub struct Expected<'a> {
    pub tag: &'a str,
    pub version: &'a str,
    /// The planned file names.
    pub names: &'a Value,
    /// The candidate's files, each its name, size and digest, in name order.
    pub files: &'a Value,
    /// The notes, with LF line ends and no final newline.
    pub notes: &'a str,
}

/// What of a draft differs from what it must hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mismatch {
    /// It is not the unpublished draft of the tag with the planned prerelease status.
    State,
    Notes,
    Files,
}

/// The body of `release` as every notes comparison reads it: LF line ends, without the
/// newlines it ends on.
pub fn body(release: &Published) -> String {
    let body = release.record["body"]
        .as_str()
        .unwrap_or_default()
        .replace("\r\n", "\n");
    pystr::rstrip_chars(&body, "\n").to_owned()
}

/// The name, size and digest of a file, as a candidate records it.
pub fn file_identity(asset: &Value) -> Value {
    json!({"name": asset["name"], "size": asset["size"], "digest": asset["digest"]})
}

/// Check the draft `release`, whose assets as GitHub lists them are `assets`, against
/// `expected`: its files as a candidate records them, or what differs. An asset without
/// an uploaded identity, or a set of names other than the planned one, is refused.
pub fn check(
    release: &Published,
    assets: &[Value],
    expected: &Expected,
) -> Result<std::result::Result<Vec<Value>, Mismatch>> {
    let prerelease = Version::parse(expected.version)
        .map_err(refused)?
        .is_prerelease();
    if !release.draft || release.prerelease != prerelease || release.tag_name != expected.tag {
        return Ok(Err(Mismatch::State));
    }
    if body(release) != expected.notes {
        return Ok(Err(Mismatch::Notes));
    }
    let files: Vec<Value> = publication::asset_set(assets, expected.names)?
        .iter()
        .map(file_identity)
        .collect();
    if Value::from(files.clone()) != *expected.files {
        return Ok(Err(Mismatch::Files));
    }
    Ok(Ok(files))
}

#[cfg(test)]
mod tests {
    use super::*;

    const DIGEST: &str = "sha256:656df7e422fa9e6e64f01158d3a97ec5b63b9e241a17e5e730156ed344d8b964";

    fn draft(body: &str) -> Published {
        Published {
            id: 7.into(),
            tag_name: "v1.2.0".into(),
            draft: true,
            prerelease: false,
            record: json!({"id": 7, "tag_name": "v1.2.0", "draft": true, "body": body}),
        }
    }

    fn asset(name: &str, size: u64, digest: &str) -> Value {
        json!({"id": 3, "name": name, "size": size, "state": "uploaded", "digest": digest})
    }

    fn checked(release: &Published, assets: &[Value]) -> std::result::Result<Vec<Value>, Mismatch> {
        let names = json!(["app-1.2.0.txt"]);
        let files = json!([{"name": "app-1.2.0.txt", "size": 17, "digest": DIGEST}]);
        let expected = Expected {
            tag: "v1.2.0",
            version: "1.2.0",
            names: &names,
            files: &files,
            notes: "## 1.2.0\n\n- A second release.",
        };
        check(release, assets, &expected).expect("a checkable draft")
    }

    #[test]
    fn a_draft_with_the_candidate_files_and_the_notes_passes() {
        let assets = [asset("app-1.2.0.txt", 17, DIGEST)];
        // GitHub may keep the body with CRLF and a final newline.
        let release = draft("## 1.2.0\r\n\r\n- A second release.\r\n");
        assert_eq!(
            checked(&release, &assets),
            Ok(vec![
                json!({"name": "app-1.2.0.txt", "size": 17, "digest": DIGEST})
            ])
        );
    }

    #[test]
    fn a_draft_is_refused_by_its_state_its_notes_or_its_files() {
        let assets = [asset("app-1.2.0.txt", 17, DIGEST)];
        let notes = "## 1.2.0\n\n- A second release.";
        let mut published = draft(notes);
        published.draft = false;
        assert_eq!(checked(&published, &assets), Err(Mismatch::State));
        let mut prerelease = draft(notes);
        prerelease.prerelease = true;
        assert_eq!(checked(&prerelease, &assets), Err(Mismatch::State));
        let mut other = draft(notes);
        other.tag_name = "v1.2.1".into();
        assert_eq!(checked(&other, &assets), Err(Mismatch::State));
        // Trailing spaces are kept: the verification after publication reads them too.
        assert_eq!(
            checked(&draft("## 1.2.0\n\n- A second release.  "), &assets),
            Err(Mismatch::Notes)
        );
        assert_eq!(
            checked(&draft("## 1.2.0\n\n- Another release."), &assets),
            Err(Mismatch::Notes)
        );
        let larger = [asset("app-1.2.0.txt", 18, DIGEST)];
        assert_eq!(checked(&draft(notes), &larger), Err(Mismatch::Files));
        let changed = [asset(
            "app-1.2.0.txt",
            17,
            &format!("sha256:{}", "0".repeat(64)),
        )];
        assert_eq!(checked(&draft(notes), &changed), Err(Mismatch::Files));
    }

    #[test]
    fn a_draft_with_a_file_outside_the_plan_or_without_one_is_refused() {
        let notes = "## 1.2.0\n\n- A second release.";
        let extra = [
            asset("app-1.2.0.txt", 17, DIGEST),
            asset("extra.txt", 1, DIGEST),
        ];
        let names = json!(["app-1.2.0.txt"]);
        let files = json!([{"name": "app-1.2.0.txt", "size": 17, "digest": DIGEST}]);
        let expected = Expected {
            tag: "v1.2.0",
            version: "1.2.0",
            names: &names,
            files: &files,
            notes,
        };
        let refusal = check(&draft(notes), &extra, &expected).expect_err("an extra file");
        assert!(
            refusal.to_string().contains("planned exact file set"),
            "{refusal}"
        );
        let refusal = check(&draft(notes), &[], &expected).expect_err("no file");
        assert!(
            refusal.to_string().contains("planned exact file set"),
            "{refusal}"
        );
    }
}

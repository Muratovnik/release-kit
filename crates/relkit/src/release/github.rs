//! The `github` publisher's read side, through the GitHub CLI exactly as the reference
//! calls it (`release/backend.py`, `GitHub`): the repository's identity, its releases
//! and a release by tag or by id. `gh` holds the credential; relkit never sees it.

use serde_json::Value;

use super::repo::{Repo, TIMEOUT};
use super::{Error, Published, Result, refused};

/// `release.repository` on github.com, read through `gh api`.
pub struct GitHub<'a> {
    pub repo: &'a Repo<'a>,
    pub repository: String,
}

impl GitHub<'_> {
    /// `GET repos/OWNER/REPO<suffix>`, every page when `pages`; `None` for a 404 when the
    /// resource is `optional`.
    fn api(&self, suffix: &str, optional: bool, pages: bool) -> Result<Option<Value>> {
        let path = format!("repos/{}{suffix}", self.repository);
        let mut arguments = vec![
            "api",
            "--hostname",
            "github.com",
            "--method",
            "GET",
            path.as_str(),
        ];
        if pages {
            arguments.extend(["--paginate", "--slurp"]);
        }
        let ran = self.repo.run("gh", &arguments, TIMEOUT)?;
        if ran.code != 0 {
            // gh writes the API's error body to standard output.
            let status = serde_json::from_slice::<Value>(&ran.stdout)
                .ok()
                .and_then(|body| body.get("status").cloned());
            let missing = match status {
                Some(Value::String(text)) => text == "404",
                Some(Value::Number(number)) => number.as_i64() == Some(404),
                _ => false,
            };
            if optional && missing {
                return Ok(None);
            }
            return Err(refused(format!("gh exited {}", ran.code)));
        }
        serde_json::from_slice(&ran.stdout)
            .map(Some)
            .map_err(|_| refused("gh returned invalid JSON"))
    }

    /// The repository's own id, which receipts record as `repository_id`.
    pub fn identity(&self) -> Result<Value> {
        Ok(self.described()?.0)
    }

    /// The repository's id and its name as GitHub now gives it, which a redirect
    /// changes, from one request.
    pub fn described(&self) -> Result<(Value, String)> {
        let repository = self.api("", false, false)?.unwrap_or_default();
        let id = repository
            .get("id")
            .cloned()
            .ok_or_else(|| refused(format!("gh returned no id for {}", self.repository)))?;
        let name = repository
            .get("full_name")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        Ok((id, name))
    }

    /// Refuse to publish where releases are not immutable.
    pub fn preflight(&self) -> Result<()> {
        let setting = self.api("/immutable-releases", true, false)?;
        let enabled = setting
            .as_ref()
            .and_then(|setting| setting.get("enabled"))
            .is_some_and(super::versions::truthy);
        if !enabled {
            return Err(refused(format!(
                "enable immutable releases for {} (Settings > General > Releases) before \
                 publishing; no tag was created. This check needs repository administration \
                 read access",
                self.repository
            )));
        }
        Ok(())
    }

    /// The Actions workflow of the file `name`, as the API describes it.
    pub fn workflow(&self, name: &str) -> Result<Value> {
        Ok(self
            .api(&format!("/actions/workflows/{}", quote(name)), false, false)?
            .unwrap_or_default())
    }

    /// Every release and draft the caller can see.
    pub fn releases(&self) -> Result<Vec<Published>> {
        let pages = self
            .api("/releases?per_page=100", false, true)?
            .unwrap_or_default();
        let Value::Array(pages) = pages else {
            return Err(refused("gh returned no list of release pages"));
        };
        let mut releases = Vec::new();
        for page in pages {
            let Value::Array(items) = page else {
                return Err(refused("gh returned a release page that is not a list"));
            };
            for item in items {
                releases.push(published(item)?);
            }
        }
        Ok(releases)
    }

    /// The release of `tag`: the published one, else the one draft that claims it.
    pub fn release(&self, tag: &str) -> Result<Option<Published>> {
        let suffix = format!("/releases/tags/{}", quote(tag));
        if let Some(found) = self.api(&suffix, true, false)? {
            return published(found).map(Some);
        }
        // The tag endpoint returns only published releases; drafts are in the list for a
        // caller with push access.
        let mut matching: Vec<Published> = self
            .releases()?
            .into_iter()
            .filter(|item| item.tag_name == tag)
            .collect();
        if matching.len() > 1 {
            return Err(refused(format!(
                "multiple releases or drafts ({}) claim the tag {tag} in {}; delete the extras \
                 on its Releases page so exactly one remains, then retry",
                matching.len(),
                self.repository
            )));
        }
        Ok(matching.pop())
    }

    /// The release with this id, read by its id: the list may not show it yet.
    pub fn release_by_id(&self, identifier: u64) -> Result<Option<Published>> {
        self.api(&format!("/releases/{identifier}"), true, false)?
            .map(published)
            .transpose()
    }
}

/// A release as the API returns it, with the fields a release decision reads.
fn published(record: Value) -> Result<Published> {
    let text = |key: &str| record.get(key).and_then(Value::as_str).map(str::to_owned);
    let flag = |key: &str| record.get(key).and_then(Value::as_bool);
    match (
        record.get("id").cloned(),
        text("tag_name"),
        flag("draft"),
        flag("prerelease"),
    ) {
        (Some(id), Some(tag_name), Some(draft), Some(prerelease)) => Ok(Published {
            id,
            tag_name,
            draft,
            prerelease,
            record,
        }),
        _ => Err(Error::Refused(
            "gh returned a release without its id, tag, draft or prerelease field".into(),
        )),
    }
}

/// `urllib.parse.quote(text, safe="")`: every byte but ASCII letters, digits and `_.-~`
/// percent-encoded.
fn quote(text: &str) -> String {
    text.bytes()
        .map(|byte| {
            if byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b'-' | b'~') {
                char::from(byte).to_string()
            } else {
                format!("%{byte:02X}")
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tag_is_quoted_as_python_quotes_it() {
        assert_eq!(quote("v1.2.3-rc.1+b_~"), "v1.2.3-rc.1%2Bb_~");
        assert_eq!(quote("a/b \u{e9}"), "a%2Fb%20%C3%A9");
    }

    #[test]
    fn a_release_needs_the_fields_a_decision_reads() {
        let record =
            serde_json::json!({"id": 7, "tag_name": "v1.0.0", "draft": false, "prerelease": false});
        let read = published(record.clone()).expect("a release");
        assert_eq!(
            (read.id, read.tag_name.as_str(), read.draft),
            (7.into(), "v1.0.0", false)
        );
        let mut partial = record;
        partial.as_object_mut().expect("object").remove("draft");
        assert!(published(partial).is_err());
    }
}

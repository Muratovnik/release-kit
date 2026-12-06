//! `[fixture.receipts."TAG"]`: a release receipt the suite writes as a release writes
//! its own, at `.git/relkit/releases/TAG/state.json`.
//!
//! `state` is the receipt as JSON. Its strings expand the fixture's placeholders once
//! it is parsed, so a path with backslashes stays valid JSON, and `${sha256:PATH}`
//! names the digest of a repository file, such as the `source_config_sha256` of
//! `relkit.toml`. When the receipt has no `plan_sha256`, the suite adds the
//! fingerprint of its `plan` as release-kit 0.37.x computed it; a case that wants a
//! wrong one writes it. The file is written in the form 0.37.x wrote
//! ([`crate::pyjson`]). A receipt the relkit under test reads as valid therefore proves
//! that the suite's fingerprint equals its own.

use std::collections::BTreeMap;

use serde::Deserialize;
use serde_json::Value;

use crate::fixture::Scratch;
use crate::pyjson;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Seed {
    /// The receipt as JSON, its strings with placeholders.
    pub state: String,
}

/// Write every seeded receipt below the fixture repository's Git directory.
pub fn seed(scratch: &Scratch, receipts: &BTreeMap<String, Seed>) -> Result<(), String> {
    for (tag, seed) in receipts {
        let mut value: Value = serde_json::from_str(&seed.state)
            .map_err(|error| format!("receipt {tag}: state is not JSON: {error}"))?;
        expand(&mut value, scratch).map_err(|problem| format!("receipt {tag}: {problem}"))?;
        let Value::Object(fields) = &mut value else {
            return Err(format!("receipt {tag}: state is not a JSON object"));
        };
        if !fields.contains_key("plan_sha256") {
            let plan = fields
                .get("plan")
                .ok_or_else(|| format!("receipt {tag}: state has no plan to fingerprint"))?;
            let digest =
                pyjson::fingerprint(plan).map_err(|problem| format!("receipt {tag}: {problem}"))?;
            fields.insert("plan_sha256".to_owned(), Value::String(digest));
        }
        let text = pyjson::pretty(&value).map_err(|problem| format!("receipt {tag}: {problem}"))?;
        let directory = scratch.root.join(".git/relkit/releases").join(tag);
        std::fs::create_dir_all(&directory)
            .map_err(|error| format!("cannot create {}: {error}", directory.display()))?;
        let path = directory.join("state.json");
        std::fs::write(&path, text)
            .map_err(|error| format!("cannot write {}: {error}", path.display()))?;
    }
    Ok(())
}

fn expand(value: &mut Value, scratch: &Scratch) -> Result<(), String> {
    match value {
        Value::String(text) => *text = scratch.expand_with_digests(text)?,
        Value::Array(items) => {
            for item in items {
                expand(item, scratch)?;
            }
        }
        Value::Object(fields) => {
            for field in fields.values_mut() {
                expand(field, scratch)?;
            }
        }
        _ => {}
    }
    Ok(())
}

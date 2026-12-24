//! What a receipt pins, read as it was written: the settings a plan saved, and the
//! committed relkit.toml the plan was made from.
//!
//! Both are read tolerantly. A key this implementation no longer reads in a current
//! relkit.toml (`candidate_artifact`) is still read in a receipt and in the relkit.toml
//! it pins, and the pinned relkit.toml is read only for `[release]` and `[changelog]`,
//! with the changelog profiles' former names. Refusing a withdrawn key stays with the
//! current relkit.toml, so a release made before the withdrawal can still be read.
//! Both sides go through the same reading, so they compare equal exactly when they
//! hold the same settings.

use serde_json::{Map, Value, json};

use super::{Error, Result, refused};
use crate::config::release::{filename, release};
use crate::config::{ChangelogProfile, Publisher, Release};

/// The name a receipt's settings and a pinned relkit.toml may still carry.
const CANDIDATE_ARTIFACT: &str = "candidate_artifact";
const DEFAULT_CANDIDATE_ARTIFACT: &str = "release-candidate";

/// One release's settings, as both a receipt and its pinned relkit.toml give them.
#[derive(Debug, Clone)]
pub struct Settings {
    pub release: Release,
    pub candidate_artifact: String,
}

/// The `[changelog]` a release's notes were taken by.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Changelog {
    pub profile: ChangelogProfile,
    pub first_version: Option<String>,
}

/// The settings a plan saved, its JSON object read as the `[release]` table it was.
pub fn from_plan(settings: &Value) -> Result<Settings> {
    let Value::Object(fields) = settings else {
        return Err(refused("[release] must be a table"));
    };
    let mut table = toml::Table::new();
    for (key, value) in fields {
        let value = toml_value(value)
            .ok_or_else(|| refused(format!("release.{key} has a value a release never saves")))?;
        table.insert(key.clone(), value);
    }
    read(toml::Value::Table(table))
}

/// The settings and changelog of a pinned relkit.toml's text.
pub fn from_pinned(text: &str) -> Result<(Settings, Changelog)> {
    let raw = crate::config::parse_toml(text)
        .map_err(|error| refused(format!("pinned relkit.toml could not be read: {error}")))?;
    let settings = match raw.get("release") {
        Some(table) => read(table.clone())?,
        None => return Err(refused("[release] must be a table")),
    };
    Ok((settings, changelog(raw.get("changelog"))?))
}

/// The `[changelog]` of a committed relkit.toml's text, read as a pinned one is: the
/// profile notes republished from a later commit are held to.
pub fn changelog_of(text: &str) -> Result<Changelog> {
    let raw = crate::config::parse_toml(text)
        .map_err(|error| refused(format!("committed relkit.toml could not be read: {error}")))?;
    changelog(raw.get("changelog"))
}

/// `[release]` with `candidate_artifact` taken out of it before it is validated.
fn read(mut raw: toml::Value) -> Result<Settings> {
    let candidate_artifact = match raw
        .as_table_mut()
        .and_then(|table| table.remove(CANDIDATE_ARTIFACT))
    {
        None => DEFAULT_CANDIDATE_ARTIFACT.to_owned(),
        Some(toml::Value::String(name)) => name,
        Some(_) => return Err(refused("release.candidate_artifact must be a string")),
    };
    filename(&candidate_artifact).map_err(|error| refused(error.to_string()))?;
    let release = release(&raw).map_err(|error| refused(error.to_string()))?;
    Ok(Settings {
        release,
        candidate_artifact,
    })
}

/// The pinned `[changelog]`: `vue-like` is the former name of `conventional-changelog`,
/// and a release reads `legacy` or no profile by the `strict` rules.
fn changelog(section: Option<&toml::Value>) -> Result<Changelog> {
    let empty = toml::Table::new();
    let section = match section {
        None => &empty,
        Some(toml::Value::Table(table)) => table,
        Some(_) => return Err(refused("[changelog] must be a table")),
    };
    let mut unknown: Vec<&str> = section
        .keys()
        .map(String::as_str)
        .filter(|key| {
            !matches!(
                *key,
                "profile" | "first_version" | "generator" | "section_aliases" | "units"
            )
        })
        .collect();
    if !unknown.is_empty() {
        unknown.sort_unstable();
        return Err(refused(format!(
            "unknown [changelog] key(s): {}",
            unknown.join(", ")
        )));
    }
    let text = |key: &str| match section.get(key) {
        None => Ok(None),
        Some(toml::Value::String(text)) => Ok(Some(text.as_str())),
        Some(_) => Err(refused(format!("{key} must be a string"))),
    };
    let profile = match text("profile")? {
        None | Some("legacy" | "strict") => ChangelogProfile::Strict,
        Some("conventional-changelog" | "vue-like") => ChangelogProfile::ConventionalChangelog,
        Some(_) => {
            return Err(refused(
                "changelog.profile must be one of: conventional-changelog, legacy, strict",
            ));
        }
    };
    let first_version = text("first_version")?;
    if first_version.is_some_and(|first| !crate::changelog::is_version(first)) {
        return Err(refused(
            "changelog.first_version must be a SemVer version or tag",
        ));
    }
    Ok(Changelog {
        profile,
        first_version: first_version.map(str::to_owned),
    })
}

/// A JSON value as TOML; `null` has no TOML form and a release never saves one.
fn toml_value(value: &Value) -> Option<toml::Value> {
    Some(match value {
        Value::Null => return None,
        Value::Bool(flag) => toml::Value::Boolean(*flag),
        Value::Number(number) => match number.as_i64() {
            Some(integer) => toml::Value::Integer(integer),
            None => toml::Value::Float(number.as_f64()?),
        },
        Value::String(text) => toml::Value::String(text.clone()),
        Value::Array(items) => {
            toml::Value::Array(items.iter().map(toml_value).collect::<Option<_>>()?)
        }
        Value::Object(fields) => toml::Value::Table(
            fields
                .iter()
                .map(|(key, value)| Some((key.clone(), toml_value(value)?)))
                .collect::<Option<_>>()?,
        ),
    })
}

/// The settings a new plan saves for the current `[release]`, which no longer carries
/// `candidate_artifact`: its default, as the reference saves it.
pub fn saved_settings(release: &Release) -> Value {
    Settings {
        release: release.clone(),
        candidate_artifact: DEFAULT_CANDIDATE_ARTIFACT.to_owned(),
    }
    .to_json()
}

impl Settings {
    /// Every setting, by the reference's field names: what two readings are compared by.
    pub fn to_json(&self) -> Value {
        let release = &self.release;
        let publisher = match release.publisher {
            Publisher::Directory => "directory",
            Publisher::Github => "github",
            Publisher::GithubActions => "github-actions",
        };
        let mut fields = Map::new();
        for (key, value) in [
            ("version_file", json!(release.version_file)),
            ("version_pattern", json!(release.version_pattern)),
            ("assets", json!(release.assets)),
            ("checks", json!(release.checks)),
            ("smoke", json!(release.smoke)),
            ("smoke_platforms", json!(release.smoke_platforms)),
            ("repository", json!(release.repository)),
            ("workflow", json!(release.workflow)),
            ("required_jobs", json!(release.required_jobs)),
            ("publisher", json!(publisher)),
            ("build", json!(release.build)),
            ("directory", json!(release.directory)),
            ("remote", json!(release.remote)),
            ("branch", json!(release.branch)),
            ("changelog", json!(release.changelog)),
            ("checksum_file", json!(release.checksum_file)),
            ("require_guard", json!(release.require_guard)),
            ("owner_audit", json!(release.owner_audit)),
            ("require_provenance", json!(release.require_provenance)),
            ("timeout", json!(release.timeout)),
            ("command_timeout", json!(release.command_timeout)),
            ("candidate_jobs", json!(release.candidate_jobs)),
            (CANDIDATE_ARTIFACT, json!(self.candidate_artifact)),
        ] {
            fields.insert(key.to_owned(), value);
        }
        // Only what departs from the default, so that a plan of a project without these
        // settings is the one an earlier relkit made.
        if !release.check_branch.is_empty() {
            fields.insert("check_branch".to_owned(), json!(release.check_branch));
            fields.insert("check_jobs".to_owned(), json!(release.check_jobs));
        }
        if let Some(reuse) = release.reuse.to_json() {
            fields.insert("reuse".to_owned(), reuse);
        }
        Value::Object(fields)
    }
}

/// Whether the saved `settings` are hosted Actions settings; a receipt from before the
/// publisher was recorded keeps the Actions meaning it had.
pub fn hosted(settings: &Value) -> bool {
    settings
        .get("publisher")
        .and_then(Value::as_str)
        .unwrap_or("github-actions")
        == "github-actions"
}

impl From<crate::config::ConfigError> for Error {
    fn from(error: crate::config::ConfigError) -> Error {
        Error::Refused(error.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PINNED: &str = r#"
[changelog]
profile = "vue-like"
first_version = "1.0.0"

[release]
version_file = "VERSION"
version_pattern = "^([0-9]+[.][0-9]+[.][0-9]+)$"
assets = []
checks = [["make", "check"]]
smoke = [["make", "smoke"]]
smoke_platforms = ["linux"]
"#;

    /// The settings the reference saves for `PINNED`: every field, defaults included.
    fn saved() -> Value {
        json!({
            "version_file": "VERSION",
            "version_pattern": "^([0-9]+[.][0-9]+[.][0-9]+)$",
            "assets": [],
            "checks": [["make", "check"]],
            "smoke": [["make", "smoke"]],
            "smoke_platforms": ["linux"],
            "repository": "",
            "workflow": "",
            "required_jobs": [],
            "publisher": "directory",
            "build": [],
            "directory": ".cache/releases",
            "remote": "origin",
            "branch": "",
            "changelog": "CHANGELOG.md",
            "checksum_file": "",
            "require_guard": false,
            "owner_audit": false,
            "require_provenance": false,
            "timeout": 1800,
            "command_timeout": 600,
            "candidate_jobs": [],
            "candidate_artifact": "release-candidate"
        })
    }

    #[test]
    fn saved_settings_equal_the_pinned_relkit_toml_they_came_from() {
        let (pinned, changelog) = from_pinned(PINNED).expect("pinned");
        let plan = from_plan(&saved()).expect("saved");
        assert_eq!(pinned.to_json(), plan.to_json());
        assert_eq!(plan.to_json(), saved());
        assert_eq!(changelog.profile, ChangelogProfile::ConventionalChangelog);
        assert_eq!(changelog.first_version.as_deref(), Some("1.0.0"));
    }

    #[test]
    fn a_changed_setting_or_artifact_name_is_a_difference() {
        let (pinned, _) = from_pinned(PINNED).expect("pinned");
        let mut changed = saved();
        changed["timeout"] = 1799.into();
        assert_ne!(
            from_plan(&changed).expect("saved").to_json(),
            pinned.to_json()
        );
        let mut renamed = saved();
        renamed["candidate_artifact"] = "other-candidate".into();
        assert_ne!(
            from_plan(&renamed).expect("saved").to_json(),
            pinned.to_json()
        );
    }

    #[test]
    fn a_declared_reuse_is_saved_as_the_pinned_relkit_toml_gives_it() {
        for table in [
            "enabled = false",
            "tools = [[\"cc\", \"--version\"]]\ndependencies = \"installed-by-checks\"\nenvironment = []",
            "tools = [[\"cc\", \"-v\"]]\ndependencies = [[\"deps\"]]\nenvironment = [\"CI\"]",
        ] {
            let text = format!("{PINNED}\n[release.reuse]\n{table}\n");
            let (pinned, _) = from_pinned(&text).expect(table);
            let settings = pinned.to_json();
            assert!(settings["reuse"].is_object(), "{table}");
            assert_eq!(
                from_plan(&settings).expect(table).to_json(),
                settings,
                "{table}"
            );
        }
        let text = format!("{PINNED}\n[release.reuse]\nenabled = true\n");
        let (pinned, _) = from_pinned(&text).expect("the default, spelled out");
        assert_eq!(pinned.to_json(), saved());
    }

    #[test]
    fn a_partial_or_malformed_declaration_of_what_checks_read_is_refused() {
        let whole = [
            ("tools", "[[\"cc\", \"--version\"]]"),
            ("dependencies", "\"installed-by-checks\""),
            ("environment", "[\"CI\"]"),
        ];
        let read = |fields: &[(&str, &str)]| {
            let table: String = fields
                .iter()
                .map(|(key, value)| format!("{key} = {value}\n"))
                .collect();
            from_pinned(&format!("{PINNED}\n[release.reuse]\n{table}"))
                .map(|_| ())
                .map_err(|error| error.to_string())
        };
        assert_eq!(read(&whole), Ok(()));
        for (index, (key, _)) in whole.iter().enumerate() {
            let mut partial = whole.to_vec();
            partial.remove(index);
            let refusal = read(&partial).expect_err(key);
            assert!(refusal.ends_with(&format!("missing {key}")), "{refusal}");
        }
        for (key, value) in [
            ("tools", "[]"),
            ("dependencies", "\"yes\""),
            ("dependencies", "[]"),
            ("environment", "[\"A=B\"]"),
            ("environment", "[\"A\", \"A\"]"),
            ("enabled", "\"no\""),
            ("inputs", "[]"),
        ] {
            let mut changed: Vec<_> = whole
                .iter()
                .copied()
                .filter(|(known, _)| *known != key)
                .collect();
            changed.push((key, value));
            let refusal = read(&changed).expect_err(value);
            assert!(refusal.contains(key), "{refusal}");
        }
    }

    #[test]
    fn a_withdrawn_key_is_read_in_a_receipt_but_an_unknown_one_is_refused() {
        let pinned = PINNED.replace(
            "smoke_platforms = [\"linux\"]",
            "smoke_platforms = [\"linux\"]\ncandidate_artifact = \"release-candidate\"",
        );
        assert!(from_pinned(&pinned).is_ok());
        let mut unknown = saved();
        unknown["surprise"] = true.into();
        let error = from_plan(&unknown).expect_err("unknown key");
        assert!(error.to_string().contains("surprise"), "{error}");
        let mut empty = saved();
        empty["timeout"] = Value::Null;
        assert!(from_plan(&empty).is_err());
    }

    #[test]
    fn the_pinned_changelog_reads_former_profile_names() {
        for (profile, read) in [
            ("legacy", ChangelogProfile::Strict),
            ("strict", ChangelogProfile::Strict),
            (
                "conventional-changelog",
                ChangelogProfile::ConventionalChangelog,
            ),
        ] {
            let text = PINNED.replace("vue-like", profile);
            assert_eq!(
                from_pinned(&text).expect(profile).1.profile,
                read,
                "{profile}"
            );
        }
        let without = PINNED.replace("profile = \"vue-like\"\n", "");
        assert_eq!(
            from_pinned(&without).expect("no profile").1.profile,
            ChangelogProfile::Strict
        );
        assert!(from_pinned(&PINNED.replace("vue-like", "other")).is_err());
    }

    #[test]
    fn only_hosted_actions_settings_are_hosted() {
        assert!(!hosted(&saved()));
        assert!(hosted(
            &json!({"workflow": ".github/workflows/release.yml"})
        ));
        assert!(hosted(&json!({"publisher": "github-actions"})));
    }
}

//! What a step leaves outside its output: files, GitHub as `stand-in-gh` recorded it,
//! and the refs of `${remote}`. Each check adds a line per difference.

use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};

use serde_json::Value;

use crate::case::{ExpectRemote, FileExpectation};
use crate::fixture::Scratch;
use crate::github;
use crate::matching::{self, Normaliser, Resolve};

/// `files` and `files_absent`; `inputs` expands a path, `revisions` a JSON pattern.
pub fn files(
    root: &Path,
    expected: &BTreeMap<String, FileExpectation>,
    absent: &[String],
    normaliser: &Normaliser,
    inputs: &mut Resolve,
    revisions: &mut Resolve,
    differences: &mut Vec<String>,
) -> Result<(), String> {
    for (name, wanted) in expected {
        let pattern = root.join(matching::expand(name, inputs)?);
        let found = paths(&pattern)?;
        if found.is_empty() {
            differences.push(format!("file {name}: no path matches"));
        }
        for path in found {
            let label = if name.contains('*') {
                format!("file {name} ({})", normaliser.text(&path.to_string_lossy()))
            } else {
                format!("file {name}")
            };
            let bytes = match std::fs::read(&path) {
                Ok(bytes) => bytes,
                Err(error) => {
                    differences.push(format!("{label}: cannot be read: {error}"));
                    continue;
                }
            };
            match wanted {
                FileExpectation::Text(text) if bytes == text.as_bytes() => {}
                FileExpectation::Text(text) => differences.push(format!(
                    "{label}: expected {text:?}, got {:?}",
                    String::from_utf8_lossy(&bytes)
                )),
                FileExpectation::Json(file) => {
                    let mut pattern: Value = serde_json::from_str(&file.json).map_err(|error| {
                        format!("{label}: the json pattern is not JSON: {error}")
                    })?;
                    expand_json(&mut pattern, revisions)?;
                    match serde_json::from_slice::<Value>(&bytes) {
                        Ok(mut actual) => {
                            normaliser.json(&mut actual);
                            matching::json(&pattern, &actual, &label, differences);
                        }
                        Err(error) => differences.push(format!("{label}: not JSON: {error}")),
                    }
                }
                FileExpectation::Contains(file) => {
                    let text = normaliser.text(&String::from_utf8_lossy(&bytes));
                    for wanted in &file.contains {
                        let wanted = matching::expand(wanted, revisions)?;
                        if !text.contains(&wanted) {
                            differences.push(format!("{label}: does not contain {wanted:?}"));
                        }
                    }
                }
            }
        }
    }
    for name in absent {
        let pattern = root.join(matching::expand(name, inputs)?);
        for path in paths(&pattern)? {
            if path.symlink_metadata().is_ok() {
                differences.push(format!(
                    "file {name}: exists ({})",
                    normaliser.text(&path.to_string_lossy())
                ));
            }
        }
    }
    Ok(())
}

/// The paths a name stands for: itself, or with a `*` in some of its names, every
/// existing path they match, in order.
fn paths(pattern: &Path) -> Result<Vec<PathBuf>, String> {
    if !pattern.to_string_lossy().contains('*') {
        return Ok(vec![pattern.to_path_buf()]);
    }
    let mut found = vec![PathBuf::new()];
    for component in pattern.components() {
        let text = component.as_os_str().to_string_lossy().into_owned();
        let is_name = matches!(component, Component::Normal(_));
        let mut next = Vec::new();
        for base in found {
            if !is_name || !text.contains('*') {
                next.push(base.join(component.as_os_str()));
                continue;
            }
            let Ok(entries) = std::fs::read_dir(&base) else {
                continue;
            };
            let mut names: Vec<PathBuf> = entries
                .flatten()
                .filter(|entry| wildcard(&text, &entry.file_name().to_string_lossy()))
                .map(|entry| entry.path())
                .collect();
            names.sort();
            next.extend(names);
        }
        found = next;
    }
    Ok(found
        .into_iter()
        .filter(|path| path.symlink_metadata().is_ok())
        .collect())
}

/// Whether `name` matches `pattern`, where `*` stands for any run of characters.
fn wildcard(pattern: &str, name: &str) -> bool {
    match pattern.split_once('*') {
        None => pattern == name,
        Some((head, tail)) => {
            let Some(rest) = name.strip_prefix(head) else {
                return false;
            };
            (0..=rest.len())
                .filter(|&index| rest.is_char_boundary(index))
                .any(|index| wildcard(tail, &rest[index..]))
        }
    }
}

/// `[expect.github]`: the changes the step's calls made (the journal from `before`)
/// and the releases left.
pub fn github(
    scratch: &Path,
    wanted: &github::Expect,
    before: usize,
    revisions: &mut Resolve,
    differences: &mut Vec<String>,
) -> Result<(), String> {
    let paths = github::Paths::new(scratch);
    let calls = github::journal(&paths)?;
    if let Some(mutations) = &wanted.mutations {
        let mutations = mutations
            .iter()
            .map(|mutation| matching::expand(mutation, revisions))
            .collect::<Result<Vec<_>, _>>()?;
        let made = github::changes(calls.get(before..).unwrap_or_default());
        if made != mutations {
            differences.push(format!(
                "github: expected the changes {mutations:?}, the calls made {made:?}"
            ));
        }
    }
    if let Some(pattern) = &wanted.releases {
        let Some(state) = github::load(&paths)? else {
            return Err("expect.github.releases needs [fixture.github]".to_owned());
        };
        let mut pattern: Value = serde_json::from_str(pattern)
            .map_err(|error| format!("expect.github.releases is not JSON: {error}"))?;
        expand_json(&mut pattern, revisions)?;
        let tags = github::remote_tags(&scratch.join("remote.git"))
            .into_iter()
            .map(|(name, (object, _))| (name, object))
            .collect();
        let actual = github::visible_releases(&state, &tags);
        matching::json(&pattern, &actual, "github.releases", differences);
    }
    Ok(())
}

/// `[expect.remote]`: the refs of `${remote}`, with `REF^{}` for a peeled tag.
pub fn remote(
    scratch: &Scratch,
    wanted: &ExpectRemote,
    revisions: &mut Resolve,
    differences: &mut Vec<String>,
) -> Result<(), String> {
    let remote = scratch.remote.to_string_lossy().into_owned();
    let listing = scratch.git(
        &scratch.base,
        &[
            "--git-dir",
            &remote,
            "for-each-ref",
            "--format=%(refname) %(objectname) %(*objectname)",
        ],
        None,
    )?;
    let mut refs = BTreeMap::new();
    for line in listing.lines() {
        let mut fields = line.split(' ');
        if let (Some(name), Some(object)) = (fields.next(), fields.next()) {
            refs.insert(name.to_owned(), object.to_owned());
            if let Some(peeled) = fields.next().filter(|peeled| !peeled.is_empty()) {
                refs.insert(format!("{name}^{{}}"), peeled.to_owned());
            }
        }
    }
    for (name, object) in &wanted.refs {
        let object = matching::expand(object, revisions)?;
        match refs.get(name) {
            Some(found) if *found == object => {}
            Some(found) => {
                differences.push(format!("remote {name}: expected {object}, got {found}"));
            }
            None => differences.push(format!("remote {name}: missing, expected {object}")),
        }
    }
    for name in &wanted.absent {
        if let Some(found) = refs.get(name) {
            differences.push(format!("remote {name}: exists at {found}"));
        }
    }
    Ok(())
}

pub fn expand_json(value: &mut Value, resolve: &mut Resolve) -> Result<(), String> {
    match value {
        Value::String(text) => *text = matching::expand(text, resolve)?,
        Value::Array(items) => {
            for item in items {
                expand_json(item, resolve)?;
            }
        }
        Value::Object(fields) => {
            for field in fields.values_mut() {
                expand_json(field, resolve)?;
            }
        }
        _ => {}
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wildcard_matches_any_run_within_one_name() {
        assert!(wildcard("*.json", "0123abcd.json"));
        assert!(wildcard("*.json", ".json"));
        assert!(!wildcard("*.json", "ready.log"));
        assert!(wildcard("a*b*c", "aXbYc"));
        assert!(!wildcard("a*b", "ab/c"));
        assert!(wildcard("ready.json", "ready.json"));
    }

    #[test]
    fn a_path_pattern_lists_the_files_it_matches() {
        let directory = tempfile::tempdir().expect("a directory");
        let attempts = directory.path().join("v1.2.0");
        std::fs::create_dir_all(attempts.join("abc")).unwrap();
        for name in ["abc.json", "def.json", "ready.log"] {
            std::fs::write(attempts.join(name), "{}").unwrap();
        }
        let found = paths(&directory.path().join("v1.2.0").join("*.json")).unwrap();
        assert_eq!(
            found,
            vec![attempts.join("abc.json"), attempts.join("def.json")]
        );
        assert!(
            paths(&directory.path().join("*").join("none.*"))
                .unwrap()
                .is_empty()
        );
    }
}

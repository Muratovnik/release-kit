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
                FileExpectation::Stages(file) => {
                    stage_lines(&bytes, &file.stages, &label, differences);
                    for name in &file.stages_absent {
                        let lines = stage_names(&bytes)
                            .iter()
                            .filter(|found| *found == name)
                            .count();
                        if lines > 0 {
                            differences.push(format!(
                                "{label}: the stage {name} has {lines} line(s), expected none"
                            ));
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

/// `files_text_absent`: each named file must exist and hold none of its texts. A file
/// that is not there fails, so a command that writes nothing cannot pass for one that
/// wrote nothing forbidden. `inputs` expands a path, `revisions` a text.
pub fn files_text_absent(
    root: &Path,
    expected: &BTreeMap<String, Vec<String>>,
    normaliser: &Normaliser,
    inputs: &mut Resolve,
    revisions: &mut Resolve,
    differences: &mut Vec<String>,
) -> Result<(), String> {
    for (name, texts) in expected {
        let found = paths(&root.join(matching::expand(name, inputs)?))?;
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
            for text in texts {
                let text = matching::expand(text, revisions)?;
                let needle = text.as_bytes();
                if needle.is_empty() || bytes.windows(needle.len()).any(|part| part == needle) {
                    differences.push(format!("{label}: contains {text:?}"));
                }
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

/// `{ stages = [...] }` of [`FileExpectation`]: the named stages' lines in order, every
/// stage line in its documented shape.
fn stage_lines(bytes: &[u8], wanted: &[String], label: &str, differences: &mut Vec<String>) {
    let named: Vec<&str> = wanted
        .iter()
        .filter_map(|entry| entry.split(' ').next())
        .collect();
    let mut found = Vec::new();
    // Every stage of the file, for a reader of a difference.
    let mut all = Vec::new();
    for line in String::from_utf8_lossy(bytes).lines() {
        let Some(rest) = line.strip_prefix('[') else {
            continue;
        };
        if !rest.contains("] stage ") {
            continue;
        }
        match stage_line(rest) {
            Some((name, Some(event))) => {
                all.push(format!("{name} {event}"));
                if named.contains(&name) {
                    found.push(format!("{name} {event}"));
                }
            }
            Some(_) => {}
            None => differences.push(format!("{label}: a stage line out of shape: {line:?}")),
        }
    }
    if found != wanted {
        differences.push(format!(
            "{label}: expected the stage lines {wanted:?}, got {found:?}; the file's stages: {all:?}"
        ));
    }
}

/// The stage of every stage line in shape, heartbeats included.
fn stage_names(bytes: &[u8]) -> Vec<String> {
    String::from_utf8_lossy(bytes)
        .lines()
        .filter_map(|line| {
            let (name, _) = stage_line(line.strip_prefix('[')?)?;
            Some(name.to_owned())
        })
        .collect()
}

/// The stage and its event of `TIME] stage NAME: EVENT`, the event `None` for a
/// heartbeat; `None` for a line out of shape.
fn stage_line(line: &str) -> Option<(&str, Option<&'static str>)> {
    let (time, rest) = line.split_once("] stage ")?;
    let (name, event) = rest.split_once(": ")?;
    let shape = |text: &str, pattern: &str| {
        text.len() == pattern.len()
            && text
                .bytes()
                .zip(pattern.bytes())
                .all(|(byte, model)| match model {
                    b'9' => byte.is_ascii_digit(),
                    b'+' => byte == b'+' || byte == b'-',
                    _ => byte == model,
                })
    };
    // Seconds, or seconds to a tenth, then `s)`.
    let seconds = |text: &str, tenths: bool| {
        let Some(number) = text.strip_suffix("s)") else {
            return false;
        };
        let (whole, tenth) = match number.split_once('.') {
            Some((whole, tenth)) if tenths => (whole, Some(tenth)),
            None if !tenths => (number, None),
            _ => return false,
        };
        !whole.is_empty()
            && whole.bytes().all(|byte| byte.is_ascii_digit())
            && tenth.is_none_or(|tenth| tenth.len() == 1 && tenth.as_bytes()[0].is_ascii_digit())
    };
    if !shape(time, "9999-99-99T99:99:99+99:99")
        || name.is_empty()
        || !name
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
    {
        return None;
    }
    // The event, and whether its duration is in shape.
    let (event, in_shape) = if event == "start" {
        (Some("start"), true)
    } else if let Some(duration) = event.strip_prefix("done (") {
        (Some("done"), seconds(duration, true))
    } else if let Some(duration) = event.strip_prefix("failed (") {
        (Some("failed"), seconds(duration, true))
    } else if let Some(duration) = event.strip_prefix("running (") {
        (None, seconds(duration, false))
    } else {
        (None, false)
    };
    in_shape.then_some((name, event))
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
    fn stage_lines_are_read_in_their_documented_shape() {
        assert_eq!(
            stage_line("2026-10-16T12:34:56+03:00] stage local-checks: start"),
            Some(("local-checks", Some("start")))
        );
        assert_eq!(
            stage_line("2026-10-16T12:35:41-05:00] stage push: done (45.2s)"),
            Some(("push", Some("done")))
        );
        assert_eq!(
            stage_line("2026-10-16T12:35:41+00:00] stage ci: failed (0.0s)"),
            Some(("ci", Some("failed")))
        );
        assert_eq!(
            stage_line("2026-10-16T12:35:26+03:00] stage ci: running (30s)"),
            Some(("ci", None))
        );
        for line in [
            "2026-10-16 12:34:56] stage ci: start",
            "2026-10-16T12:34:56+03:00] stage ci: done (45s)",
            "2026-10-16T12:34:56+03:00] stage ci: running (3.0s)",
            "2026-10-16T12:34:56+03:00] stage CI: start",
            "2026-10-16T12:34:56+03:00] stage ci: begun",
        ] {
            assert_eq!(stage_line(line), None, "{line}");
        }
    }

    #[test]
    fn the_named_stages_must_be_the_list_in_order() {
        let log = b"[2026-10-16T12:34:56+03:00] stage preflight: start\n\
            project output\n\
            [2026-10-16T12:34:56+03:00] stage betterleaks: start\n\
            [2026-10-16T12:34:57+03:00] stage preflight: running (1s)\n\
            [2026-10-16T12:34:58+03:00] stage preflight: done (2.0s)\n";
        let mut differences = Vec::new();
        let wanted = ["preflight start", "preflight done"].map(str::to_owned);
        stage_lines(log, &wanted, "log", &mut differences);
        assert!(differences.is_empty(), "{differences:?}");
        let wanted = ["preflight done", "preflight start"].map(str::to_owned);
        stage_lines(log, &wanted, "log", &mut differences);
        assert_eq!(differences.len(), 1, "{differences:?}");
        let mut differences = Vec::new();
        stage_lines(
            b"[2026-10-16T12:34:56] stage preflight: start\n",
            &[],
            "log",
            &mut differences,
        );
        assert_eq!(differences.len(), 1, "{differences:?}");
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

//! Published version boundaries and occupied refs, two independent observations
//! (`release/versions.py`). Only a publication is a boundary: a version tag that no
//! release publishes neither advances the next number nor is skipped over.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::Path;

use serde_json::{Map, Value, json};

use super::repo::Repo;
use super::semver::Version;
use super::{Bump, Published, Publisher, Result, refused};
use crate::canonical;
use crate::config::release::{Publisher as Kind, Release};
use crate::storage;

/// The largest receipt relkit reads.
pub const READ_LIMIT: u64 = 2 * 1024 * 1024;

/// The proposal `release next` makes.
pub struct Next {
    pub version: String,
    pub tag: String,
    /// The latest stable publication this line descends from: its tag, tag object,
    /// commit and release id.
    pub previous: Option<Value>,
    pub bump: Bump,
    pub occupied: bool,
}

impl Next {
    /// `data.next`; `prerelease` stays in the payload, always empty.
    pub fn to_json(&self) -> Value {
        json!({
            "version": self.version,
            "tag": self.tag,
            "previous": self.previous,
            "bump": self.bump.name(),
            "prerelease": "",
            "tag_state": self.tag_state(),
        })
    }

    pub fn tag_state(&self) -> &'static str {
        if self.occupied {
            "occupied"
        } else {
            "available"
        }
    }
}

/// The published stable releases whose tag names a version, after the receipts of this
/// checkout are checked against what the publisher now shows.
fn records(repo: &Repo, publisher: &Publisher) -> Result<Vec<(Version, Published)>> {
    let releases: Vec<Published> = publisher
        .releases()?
        .into_iter()
        .filter(|release| !release.draft)
        .collect();
    let current = publisher.identity()?;
    let receipts = storage::service_root(&repo.root, repo.cancel)
        .map_err(super::Error::from)?
        .join("releases");
    if receipts.exists() {
        let mut moved = BTreeSet::new();
        for path in receipt_paths(&receipts)? {
            let state = read_receipt(&repo.root, &path)?;
            let from = check_recorded(&state, &repo.root, &path, &current, &releases)?;
            moved.extend(from.map(str::to_owned));
        }
        for from in &moved {
            say_moved(from);
        }
    }
    let mut records = Vec::new();
    for release in releases {
        let Some(number) = release
            .tag_name
            .strip_prefix('v')
            .and_then(|version| Version::parse(version).ok())
        else {
            continue;
        };
        // A stable-looking tag an outside publisher marked as a preview has never been a
        // stable boundary.
        if release.prerelease && !number.is_prerelease() {
            continue;
        }
        records.push((number, release));
    }
    Ok(records)
}

/// Each `<tag>/state.json` below the receipts directory, abandoned attempts included.
fn receipt_paths(receipts: &Path) -> Result<Vec<std::path::PathBuf>> {
    let receipts = storage::checked(receipts).map_err(super::Error::from)?;
    let listing = std::fs::read_dir(&receipts)
        .map_err(|error| refused(format!("{} could not be read: {error}", receipts.display())))?;
    let mut paths = Vec::new();
    for entry in listing {
        let entry = entry.map_err(|error| {
            refused(format!("{} could not be read: {error}", receipts.display()))
        })?;
        let path = entry.path().join("state.json");
        if path.is_file() {
            paths.push(path);
        }
    }
    paths.sort();
    Ok(paths)
}

/// A receipt under `root`, bounded in size and parsed.
pub fn read_receipt(root: &Path, path: &Path) -> Result<Value> {
    let path = storage::inside(root, path).map_err(super::Error::from)?;
    let size = std::fs::metadata(&path)
        .map_err(|error| refused(format!("{} could not be read: {error}", path.display())))?
        .len();
    if size > READ_LIMIT {
        return Err(refused("saved release state exceeds the read limit"));
    }
    super::directory::read_json(&path)
}

/// Whether a stored root names the checkout at `root`, which is already spelled as a
/// release root: both sides go through the same spelling.
pub fn same_root(stored: &Value, root: &Path) -> bool {
    stored
        .as_str()
        .and_then(|stored| storage::root_spelling(Path::new(stored)).ok())
        .is_some_and(|stored| stored == root)
}

/// The checkout the receipt at `path` was written in, when it is not the one at `root`
/// and its folder no longer exists: this checkout was then renamed or moved since, and
/// the caller still has to compare where the two publish. A recorded folder that is
/// there makes this checkout a copy, refused naming both.
pub fn moved_from<'s>(
    stored: Option<&'s Value>,
    root: &Path,
    path: &Path,
) -> Result<Option<&'s str>> {
    if stored.is_some_and(|stored| same_root(stored, root)) {
        return Ok(None);
    }
    let recorded = match stored {
        Some(Value::String(stored)) if is_gone(Path::new(stored)) => return Ok(Some(stored)),
        Some(Value::String(stored)) => format!("the checkout {stored}"),
        _ => "no checkout".to_owned(),
    };
    Err(refused(format!(
        "invalid local publication receipt {}: it records {recorded}, and this checkout is {}; \
         reconcile it explicitly",
        path.display(),
        root.display()
    )))
}

/// Whether nothing is at the absolute `path`; a path that cannot be looked at may still
/// be there.
fn is_gone(path: &Path) -> bool {
    path.is_absolute()
        && std::fs::symlink_metadata(path)
            .is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound)
}

/// The refusal of the receipt at `path` from the checkout `moved`, now gone, which
/// published somewhere else than this one does.
pub fn moved_elsewhere(moved: &str, path: &Path) -> super::Error {
    refused(format!(
        "invalid local publication receipt {}: it records the checkout {moved}, which no longer \
         exists, and another publication repository than this checkout's; reconcile it explicitly",
        path.display()
    ))
}

/// Say on standard error that receipts of the checkout `moved`, now gone, are read as
/// this one's.
pub fn say_moved(moved: &str) {
    eprintln!(
        "relkit release: this checkout was moved from {moved}, which no longer exists; its \
         release receipts still count"
    );
}

/// Refuse a receipt that is not this checkout's, and one whose recorded publication the
/// publisher no longer shows as it was; what is returned is [`moved_from`]'s.
fn check_recorded<'s>(
    state: &'s Value,
    root: &Path,
    path: &Path,
    current: &Value,
    releases: &[Published],
) -> Result<Option<&'s str>> {
    let empty = Map::new();
    let plan = state
        .get("plan")
        .and_then(Value::as_object)
        .unwrap_or(&empty);
    let fingerprint = canonical::fingerprint(&Value::Object(plan.clone()));
    let recorded = state.get("plan").and_then(|plan| plan.get("root"));
    let moved = moved_from(recorded, root, path)?;
    let invalid = |problem: &str| {
        refused(format!(
            "invalid local publication receipt {}: {problem}; reconcile it explicitly",
            path.display()
        ))
    };
    if state.get("plan_sha256").and_then(Value::as_str) != Some(fingerprint.as_str()) {
        return Err(invalid("its plan differs from its recorded fingerprint"));
    }
    let destination = plan.get("repository_id");
    if destination != Some(current) {
        if let Some(moved) = moved {
            return Err(moved_elsewhere(moved, path));
        }
        if destination.is_some() {
            return Ok(None);
        }
    }
    let malformed = || invalid("it does not name its published release");
    let mut known = Vec::new();
    if state.get("publication").and_then(Value::as_str) == Some("published") {
        let tag = plan
            .get("tag")
            .and_then(Value::as_str)
            .ok_or_else(malformed)?;
        let id = state.get("release_id").ok_or_else(malformed)?;
        known.push((tag, id));
    }
    if let Some(previous) = plan.get("previous").filter(|previous| truthy(previous))
        && let Some(id) = previous.get("release_id")
    {
        let tag = previous
            .get("tag")
            .and_then(Value::as_str)
            .ok_or_else(malformed)?;
        known.push((tag, id));
    }
    for (tag, id) in known {
        let Some(release) = releases
            .iter()
            .find(|release| release.tag_name == tag && &release.id == id)
        else {
            return Err(refused(
                "previously recorded published release disappeared or changed identity; \
                 reconcile explicitly",
            ));
        };
        let prerelease = Version::parse(tag.strip_prefix('v').unwrap_or(tag))
            .map_err(refused)?
            .is_prerelease();
        if release.prerelease != prerelease {
            return Err(refused(
                "previously recorded published release changed prerelease status",
            ));
        }
    }
    Ok(moved)
}

/// Python's truthiness of a JSON value.
pub fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(flag) => *flag,
        Value::Number(number) => number.as_f64() != Some(0.0),
        Value::String(text) => !text.is_empty(),
        Value::Array(items) => !items.is_empty(),
        Value::Object(fields) => !fields.is_empty(),
    }
}

/// The publications this checkout can stand on: each tag held here exactly as the
/// destination holds it, and reachable from `sha`. A preview counts only on the line of
/// `prerelease_core`, the core of a preview being planned.
fn validated(
    repo: &Repo,
    refs: &BTreeMap<String, String>,
    sha: &str,
    records: &[(Version, Published)],
    prerelease_core: Option<[u64; 3]>,
) -> Result<Vec<(Version, Value)>> {
    let local = repo.local_tags()?;
    let commits = repo.tag_commits()?;
    let reachable = repo.merged_tags(sha)?;
    let mut candidates = Vec::new();
    let mut seen = HashSet::new();
    for (number, release) in records {
        // A preview is never a stable boundary.
        if number.is_prerelease() && Some(number.core) != prerelease_core {
            continue;
        }
        let tag = &release.tag_name;
        if release.prerelease != number.is_prerelease() {
            return Err(refused(format!(
                "published prerelease {tag} is not marked as a prerelease"
            )));
        }
        if !seen.insert(tag.clone()) {
            return Err(refused(format!("multiple published releases claim {tag}")));
        }
        let name = format!("refs/tags/{tag}");
        let held = refs.get(&name).filter(|oid| !oid.is_empty());
        let Some(oid) = held.filter(|oid| local.get(&name) == Some(*oid)) else {
            return Err(refused(format!(
                "published tag {tag} is missing or differs locally/remotely; review and fetch \
                 explicitly"
            )));
        };
        if !reachable.contains(&name) {
            return Err(refused(format!(
                "published tag {tag} is outside this release ancestry; reconcile release lines \
                 explicitly"
            )));
        }
        candidates.push((
            number.clone(),
            json!({
                "tag": tag,
                "oid": oid,
                "sha": commits.get(&name),
                "release_id": release.id,
            }),
        ));
    }
    Ok(candidates)
}

/// The one item of highest precedence, if any; two of equal precedence are refused.
fn latest<T: Clone>(candidates: &[(Version, T)]) -> Result<Option<T>> {
    let Some((highest, _)) = candidates
        .iter()
        .max_by(|(first, _), (second, _)| first.precedence(second))
    else {
        return Ok(None);
    };
    let selected: Vec<&T> = candidates
        .iter()
        .filter(|(number, _)| number.precedence(highest).is_eq())
        .map(|(_, item)| item)
        .collect();
    if selected.len() != 1 {
        return Err(refused(
            "published versions have equal SemVer precedence; reconcile their build \
             identities explicitly",
        ));
    }
    Ok(Some(selected[0].clone()))
}

/// The declared first version, without which nothing published means no number.
fn first(first_version: Option<&str>) -> Result<Version> {
    first_version
        .and_then(|first| Version::parse(crate::changelog::normalize(first)).ok())
        .ok_or_else(|| {
            refused("no published stable release: declare changelog.first_version explicitly")
        })
}

/// The publication `version`, planned at `sha`, follows: the latest one this checkout
/// stands on, which it must advance, or none, when `version` starts the declared first
/// release line.
pub fn predecessor(
    repo: &Repo,
    publisher: &Publisher,
    refs: &BTreeMap<String, String>,
    version: &str,
    sha: &str,
    first_version: Option<&str>,
) -> Result<Option<Value>> {
    let current = Version::parse(version).map_err(refused)?;
    let prerelease_core = current.is_prerelease().then_some(current.core);
    let records = records(repo, publisher)?;
    let previous = latest(&validated(repo, refs, sha, &records, prerelease_core)?)?;
    match &previous {
        Some(previous) => {
            let tag = previous["tag"].as_str().unwrap_or_default();
            let published =
                Version::parse(tag.strip_prefix('v').unwrap_or(tag)).map_err(refused)?;
            if current.precedence(&published).is_le() {
                return Err(refused(format!(
                    "version must advance published release {tag}"
                )));
            }
        }
        None => {
            let initial = first(first_version)?;
            if current.core != initial.core
                || (initial.is_prerelease() && current.precedence(&initial).is_lt())
            {
                return Err(refused(
                    "no published release: declare changelog.first_version for this initial \
                     release line",
                ));
            }
        }
    }
    Ok(previous)
}

/// Refuse notes that drop a linked change of an earlier, unpublished entry between the
/// previous publication and `version`: the entry of a final release carries the changes
/// of its release candidates. `text` is the whole committed changelog.
pub fn check_carried_changes(
    repo: &Repo,
    text: &str,
    notes: &str,
    version: &str,
    previous: Option<&Value>,
) -> Result<()> {
    let parse = |value: &str| Version::parse(value).map_err(refused);
    let current = parse(version)?;
    let previous_tag = previous.and_then(|previous| previous["tag"].as_str());
    let floor = previous_tag
        .map(|tag| parse(tag.strip_prefix('v').unwrap_or(tag)))
        .transpose()?;
    let mut skipped = false;
    let mut earlier_lines = Vec::new();
    for line in crate::changelog::visible_lines(text) {
        if let Some(label) = crate::changelog::heading_label(&line) {
            skipped = match Version::parse(crate::changelog::normalize(label)) {
                Ok(number) => {
                    floor
                        .as_ref()
                        .is_none_or(|floor| floor.precedence(&number).is_lt())
                        && number.precedence(&current).is_lt()
                }
                Err(_) => false,
            };
        }
        if skipped {
            earlier_lines.push(line);
        }
    }
    let labels = |text: &str| -> Vec<String> {
        crate::changelog::commit_links(text)
            .into_iter()
            .map(|(label, _)| label.to_owned())
            .collect()
    };
    let carried = labels(&crate::changelog::visible_lines(notes).join("\n"));
    let skipped = labels(&earlier_lines.join("\n"));
    let commits = repo.commits(carried.iter().chain(&skipped).map(String::as_str))?;
    let included = carried
        .iter()
        .map(|label| commits.get(label))
        .collect::<Result<HashSet<String>>>()?;
    let previous_sha = previous.and_then(|previous| previous["sha"].as_str());
    for label in &skipped {
        let linked = commits.get(label)?;
        if included.contains(&linked) {
            continue;
        }
        let earlier = match previous_sha {
            Some(previous) => repo.ancestor(&linked, previous)?,
            None => false,
        };
        if !earlier {
            return Err(refused(format!(
                "changelog omits change {label} from an earlier candidate; carry it into \
                 {version}"
            )));
        }
    }
    Ok(())
}

/// The next version after the latest stable publication, raised by `bump`, or the
/// declared first version when nothing is published yet; with whether its tag is taken.
pub fn next_version(
    repo: &Repo,
    publisher: &Publisher,
    release: &Release,
    first_version: Option<&str>,
    bump: Bump,
) -> Result<Next> {
    let refs = if release.publisher == Kind::Directory {
        repo.local_tags()?
    } else {
        repo.remote_refs(&release.remote)?
    };
    let records = records(repo, publisher)?;
    let stable: Vec<(Version, Published)> = records
        .iter()
        .filter(|(number, _)| !number.is_prerelease())
        .cloned()
        .collect();
    let core = match latest(&stable)? {
        Some(published) => {
            let mut core = Version::parse(published.tag_name.strip_prefix('v').unwrap_or_default())
                .map_err(refused)?
                .core;
            let index = bump.index();
            core[index] = core[index]
                .checked_add(1)
                .ok_or_else(|| refused("the next version does not fit in a version number"))?;
            for slot in &mut core[index + 1..] {
                *slot = 0;
            }
            core
        }
        None => first(first_version)?.core,
    };
    let head = repo.git(&["rev-parse", "HEAD"])?;
    let previous = latest(&validated(repo, &refs, &head, &records, None)?)?;
    let version = Version {
        core,
        prerelease: Vec::new(),
        build: Vec::new(),
    }
    .to_string();
    let tag = format!("v{version}");
    let name = format!("refs/tags/{tag}");
    let occupied = refs.contains_key(&name) || repo.local_tags()?.contains_key(&name);
    Ok(Next {
        version,
        tag,
        previous,
        bump,
        occupied,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(tag: &str, id: Value, prerelease: bool) -> Published {
        Published {
            id,
            tag_name: tag.to_owned(),
            draft: false,
            prerelease,
            record: Value::Null,
        }
    }

    /// A receipt of `root` that records `tag` published as release `id` at `destination`.
    fn receipt(root: &Path, destination: &str, tag: &str, id: Value) -> Value {
        let plan = json!({
            "root": root.to_string_lossy(),
            "tag": tag,
            "repository_id": destination,
            "previous": null,
        });
        json!({
            "plan_sha256": canonical::fingerprint(&plan),
            "plan": plan,
            "publication": "published",
            "release_id": id,
        })
    }

    /// Where the receipts of these tests are said to be.
    const PATH: &str = "releases/v1.0.0/state.json";

    fn root() -> std::path::PathBuf {
        storage::root_spelling(Path::new("project")).expect("absolute")
    }

    /// Commit an empty change named `subject` in `repo` and return the commit.
    fn commit(repo: &Repo, subject: &str) -> String {
        repo.git(&[
            "-c",
            "user.name=Example",
            "-c",
            "user.email=dev@example.invalid",
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            subject,
        ])
        .expect("commit");
        repo.git(&["rev-parse", "HEAD"]).expect("commit")
    }

    #[test]
    fn a_change_of_a_skipped_candidate_must_be_in_the_current_entry() {
        let directory = tempfile::tempdir().expect("directory");
        let cancel = crate::process::Cancel::new();
        let repo = Repo::new(
            dunce::canonicalize(directory.path()).expect("canonical"),
            &cancel,
        );
        repo.git(&["init", "-q"]).expect("init");
        let released = commit(&repo, "feat: already released");
        let change = commit(&repo, "fix: change of the skipped candidate");
        let previous = json!({"tag": "v0.9.0", "sha": released});
        let entry = |version: &str, commit: &str| {
            format!(
                "## [{version}]\n\n- Change ([{0}](https://github.com/example/project/commit/{commit})).\n",
                &commit[..8]
            )
        };
        let check = |changelog: &str, notes: &str| {
            check_carried_changes(&repo, changelog, notes, "1.0.0", Some(&previous))
        };

        let skipped = entry("0.9.1", &change);
        let refusal = check(&skipped, "## [1.0.0]\n").expect_err("a dropped change");
        assert_eq!(
            refusal.to_string(),
            format!(
                "changelog omits change {} from an earlier candidate; carry it into 1.0.0",
                &change[..8]
            )
        );
        check(&skipped, &entry("1.0.0", &change)).expect("carried");
        // What the previous publication already holds is not asked for again: by its
        // commit under a skipped version, or by standing under a published one.
        check(&entry("0.9.1", &released), "## [1.0.0]\n").expect("already released");
        check(&entry("0.9.0", &change), "## [1.0.0]\n").expect("a published entry");
    }

    #[test]
    fn a_receipt_whose_publication_is_still_shown_is_accepted() {
        let root = root();
        let state = receipt(&root, "here", "v1.0.0", json!("a"));
        let shown = [release("v1.0.0", json!("a"), false)];
        assert_eq!(
            check_recorded(&state, &root, Path::new(PATH), &json!("here"), &shown),
            Ok(None)
        );
    }

    #[test]
    fn a_receipt_of_another_destination_is_ignored() {
        let root = root();
        let state = receipt(&root, "elsewhere", "v1.0.0", json!("a"));
        assert_eq!(
            check_recorded(&state, &root, Path::new(PATH), &json!("here"), &[]),
            Ok(None)
        );
    }

    #[test]
    fn a_recorded_publication_that_disappeared_or_changed_is_refused() {
        let root = root();
        let state = receipt(&root, "here", "v1.0.0", json!("a"));
        let changed = [release("v1.0.0", json!("b"), false)];
        for shown in [&[][..], &changed] {
            let error = check_recorded(&state, &root, Path::new(PATH), &json!("here"), shown)
                .expect_err("gone");
            assert!(
                error
                    .to_string()
                    .contains("disappeared or changed identity"),
                "{error}"
            );
        }
        let preview = [release("v1.0.0", json!("a"), true)];
        let error = check_recorded(&state, &root, Path::new(PATH), &json!("here"), &preview)
            .expect_err("preview");
        assert!(
            error.to_string().contains("changed prerelease status"),
            "{error}"
        );
    }

    #[test]
    fn a_receipt_of_a_checkout_that_is_gone_counts_only_for_the_same_destination() {
        let root = root();
        let scratch = tempfile::tempdir().expect("scratch");
        let old = scratch.path().join("before-the-rename");
        let state = receipt(&old, "here", "v1.0.0", json!("a"));
        let judge = |destination: &str, shown: &[Published]| {
            check_recorded(&state, &root, Path::new(PATH), &json!(destination), shown)
                .map(|moved| moved.map(str::to_owned))
                .map_err(|error| error.to_string())
        };
        let shown = [release("v1.0.0", json!("a"), false)];
        let gone = old.to_string_lossy().into_owned();
        assert_eq!(judge("here", &shown), Ok(Some(gone.clone())));
        // Its publication is still checked, and another destination is not this checkout's.
        let error = judge("here", &[]).expect_err("the release disappeared");
        assert!(error.contains("disappeared or changed identity"), "{error}");
        let error = judge("elsewhere", &shown).expect_err("another destination");
        assert!(
            error.contains(&gone) && error.contains("another publication repository"),
            "{error}"
        );
        // With the recorded folder there, this checkout is a copy beside it.
        std::fs::create_dir(&old).expect("the old checkout");
        let error = judge("here", &shown).expect_err("a copy");
        assert!(error.contains("and this checkout is"), "{error}");
    }

    #[test]
    fn a_receipt_of_another_checkout_or_with_a_changed_plan_is_refused_by_name() {
        let root = root();
        let elsewhere = tempfile::tempdir().expect("another checkout");
        let other = dunce::canonicalize(elsewhere.path()).expect("absolute");
        let foreign = receipt(&other, "here", "v1.0.0", json!("a"));
        let mut rootless = foreign.clone();
        rootless["plan"]["root"] = Value::Null;
        let mut edited = receipt(&root, "here", "v1.0.0", json!("a"));
        edited["plan"]["tag"] = "v1.0.1".into();
        let mut nameless = receipt(&root, "here", "v1.0.0", json!("a"));
        nameless
            .as_object_mut()
            .expect("a receipt")
            .remove("release_id");
        let (here, elsewhere) = (root.display(), other.display());
        for (state, problem) in [
            (
                foreign,
                format!("it records the checkout {elsewhere}, and this checkout is {here}"),
            ),
            (
                rootless,
                format!("it records no checkout, and this checkout is {here}"),
            ),
            (
                edited,
                "its plan differs from its recorded fingerprint".to_owned(),
            ),
            (
                nameless,
                "it does not name its published release".to_owned(),
            ),
        ] {
            let error = check_recorded(&state, &root, Path::new(PATH), &json!("here"), &[])
                .expect_err("refused");
            assert_eq!(
                error.to_string(),
                format!(
                    "invalid local publication receipt {PATH}: {problem}; reconcile it explicitly"
                )
            );
        }
    }

    #[cfg(windows)]
    #[test]
    fn a_stored_root_with_a_lower_case_drive_is_the_same_checkout() {
        let root = root();
        let spelled = root.to_string_lossy();
        let lower = format!("{}{}", spelled[..1].to_ascii_lowercase(), &spelled[1..]);
        assert!(same_root(&json!(lower), &root));
        assert!(same_root(&json!(lower.replace('\\', "/")), &root));
        assert!(!same_root(&json!(format!("{lower}x")), &root));
    }

    #[test]
    fn the_latest_is_the_one_of_highest_precedence_and_must_be_alone() {
        let parse = |text: &str| Version::parse(text).expect(text);
        assert_eq!(latest::<u8>(&[]), Ok(None));
        let candidates = [
            (parse("1.3.9"), 1),
            (parse("1.10.0"), 2),
            (parse("1.4.2"), 3),
        ];
        assert_eq!(latest(&candidates), Ok(Some(2)));
        let tied = [(parse("1.0.0+a"), 1), (parse("1.0.0+b"), 2)];
        assert!(latest(&tied).is_err());
    }
}

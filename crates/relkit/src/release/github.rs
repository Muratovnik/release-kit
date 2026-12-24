//! The `github` publisher, through the GitHub CLI exactly as the reference calls it
//! (`release/backend.py`, `GitHub`): the repository's identity, its releases and a
//! release by tag or by id; the draft, its uploads and its publication; the assets and
//! their download; the statement GitHub signs about an immutable release. `gh` holds
//! the credential; relkit never sees it.

use std::path::Path;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::repo::{Logged, Ran, Repo, TIMEOUT, append_to, exited, without_url_credentials};
use super::semver::Version;
use super::{Error, Published, Result, refused};
use crate::output;
use crate::text::pystr;

const MIN_TRANSFER_TIME: Duration = Duration::from_secs(600);
const TRANSFER_BYTES_PER_SECOND: u64 = 32 * 1024;
const GITHUB_ASSET_SIZE_LIMIT: u64 = 2 * 1024 * 1024 * 1024;

fn transfer_timeout(size: u64) -> Duration {
    let seconds = size
        .min(GITHUB_ASSET_SIZE_LIMIT)
        .div_ceil(TRANSFER_BYTES_PER_SECOND);
    MIN_TRANSFER_TIME.max(TIMEOUT + Duration::from_secs(seconds))
}

/// `release.repository` on github.com, read through `gh api`.
#[derive(Clone)]
pub struct GitHub<'a> {
    pub repo: &'a Repo<'a>,
    pub repository: String,
    pub(super) poll_deadline: Option<Instant>,
    /// How long one read or write outside a poll may take.
    pub(super) timeout: Duration,
}

impl<'a> GitHub<'a> {
    pub fn new(repo: &'a Repo<'a>, repository: String) -> Self {
        Self {
            repo,
            repository,
            poll_deadline: None,
            timeout: TIMEOUT,
        }
    }

    /// `GET repos/OWNER/REPO<suffix>`, every page when `pages`; `None` for a 404 when the
    /// resource is `optional`.
    fn api(&self, suffix: &str, optional: bool, pages: bool) -> Result<Option<Value>> {
        self.request("GET", suffix, None, optional, pages)
    }

    /// `method repos/OWNER/REPO<suffix>`, with the JSON body in the file `payload`, which
    /// keeps the body out of the command line.
    fn request(
        &self,
        method: &str,
        suffix: &str,
        payload: Option<&Path>,
        optional: bool,
        pages: bool,
    ) -> Result<Option<Value>> {
        let path = format!("repos/{}{suffix}", self.repository);
        let input = payload.map(|payload| payload.to_string_lossy().into_owned());
        let mut arguments = vec![
            "api",
            "--hostname",
            "github.com",
            "--method",
            method,
            path.as_str(),
        ];
        if let Some(input) = &input {
            arguments.extend(["--input", input.as_str()]);
        }
        if pages {
            arguments.extend(["--paginate", "--slurp"]);
        }
        let run = |timeout| self.repo.run("gh", &arguments, timeout);
        let ran = match (method, self.poll_deadline) {
            ("GET", Some(deadline)) => poll_ci(deadline, run, |delay| {
                super::actions::pause(self.repo, delay)
            })?,
            _ => run(self.timeout)?,
        };
        if ran.code != 0 {
            // gh writes the API's error body to standard output.
            if optional && body_status(&ran) == Some(404) {
                return Ok(None);
            }
            return Err(refused(format!("gh {}", exited(ran.code))));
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

    /// The object the remote tag `tag` names, if the tag exists.
    fn tag_object(&self, tag: &str) -> Result<Option<String>> {
        let reference = self.api(&format!("/git/ref/tags/{}", quote(tag)), true, false)?;
        Ok(reference
            .as_ref()
            .and_then(|reference| reference.pointer("/object/sha"))
            .and_then(Value::as_str)
            .map(str::to_owned))
    }

    /// Create the draft of `tag` at `sha` titled `title`, its body the file `notes`, and
    /// return it as the server answers, which names what it created. The API creates a
    /// missing tag from the commit, so the remote tag must first be the object `tag_oid`
    /// this run pushed: that a tag exists would not prove it is the same one.
    pub fn create_draft(
        &self,
        tag: &str,
        sha: &str,
        title: &str,
        notes: &Path,
        tag_oid: &str,
    ) -> Result<Published> {
        let observed = self.tag_object(tag)?;
        if observed.as_deref() != Some(tag_oid) {
            return Err(refused(format!(
                "{tag} resolves to {}, not to {tag_oid} pushed by this run; refusing to create \
                 a release that would define the tag instead",
                observed.as_deref().unwrap_or("nothing")
            )));
        }
        let body = std::fs::read_to_string(notes)
            .map_err(|error| refused(format!("{}: {error}", notes.display())))?;
        let prerelease = Version::parse(tag.strip_prefix('v').unwrap_or(tag))
            .map_err(refused)?
            .is_prerelease();
        let mut name = notes.file_name().unwrap_or_default().to_os_string();
        name.push(".request.json");
        let request = notes.with_file_name(name);
        let fields = json!({
            "tag_name": tag,
            "target_commitish": sha,
            "name": title,
            "body": body,
            "draft": true,
            "prerelease": prerelease,
        });
        std::fs::write(&request, output::dumps(&fields))
            .map_err(|error| refused(format!("{}: {error}", request.display())))?;
        let created = self.request("POST", "/releases", Some(&request), false, false);
        let _ = std::fs::remove_file(&request);
        published(created?.unwrap_or_default())
    }

    /// Run `gh` with `arguments` for at most `timeout`, refused unless it succeeds.
    fn call(&self, arguments: &[&str], timeout: Duration) -> Result<Ran> {
        self.call_logged(arguments, timeout, Logged::Output)
    }

    /// [`GitHub::call`], the release log keeping of it what `logged` says.
    fn call_logged(&self, arguments: &[&str], timeout: Duration, logged: Logged) -> Result<Ran> {
        let ran = self.repo.run_logged("gh", arguments, timeout, logged)?;
        if ran.code != 0 {
            return Err(refused(format!("gh {}", exited(ran.code))));
        }
        Ok(ran)
    }

    /// Replace the body of the published release `identifier` with `body` and return the
    /// release as GitHub answers. GitHub lets the body of an immutable release change;
    /// its tag and files stay. The body travels in the request file
    /// `notes.request.json` under `directory`, never on the command line, and the file
    /// is removed whether the request succeeds or not.
    pub fn edit_notes(&self, identifier: u64, body: &str, directory: &Path) -> Result<Value> {
        let request = directory.join("notes.request.json");
        std::fs::write(&request, output::dumps(&json!({"body": body})))
            .map_err(|error| refused(format!("{}: {error}", request.display())))?;
        let edited = self.request(
            "PATCH",
            &format!("/releases/{identifier}"),
            Some(&request),
            false,
            false,
        );
        let _ = std::fs::remove_file(&request);
        Ok(edited?.unwrap_or_default())
    }

    /// Record the deadline before waiting, without logging paths or credentials.
    fn transfer_budget(&self, operation: &str, size: u64) -> Duration {
        let timeout = transfer_timeout(size);
        if let Some(log) = self.repo.log() {
            let seconds = timeout.as_secs();
            let line = format!("[gh {operation} size={size} timeout={seconds}s]\n");
            let _ = append_to(&log, line.as_bytes(), true);
        }
        timeout
    }

    /// Upload the file `path` to the draft of `tag`. Never with `--clobber`: a resumed
    /// upload reconciles what the draft already has first.
    pub fn upload(&self, tag: &str, path: &Path) -> Result<()> {
        let size = path
            .metadata()
            .map_err(|error| refused(format!("{}: {error}", path.display())))?
            .len();
        let path = path.to_string_lossy();
        let arguments = ["release", "upload", tag, &path, "--repo", &self.repository];
        self.call(&arguments, self.transfer_budget("upload", size))
            .map(drop)
    }

    /// Publish the draft of `tag`, titled with the tag alone.
    pub fn publish(&self, tag: &str) -> Result<()> {
        let arguments = [
            "release",
            "edit",
            tag,
            "--repo",
            &self.repository,
            "--draft=false",
            "--title",
            tag,
        ];
        self.call(&arguments, TIMEOUT).map(drop)
    }

    /// Every asset of the release `identifier`, as the API lists them.
    pub fn assets(&self, identifier: &Value) -> Result<Vec<Value>> {
        let identifier = identifier
            .as_u64()
            .ok_or_else(|| refused("malformed saved release id"))?;
        let suffix = format!("/releases/{identifier}/assets?per_page=100");
        let Value::Array(pages) = self.api(&suffix, false, true)?.unwrap_or_default() else {
            return Err(refused("gh returned no list of asset pages"));
        };
        let mut assets = Vec::new();
        for page in pages {
            let Value::Array(items) = page else {
                return Err(refused("gh returned an asset page that is not a list"));
            };
            assets.extend(items);
        }
        Ok(assets)
    }

    /// Download `asset` to `destination`, which must not exist yet. The
    /// file is written only once the whole download arrived.
    pub fn download(&self, asset: &Value, destination: &Path) -> Result<()> {
        let identifier = asset["id"]
            .as_u64()
            .ok_or_else(|| refused("release asset lacks uploaded identity"))?;
        let size = asset["size"]
            .as_u64()
            .ok_or_else(|| refused("release asset lacks uploaded size"))?;
        let path = format!("repos/{}/releases/assets/{identifier}", self.repository);
        let arguments = [
            "api",
            "--hostname",
            "github.com",
            "--method",
            "GET",
            &path,
            "-H",
            "Accept: application/octet-stream",
        ];
        // The log takes the download's exit, not the file's bytes.
        let timeout = self.transfer_budget("download", size);
        let ran = self.call_logged(&arguments, timeout, Logged::ExitOnly)?;
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(destination)
            .and_then(|mut file| std::io::Write::write_all(&mut file, &ran.stdout))
            .map_err(|error| refused(format!("{}: {error}", destination.display())))
    }

    /// The statement GitHub signs about the immutable release of `tag` and its exact
    /// assets, as `gh` verified it: a signed claim to hold the plan against, where every
    /// other answer of the API is unsigned.
    pub fn release_attestation(&self, tag: &str) -> Result<Value> {
        let arguments = [
            "release",
            "verify",
            tag,
            "--repo",
            &self.repository,
            "--format",
            "json",
        ];
        let ran = self.repo.run("gh", &arguments, TIMEOUT)?;
        if ran.code != 0 {
            let stream = if ran.stderr.is_empty() {
                &ran.stdout
            } else {
                &ran.stderr
            };
            // Masked before it is cut, so no cut can leave a token without its URL.
            let detail = String::from_utf8_lossy(&without_url_credentials(stream)).into_owned();
            return Err(refused(format!(
                "GitHub's signed release attestation for {tag} could not be verified: {}",
                last_characters(pystr::strip(&detail), 500)
            )));
        }
        let payload: Value = serde_json::from_slice(&ran.stdout)
            .map_err(|_| refused("gh returned invalid release attestation JSON"))?;
        match payload.pointer("/verificationResult/statement") {
            Some(statement @ Value::Object(_)) => Ok(statement.clone()),
            _ => Err(refused(
                "verified release attestation carries no in-toto statement",
            )),
        }
    }

    /// Publish the draft `identifier`, addressed by its id rather than by its tag; the
    /// request file goes in `directory`, and its title stays the one it has.
    pub fn publish_draft(&self, identifier: u64, directory: &Path) -> Result<()> {
        let request = directory.join("publish.request.json");
        std::fs::write(&request, output::dumps(&json!({"draft": false})))
            .map_err(|error| refused(format!("{}: {error}", request.display())))?;
        let suffix = format!("/releases/{identifier}");
        let published = self.request("PATCH", &suffix, Some(&request), false, false);
        let _ = std::fs::remove_file(&request);
        published.map(drop)
    }

    /// The Actions run `identifier`, as the API describes it.
    pub fn run(&self, identifier: u64) -> Result<Value> {
        Ok(self
            .api(&format!("/actions/runs/{identifier}"), false, false)?
            .unwrap_or_default())
    }

    /// The runs of the workflow `workflow` that a push of the commit `sha` started,
    /// refused when GitHub's filtered result limit makes the list incomplete.
    pub fn runs(&self, workflow: &Value, sha: &str) -> Result<Vec<Value>> {
        let workflow = super::shown(workflow);
        let suffix =
            format!("/actions/workflows/{workflow}/runs?event=push&head_sha={sha}&per_page=100");
        let pages = self.pages(&suffix)?;
        if pages.iter().any(|page| {
            page["total_count"]
                .as_u64()
                .is_some_and(|total| total >= 1000)
        }) {
            return Err(refused(
                "CI query reached GitHub's filtered result limit; selection is ambiguous",
            ));
        }
        Ok(listed(&pages, "workflow_runs"))
    }

    /// The runs of every workflow that a push of the commit `sha` started, whatever the
    /// branch.
    pub fn commit_runs(&self, sha: &str) -> Result<Vec<Value>> {
        let suffix = format!("/actions/runs?event=push&head_sha={sha}&per_page=100");
        Ok(listed(&self.pages(&suffix)?, "workflow_runs"))
    }

    /// The newest hundred runs of every workflow, newest first; none when the repository is
    /// not there for this credential.
    pub fn recent_runs(&self) -> Result<Vec<Value>> {
        let page = self.api("/actions/runs?per_page=100", true, false)?;
        Ok(listed(page.as_slice(), "workflow_runs"))
    }

    /// The jobs of the attempt `attempt` of the run whose id is `run`.
    pub fn jobs(&self, run: &Value, attempt: &Value) -> Result<Vec<Value>> {
        let suffix = format!(
            "/actions/runs/{}/attempts/{}/jobs?per_page=100",
            super::shown(run),
            super::shown(attempt)
        );
        Ok(listed(&self.pages(&suffix)?, "jobs"))
    }

    /// Every page of the list at `suffix`.
    fn pages(&self, suffix: &str) -> Result<Vec<Value>> {
        match self.api(suffix, false, true)? {
            Some(Value::Array(pages)) => Ok(pages),
            _ => Err(refused("gh returned no list of pages")),
        }
    }

    /// Download the files of the artifact `name` of the run `run` into `directory`,
    /// taking at most `timeout`.
    pub fn download_artifact(
        &self,
        run: u64,
        name: &str,
        directory: &Path,
        timeout: Duration,
    ) -> Result<()> {
        let run = run.to_string();
        let directory = directory.to_string_lossy();
        let arguments = [
            "run",
            "download",
            &run,
            "--repo",
            &self.repository,
            "--name",
            name,
            "--dir",
            &directory,
        ];
        self.call(&arguments, timeout).map(drop)
    }

    /// Verify with `gh`'s own commands the immutable release of `tag` and that each file
    /// of `paths` is one of its assets; with `provenance`, also that the run it names
    /// signed each file's build provenance.
    pub fn signatures(
        &self,
        tag: &str,
        paths: &[std::path::PathBuf],
        provenance: Option<&Provenance>,
    ) -> Result<()> {
        let repository = format!("github.com/{}", self.repository);
        let release = [
            "release",
            "verify",
            tag,
            "--repo",
            &repository,
            "--format",
            "json",
        ];
        self.call(&release, TIMEOUT)?;
        for path in paths {
            let path = path.to_string_lossy();
            let asset = [
                "release",
                "verify-asset",
                tag,
                &path,
                "--repo",
                &repository,
                "--format",
                "json",
            ];
            self.call(&asset, TIMEOUT)?;
            let Some(provenance) = provenance else {
                continue;
            };
            let source = format!("refs/tags/{tag}");
            let signer = format!("{}/{}", self.repository, provenance.workflow);
            let attestation = [
                "attestation",
                "verify",
                &path,
                "--hostname",
                "github.com",
                "--repo",
                &self.repository,
                "--source-ref",
                &source,
                "--source-digest",
                provenance.sha,
                "--signer-workflow",
                &signer,
                "--signer-digest",
                provenance.sha,
                "--format",
                "json",
            ];
            let verified = self.call(&attestation, Duration::from_secs(600))?;
            let results: Value = serde_json::from_slice(&verified.stdout)
                .map_err(|_| refused("gh returned invalid attestation JSON"))?;
            if !provenance.signed(&self.repository, &results) {
                return Err(refused(
                    "verified artifact signature does not belong to the observed repository/CI \
                     attempt",
                ));
            }
        }
        Ok(())
    }
}

/// The build provenance a release's files must carry: signed by the run `ci` of the
/// workflow `workflow` at the commit `sha`, in the repository `repository_id`.
pub struct Provenance<'p> {
    pub sha: &'p str,
    pub workflow: &'p str,
    /// `{"id": …, "attempt": …}` of the tag's run that was observed.
    pub ci: &'p Value,
    pub repository_id: &'p Value,
}

impl Provenance<'_> {
    /// Whether one of the certificates `gh attestation verify` returned names this run's
    /// attempt, this repository and a push. Only the certificate counts: its extensions
    /// come from the issuer, while the predicate is whatever the workflow wrote.
    fn signed(&self, repository: &str, results: &Value) -> bool {
        let invocation = format!(
            "https://github.com/{repository}/actions/runs/{}/attempts/{}",
            super::shown(&self.ci["id"]),
            super::shown(&self.ci["attempt"])
        );
        let identifier = super::shown(self.repository_id);
        results.as_array().into_iter().flatten().any(|result| {
            let certificate = &result["verificationResult"]["signature"]["certificate"];
            certificate["runInvocationURI"] == invocation.as_str()
                && certificate["sourceRepositoryIdentifier"] == identifier.as_str()
                && certificate["buildTrigger"] == "push"
        })
    }
}

fn body_status(ran: &Ran) -> Option<u16> {
    serde_json::from_slice::<Value>(&ran.stdout)
        .ok()
        .and_then(|body| match &body["status"] {
            Value::Number(code) => u16::try_from(code.as_u64()?).ok(),
            Value::String(code) if code.len() == 3 => code.parse().ok(),
            _ => None,
        })
}

fn gateway_error(ran: &Ran) -> Option<u16> {
    if ran.code == 0 {
        return None;
    }
    let status = body_status(ran).or_else(|| {
        let stderr = String::from_utf8_lossy(&ran.stderr);
        let (_, status) = stderr.trim_end().rsplit_once("(HTTP ")?;
        status.strip_suffix(')')?.parse().ok()
    })?;
    matches!(status, 502..=504).then_some(status)
}

fn poll_ci(
    deadline: Instant,
    mut read: impl FnMut(Duration) -> Result<Ran>,
    mut pause: impl FnMut(Duration) -> Result<()>,
) -> Result<Ran> {
    // Keep the initial observation even with a zero wait. Only retries spend
    // the remaining polling budget. Repo logs every response before we retry.
    let mut ran = read(TIMEOUT)?;
    let Some(first) = gateway_error(&ran) else {
        return Ok(ran);
    };
    for delay in [Duration::from_secs(1), Duration::from_secs(2)] {
        if deadline.saturating_duration_since(Instant::now()) <= delay {
            break;
        }
        pause(delay)?;
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            break;
        }
        ran = read(remaining.min(TIMEOUT))?;
        if gateway_error(&ran).is_none() {
            return Ok(ran);
        }
    }
    Err(refused(format!(
        "gh {} (first CI read failed with HTTP {first})",
        exited(ran.code)
    )))
}

/// The items under `key` of every page of a list.
fn listed(pages: &[Value], key: &str) -> Vec<Value> {
    pages
        .iter()
        .flat_map(|page| page[key].as_array().cloned().unwrap_or_default())
        .collect()
}

/// The last `count` characters of `text`, as Python's `text[-count:]` takes them.
fn last_characters(text: &str, count: usize) -> &str {
    let start = text
        .char_indices()
        .rev()
        .nth(count - 1)
        .map_or(0, |(index, _)| index);
    &text[start..]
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

    fn response(code: i64, stdout: &str, stderr: &str) -> Ran {
        Ran {
            code,
            stdout: stdout.into(),
            stderr: stderr.into(),
        }
    }

    #[test]
    fn a_single_503_does_not_require_a_manual_resume_after_tag_push() {
        let deadline = Instant::now() + Duration::from_secs(30);
        let mut responses = [
            response(
                1,
                "",
                "gh: No server is currently available to service your request (HTTP 503)\n",
            ),
            response(0, "[]", ""),
        ]
        .into_iter();
        let mut timeouts = Vec::new();
        let result = poll_ci(
            deadline,
            |timeout| {
                timeouts.push(timeout);
                Ok(responses.next().expect("unexpected extra read"))
            },
            |_| Ok(()),
        )
        .expect("recovered");
        assert_eq!(result.stdout, b"[]");
        assert_eq!(timeouts.len(), 2);
        assert!(timeouts[1] <= Duration::from_secs(30));
    }

    #[test]
    fn persistent_gateway_errors_keep_the_first_status_and_stop_at_the_budget() {
        for (seconds, expected) in [(0, 1), (30, 3)] {
            let mut reads = 0;
            let mut delays = Vec::new();
            let result = poll_ci(
                Instant::now() + Duration::from_secs(seconds),
                |_| {
                    reads += 1;
                    Ok(match reads {
                        1 => response(1, r#"{"status":"503"}"#, ""),
                        2 => response(1, r#"{"status":502}"#, ""),
                        _ => response(1, "", "gh: Gateway Timeout (HTTP 504)"),
                    })
                },
                |delay| {
                    delays.push(delay.as_secs());
                    Ok(())
                },
            );
            assert!(matches!(result, Err(Error::Refused(message)) if message.contains("HTTP 503")));
            assert_eq!(reads, expected);
            assert_eq!(delays, [1, 2][..expected - 1]);
        }
    }

    #[test]
    fn other_ci_responses_do_not_retry() {
        for ran in [
            response(1, "", "gh: Forbidden (HTTP 403)"),
            response(1, "", "gh: transport failed"),
            response(0, "[]", "warning (HTTP 503)"),
        ] {
            assert_eq!(gateway_error(&ran), None);
        }
    }

    #[test]
    fn a_large_asset_has_time_to_transfer_at_the_minimum_rate() {
        assert_eq!(transfer_timeout(4_096), Duration::from_secs(600));
        assert_eq!(transfer_timeout(121_471_394), Duration::from_secs(3_828));
        assert_eq!(transfer_timeout(u64::MAX), Duration::from_secs(65_656));
    }

    #[test]
    fn a_tag_is_quoted_as_python_quotes_it() {
        assert_eq!(quote("v1.2.3-rc.1+b_~"), "v1.2.3-rc.1%2Bb_~");
        assert_eq!(quote("a/b \u{e9}"), "a%2Fb%20%C3%A9");
    }

    #[test]
    fn a_failure_is_shown_by_its_last_characters() {
        assert_eq!(last_characters("short", 500), "short");
        assert_eq!(last_characters("abcdef", 3), "def");
        assert_eq!(last_characters("\u{e9}\u{e9}\u{e9}", 2), "\u{e9}\u{e9}");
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

    fn certificate(invocation: &str, repository: &str, trigger: &str) -> Value {
        serde_json::json!({"verificationResult": {"signature": {"certificate": {
            "runInvocationURI": invocation,
            "sourceRepositoryIdentifier": repository,
            "buildTrigger": trigger,
        }}}})
    }

    #[test]
    fn provenance_holds_only_for_the_observed_attempt_repository_and_push() {
        let ci = serde_json::json!({"id": 15, "attempt": 2});
        let repository_id = serde_json::json!(4242);
        let provenance = Provenance {
            sha: "abc",
            workflow: ".github/workflows/release.yml",
            ci: &ci,
            repository_id: &repository_id,
        };
        let observed = "https://github.com/example/project/actions/runs/15/attempts/2";
        let signed =
            |results: Vec<Value>| provenance.signed("example/project", &Value::from(results));
        assert!(signed(vec![certificate(observed, "4242", "push")]));
        // One matching certificate among others is enough.
        assert!(signed(vec![
            certificate(
                "https://github.com/example/project/actions/runs/15/attempts/1",
                "4242",
                "push"
            ),
            certificate(observed, "4242", "push"),
        ]));
        for other in [
            certificate(
                "https://github.com/example/project/actions/runs/15/attempts/1",
                "4242",
                "push",
            ),
            certificate(
                "https://github.com/example/project/actions/runs/16/attempts/2",
                "4242",
                "push",
            ),
            certificate(
                "https://github.com/example/fork/actions/runs/15/attempts/2",
                "4242",
                "push",
            ),
            certificate(observed, "4243", "push"),
            certificate(observed, "4242", "workflow_dispatch"),
        ] {
            assert!(!signed(vec![other.clone()]), "{other}");
        }
        assert!(!signed(Vec::new()));
    }
}

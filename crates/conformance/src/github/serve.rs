//! The `gh` calls the stand-in answers, one operation each.
//!
//! | Operation | Call |
//! | --- | --- |
//! | `version` | `gh --version` |
//! | `repository` | `gh api repos/R` |
//! | `immutable-releases` | `gh api repos/R/immutable-releases` |
//! | `releases` | `gh api repos/R/releases[?per_page=N] [--paginate [--slurp]]`, drafts included unless `list_omits_drafts`, newest first |
//! | `release-by-tag` | `gh api repos/R/releases/tags/TAG`: a published release only |
//! | `release` | `gh api repos/R/releases/ID` |
//! | `assets` | `gh api repos/R/releases/ID/assets[?per_page=N] [--paginate [--slurp]]` |
//! | `asset-download` | `gh api repos/R/releases/assets/ID -H "Accept: application/octet-stream"` |
//! | `tag-ref` | `gh api repos/R/git/ref/tags/TAG`, read from `${remote}` |
//! | `create-draft` | `gh api --method POST repos/R/releases --input FILE`, with `"draft": true` |
//! | `publish` | `gh release edit TAG --draft=false [--title T]`, or `gh api --method PATCH repos/R/releases/ID --input FILE` with `"draft": false` |
//! | `edit-notes` | `gh api --method PATCH repos/R/releases/ID --input FILE` with a `body` and no `draft` |
//! | `upload` | `gh release upload TAG FILE...` |
//! | `verify` | `gh release verify TAG --format json`: GitHub's signed release statement |
//! | `verify-asset` | `gh release verify-asset TAG FILE --format json` |
//! | `workflow` | `gh api repos/R/actions/workflows/FILE`, by the workflow's file name |
//! | `workflow-runs` | `gh api repos/R/actions/workflows/ID/runs[?event=E&head_sha=SHA&per_page=N] [--paginate [--slurp]]` |
//! | `recent-runs` | `gh api repos/R/actions/runs[?per_page=N]`: the runs of every workflow, the highest id first |
//! | `commit-runs` | `gh api repos/R/actions/runs?head_sha=SHA[&event=E&per_page=N] [--paginate [--slurp]]`: the runs of every workflow on one commit |
//! | `run` | `gh api repos/R/actions/runs/ID` |
//! | `jobs` | `gh api repos/R/actions/runs/ID/attempts/N/jobs[?per_page=N] [--paginate [--slurp]]`: the jobs of the run's latest attempt; another attempt has none modelled (404) |
//! | `run-download` | `gh run download ID --repo R --name NAME --dir DIR`: the artifact's files into DIR |
//! | `attestation-verify` | `gh attestation verify FILE --source-ref refs/tags/TAG --source-digest SHA --signer-workflow R/PATH --signer-digest SHA --format json`: the provenance a run of the tag signed |
//!
//! `api` takes `--hostname github.com`, `--method`/`-X`, `--input`, `--paginate`,
//! `--slurp` and that one `Accept` header; `release`, `run` and `attestation` commands
//! take `--repo`/`-R` as `OWNER/REPO` or `github.com/OWNER/REPO`. A run of a tag's push
//! is invisible to every Actions call until the tag is in `${remote}`, as a release of
//! `on_tag_push` is; a run of a branch's push, until the branch is at its commit there. Any other call, option or field is unmodelled: refused, so the
//! suite fails the case.
//!
//! To model another call, add a variant to [`Op`], its name in [`Op::name`], its
//! parsing in [`parse`] and its answer in [`apply`]; a change it makes is named in
//! the journal's vocabulary so `[expect.github]` can list it.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};

use super::{
    Asset, Call, Effect, Paths, Release, Run, State, journal, load, remote_refs, remote_tags, save,
    visible,
};
use crate::sha256;
use crate::stand_in::{REFUSED_EXIT, record_refusal};

/// What the stand-in prints and exits with.
#[derive(Debug)]
pub struct Reply {
    pub stdout: Vec<u8>,
    pub stderr: String,
    pub code: u8,
}

/// One modelled operation and what it needs.
#[derive(Debug)]
enum Op {
    Version,
    Repository,
    ImmutableReleases,
    Releases {
        slurp: bool,
    },
    ReleaseByTag {
        tag: String,
    },
    Release {
        id: u64,
    },
    Assets {
        id: u64,
        slurp: bool,
    },
    AssetDownload {
        id: u64,
    },
    TagRef {
        tag: String,
    },
    CreateDraft {
        request: Map<String, Value>,
    },
    PatchRelease {
        id: u64,
        request: Map<String, Value>,
    },
    Edit {
        tag: String,
        title: Option<String>,
    },
    Upload {
        tag: String,
        files: Vec<PathBuf>,
    },
    Verify {
        tag: String,
    },
    VerifyAsset {
        tag: String,
        file: PathBuf,
    },
    Workflow {
        file: String,
    },
    WorkflowRuns {
        workflow: u64,
        event: Option<String>,
        head_sha: Option<String>,
        slurp: bool,
    },
    RecentRuns,
    CommitRuns {
        head_sha: String,
        event: Option<String>,
        slurp: bool,
    },
    Run {
        id: u64,
    },
    Jobs {
        id: u64,
        attempt: u32,
        slurp: bool,
    },
    RunDownload {
        id: u64,
        name: String,
        directory: PathBuf,
    },
    AttestationVerify {
        file: PathBuf,
        source_ref: String,
        source_digest: String,
        signer_workflow: String,
        signer_digest: String,
    },
}

impl Op {
    fn name(&self) -> &'static str {
        match self {
            Op::Version => "version",
            Op::Repository => "repository",
            Op::ImmutableReleases => "immutable-releases",
            Op::Releases { .. } => "releases",
            Op::ReleaseByTag { .. } => "release-by-tag",
            Op::Release { .. } => "release",
            Op::Assets { .. } => "assets",
            Op::AssetDownload { .. } => "asset-download",
            Op::TagRef { .. } => "tag-ref",
            Op::CreateDraft { .. } => "create-draft",
            Op::PatchRelease { request, .. } if request.contains_key("draft") => "publish",
            Op::PatchRelease { .. } => "edit-notes",
            Op::Edit { .. } => "publish",
            Op::Upload { .. } => "upload",
            Op::Verify { .. } => "verify",
            Op::VerifyAsset { .. } => "verify-asset",
            Op::Workflow { .. } => "workflow",
            Op::WorkflowRuns { .. } => "workflow-runs",
            Op::RecentRuns => "recent-runs",
            Op::CommitRuns { .. } => "commit-runs",
            Op::Run { .. } => "run",
            Op::Jobs { .. } => "jobs",
            Op::RunDownload { .. } => "run-download",
            Op::AttestationVerify { .. } => "attestation-verify",
        }
    }
}

/// A failed answer: what gh prints and the journal's outcome.
struct Failure {
    stdout: Vec<u8>,
    stderr: String,
    outcome: String,
}

/// An HTTP error as `gh api` reports it: the body on standard output, the status on
/// standard error, exit 1.
fn http(status: u16, message: &str) -> Failure {
    let body = json!({
        "message": message,
        "documentation_url": "https://docs.github.com/rest",
        "status": status.to_string(),
    });
    Failure {
        stdout: format!("{body}\n").into_bytes(),
        stderr: format!("gh: {message} (HTTP {status})\n"),
        outcome: format!("http-{status}"),
    }
}

/// An error of a `gh release` command, which prints only a message.
fn refused(message: &str) -> Failure {
    Failure {
        stdout: Vec::new(),
        stderr: format!("{message}\n"),
        outcome: "error".to_owned(),
    }
}

/// Answer one invocation of `gh` with `arguments` for the case in `scratch`.
pub fn serve(arguments: &[String], scratch: &Path) -> Reply {
    let paths = Paths::new(scratch);
    let state = match load(&paths) {
        Ok(Some(state)) => state,
        Ok(None) => {
            return refuse(
                scratch,
                &paths,
                arguments,
                "this case has no [fixture.github], so it does not configure GitHub",
            );
        }
        Err(problem) => return refuse(scratch, &paths, arguments, &problem),
    };
    let (op, repository) = match parse(arguments) {
        Ok(parsed) => parsed,
        Err(problem) => {
            return refuse(
                scratch,
                &paths,
                arguments,
                &format!("unmodelled call: {problem}"),
            );
        }
    };
    let name = op.name();
    let count = journal(&paths)
        .map(|calls| calls.iter().filter(|call| call.operation == name).count())
        .unwrap_or_default()
        + 1;
    let fault = state
        .faults
        .iter()
        .find(|fault| fault.call == name && fault.nth as usize == count)
        .cloned();
    let mut world = World {
        state,
        paths: &paths,
        remote: scratch.join("remote.git"),
        tags: None,
        reads_commit: matches!(op, Op::CommitRuns { .. }),
    };
    let fail_by_fault = |effect: &str| Failure {
        stdout: Vec::new(),
        stderr: format!("stand-in gh: the case's fault answers this {name} call: {effect}\n"),
        outcome: format!("fault-{effect}"),
    };
    let (answer, changes) = match fault.as_ref().map(|fault| fault.effect) {
        Some(Effect::Error) => {
            let mut failure = fail_by_fault("error");
            if let Some(stderr) = fault.as_ref().and_then(|fault| fault.stderr.as_ref()) {
                failure.stderr = format!("{stderr}\n");
            }
            (Err(failure), Vec::new())
        }
        Some(Effect::Timeout) => {
            let seconds = fault
                .as_ref()
                .and_then(|fault| fault.seconds)
                .unwrap_or(600);
            // Recorded first: the command under test may stop the stand-in meanwhile.
            append(&paths, name, arguments, "fault-timeout", &[]);
            std::thread::sleep(std::time::Duration::from_secs(seconds));
            let failure = fail_by_fault("timeout");
            return Reply {
                stdout: failure.stdout,
                stderr: failure.stderr,
                code: 1,
            };
        }
        Some(Effect::Ignore) => {
            // The state is never saved, so the changes `apply` made are dropped.
            let answer = match repository.as_deref() {
                Some(repository) if !same_repository(repository, &world.state.repository) => {
                    Err(http(404, "Not Found"))
                }
                _ => apply(&op, &mut world, &mut Vec::new()),
            };
            return match answer {
                Ok(stdout) => {
                    append(&paths, name, arguments, "fault-ignore", &[]);
                    Reply {
                        stdout,
                        stderr: String::new(),
                        code: 0,
                    }
                }
                Err(failure) => {
                    append(&paths, name, arguments, &failure.outcome, &[]);
                    Reply {
                        stdout: failure.stdout,
                        stderr: failure.stderr,
                        code: 1,
                    }
                }
            };
        }
        Some(Effect::LoseResponse) | None => {
            let mut changes = Vec::new();
            let answer = match repository.as_deref() {
                Some(repository) if !same_repository(repository, &world.state.repository) => {
                    Err(http(404, "Not Found"))
                }
                _ => apply(&op, &mut world, &mut changes),
            };
            if !changes.is_empty()
                && let Err(problem) = save(&paths, &world.state)
            {
                return refuse(scratch, &paths, arguments, &problem);
            }
            match (fault, answer) {
                (Some(_), Ok(_)) => (Err(fail_by_fault("lose-response")), changes),
                (_, answer) => (answer, changes),
            }
        }
    };
    match answer {
        Ok(stdout) => {
            append(&paths, name, arguments, "ok", &changes);
            Reply {
                stdout,
                stderr: String::new(),
                code: 0,
            }
        }
        Err(failure) => {
            append(&paths, name, arguments, &failure.outcome, &changes);
            Reply {
                stdout: failure.stdout,
                stderr: failure.stderr,
                code: 1,
            }
        }
    }
}

fn refuse(scratch: &Path, paths: &Paths, arguments: &[String], reason: &str) -> Reply {
    let line = format!("stand-in gh: {reason}: {arguments:?}");
    record_refusal(scratch, &line);
    if paths.directory.is_dir() {
        append(paths, "unmodelled", arguments, "refused", &[]);
    }
    Reply {
        stdout: Vec::new(),
        stderr: format!("{line}\n"),
        code: REFUSED_EXIT,
    }
}

fn append(paths: &Paths, operation: &str, arguments: &[String], outcome: &str, changes: &[String]) {
    let call = Call {
        operation: operation.to_owned(),
        arguments: arguments.to_vec(),
        outcome: outcome.to_owned(),
        changes: changes.to_vec(),
    };
    if let (Ok(line), Ok(mut file)) = (
        serde_json::to_string(&call),
        std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(paths.journal()),
    ) {
        let _ = writeln!(file, "{line}");
    }
}

fn same_repository(named: &str, modelled: &str) -> bool {
    let named = named.strip_prefix("github.com/").unwrap_or(named);
    named.eq_ignore_ascii_case(modelled)
}

/// Options of one command line: valued options, switches and positional words.
struct Words {
    valued: BTreeMap<String, Vec<String>>,
    switches: BTreeSet<String>,
    positional: Vec<String>,
}

/// Split `arguments` by the options a command models; `--name=value` is accepted for a
/// valued option. An option it does not model is an error.
fn words(arguments: &[String], valued: &[&str], switches: &[&str]) -> Result<Words, String> {
    let mut found = Words {
        valued: BTreeMap::new(),
        switches: BTreeSet::new(),
        positional: Vec::new(),
    };
    let mut rest = arguments.iter();
    while let Some(argument) = rest.next() {
        if !argument.starts_with('-') || argument == "-" {
            found.positional.push(argument.clone());
            continue;
        }
        let (name, attached) = match argument.split_once('=') {
            Some((name, value)) if name.starts_with("--") => (name, Some(value.to_owned())),
            _ => (argument.as_str(), None),
        };
        if valued.contains(&name) {
            let value = match attached {
                Some(value) => value,
                None => rest
                    .next()
                    .cloned()
                    .ok_or_else(|| format!("{name} needs a value"))?,
            };
            found.valued.entry(name.to_owned()).or_default().push(value);
        } else if switches.contains(&name) && attached.is_none() {
            found.switches.insert(name.to_owned());
        } else {
            return Err(format!("the option {argument} is not modelled"));
        }
    }
    Ok(found)
}

impl Words {
    /// The one value of an option given under any of `names`.
    fn one(&self, names: &[&str]) -> Result<Option<String>, String> {
        let values: Vec<&String> = names
            .iter()
            .filter_map(|name| self.valued.get(*name))
            .flatten()
            .collect();
        match values.as_slice() {
            [] => Ok(None),
            [value] => Ok(Some((*value).clone())),
            _ => Err(format!("{} given more than once", names[0])),
        }
    }
}

/// The modelled operation of a command line, and the repository it names.
fn parse(arguments: &[String]) -> Result<(Op, Option<String>), String> {
    match arguments.first().map(String::as_str) {
        Some("--version") if arguments.len() == 1 => Ok((Op::Version, None)),
        Some("api") => parse_api(&arguments[1..]),
        Some("release") => parse_release(&arguments[1..]),
        Some("run") => parse_run(&arguments[1..]),
        Some("attestation") => parse_attestation(&arguments[1..]),
        _ => Err("not a modelled gh command".to_owned()),
    }
}

fn parse_run(arguments: &[String]) -> Result<(Op, Option<String>), String> {
    let Some(("download", rest)) = arguments.split_first().map(|(c, r)| (c.as_str(), r)) else {
        return Err("only run download is modelled".to_owned());
    };
    let found = words(rest, &["--repo", "-R", "--name", "-n", "--dir", "-D"], &[])?;
    let repository = found
        .one(&["--repo", "-R"])?
        .ok_or_else(|| "a run command names its repository with --repo".to_owned())?;
    let [id] = found.positional.as_slice() else {
        return Err("run download is modelled for one run identity".to_owned());
    };
    let name = found
        .one(&["--name", "-n"])?
        .ok_or_else(|| "run download is modelled for one artifact named with --name".to_owned())?;
    let directory = found
        .one(&["--dir", "-D"])?
        .ok_or_else(|| "run download is modelled with an explicit --dir".to_owned())?;
    let id = id
        .parse::<u64>()
        .map_err(|_| format!("{id:?} is not a run identity"))?;
    Ok((
        Op::RunDownload {
            id,
            name,
            directory: PathBuf::from(directory),
        },
        Some(repository),
    ))
}

fn parse_attestation(arguments: &[String]) -> Result<(Op, Option<String>), String> {
    let Some(rest) = arguments
        .split_first()
        .and_then(|(command, rest)| (command == "verify").then_some(rest))
    else {
        return Err("only attestation verify is modelled".to_owned());
    };
    let found = words(
        rest,
        &[
            "--hostname",
            "--repo",
            "-R",
            "--source-ref",
            "--source-digest",
            "--signer-workflow",
            "--signer-digest",
            "--format",
        ],
        &[],
    )?;
    if let Some(host) = found.one(&["--hostname"])?
        && host != "github.com"
    {
        return Err(format!("the host {host} is not github.com"));
    }
    if found.one(&["--format"])?.as_deref() != Some("json") {
        return Err("only --format json is modelled".to_owned());
    }
    let repository = found
        .one(&["--repo", "-R"])?
        .ok_or_else(|| "attestation verify names its repository with --repo".to_owned())?;
    let required = |names: &[&str]| -> Result<String, String> {
        found
            .one(names)?
            .ok_or_else(|| format!("attestation verify is modelled only with {}", names[0]))
    };
    let [file] = found.positional.as_slice() else {
        return Err("attestation verify needs exactly one file".to_owned());
    };
    Ok((
        Op::AttestationVerify {
            file: PathBuf::from(file),
            source_ref: required(&["--source-ref"])?,
            source_digest: required(&["--source-digest"])?,
            signer_workflow: required(&["--signer-workflow"])?,
            signer_digest: required(&["--signer-digest"])?,
        },
        Some(repository),
    ))
}

fn parse_api(arguments: &[String]) -> Result<(Op, Option<String>), String> {
    let found = words(
        arguments,
        &["--hostname", "--method", "-X", "--input", "-H", "--header"],
        &["--paginate", "--slurp"],
    )?;
    if let Some(host) = found.one(&["--hostname"])?
        && host != "github.com"
    {
        return Err(format!("the host {host} is not github.com"));
    }
    let [endpoint] = found.positional.as_slice() else {
        return Err("api needs exactly one endpoint".to_owned());
    };
    let input = found.one(&["--input"])?;
    let method = found
        .one(&["--method", "-X"])?
        .unwrap_or_else(|| if input.is_some() { "POST" } else { "GET" }.to_owned())
        .to_ascii_uppercase();
    let mut octet = false;
    for header in ["-H", "--header"]
        .iter()
        .filter_map(|name| found.valued.get(*name))
        .flatten()
    {
        match header.split_once(':') {
            Some((name, value))
                if name.trim().eq_ignore_ascii_case("accept")
                    && value.trim() == "application/octet-stream" =>
            {
                octet = true;
            }
            _ => return Err(format!("the header {header:?} is not modelled")),
        }
    }
    let paginate = found.switches.contains("--paginate");
    let slurp = found.switches.contains("--slurp");
    if slurp && !paginate {
        return Err("--slurp needs --paginate".to_owned());
    }
    let (path, query) = endpoint
        .trim_start_matches('/')
        .split_once('?')
        .unwrap_or((endpoint.trim_start_matches('/'), ""));
    // `per_page` is accepted everywhere; a listing of workflow runs also filters.
    let mut filters = BTreeMap::new();
    for pair in query.split('&').filter(|pair| !pair.is_empty()) {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        match key {
            "per_page" if value.parse::<u32>().is_ok() => {}
            "event" | "head_sha" if !value.is_empty() => {
                filters.insert(key, decode(value)?);
            }
            _ => return Err(format!("the query {pair:?} is not modelled")),
        }
    }
    let segments: Vec<String> = path.split('/').map(decode).collect::<Result<_, _>>()?;
    let [repos, owner, name, rest @ ..] = segments.as_slice() else {
        return Err(format!("the endpoint {endpoint} is not modelled"));
    };
    if repos != "repos" {
        return Err(format!("the endpoint {endpoint} is not modelled"));
    }
    let repository = Some(format!("{owner}/{name}"));
    let words: Vec<&str> = rest.iter().map(String::as_str).collect();
    let request = || -> Result<Map<String, Value>, String> {
        let file = input
            .as_deref()
            .ok_or_else(|| "this call needs --input".to_owned())?;
        let text = std::fs::read_to_string(file)
            .map_err(|error| format!("cannot read {file}: {error}"))?;
        match serde_json::from_str(&text) {
            Ok(Value::Object(fields)) => Ok(fields),
            _ => Err(format!("{file} is not a JSON object")),
        }
    };
    let id = |text: &str| {
        text.parse::<u64>()
            .map_err(|_| format!("{text:?} is not an identity"))
    };
    let op = match (method.as_str(), words.as_slice(), octet) {
        ("GET", [], false) => Op::Repository,
        ("GET", ["immutable-releases"], false) => Op::ImmutableReleases,
        ("GET", ["releases"], false) => Op::Releases { slurp },
        ("GET", ["releases", "tags", tag], false) => Op::ReleaseByTag {
            tag: (*tag).to_owned(),
        },
        ("GET", ["releases", "assets", asset], true) => Op::AssetDownload { id: id(asset)? },
        ("GET", ["releases", release], false) => Op::Release { id: id(release)? },
        ("GET", ["releases", release, "assets"], false) => Op::Assets {
            id: id(release)?,
            slurp,
        },
        ("GET", ["git", "ref", "tags", tag], false) => Op::TagRef {
            tag: (*tag).to_owned(),
        },
        ("GET", ["actions", "workflows", file], false) => Op::Workflow {
            file: (*file).to_owned(),
        },
        ("GET", ["actions", "workflows", workflow, "runs"], false) => Op::WorkflowRuns {
            workflow: id(workflow)?,
            event: filters.remove("event"),
            head_sha: filters.remove("head_sha"),
            slurp,
        },
        ("GET", ["actions", "runs"], false) => match filters.remove("head_sha") {
            Some(head_sha) => Op::CommitRuns {
                head_sha,
                event: filters.remove("event"),
                slurp,
            },
            None => Op::RecentRuns,
        },
        ("GET", ["actions", "runs", run], false) => Op::Run { id: id(run)? },
        ("GET", ["actions", "runs", run, "attempts", attempt, "jobs"], false) => Op::Jobs {
            id: id(run)?,
            attempt: attempt
                .parse::<u32>()
                .map_err(|_| format!("{attempt:?} is not an attempt"))?,
            slurp,
        },
        ("POST", ["releases"], false) => {
            let request = request()?;
            known_fields(
                &request,
                &[
                    "tag_name",
                    "target_commitish",
                    "name",
                    "body",
                    "draft",
                    "prerelease",
                ],
            )?;
            if request.get("draft") != Some(&Value::Bool(true)) {
                return Err("only a draft is created; publishing it is a separate call".into());
            }
            Op::CreateDraft { request }
        }
        ("PATCH", ["releases", release], false) => {
            let request = request()?;
            known_fields(&request, &["draft", "body", "name"])?;
            match request.get("draft") {
                None if request.contains_key("body") => {}
                Some(Value::Bool(false)) => {}
                _ => {
                    return Err(
                        "a release is edited to publish it (\"draft\": false) or to replace its body"
                            .into(),
                    );
                }
            }
            Op::PatchRelease {
                id: id(release)?,
                request,
            }
        }
        _ => return Err(format!("{method} {endpoint} is not modelled")),
    };
    if let Some(key) = filters.keys().next() {
        return Err(format!("the query {key:?} of {endpoint} is not modelled"));
    }
    Ok((op, repository))
}

fn known_fields(request: &Map<String, Value>, known: &[&str]) -> Result<(), String> {
    match request.keys().find(|key| !known.contains(&key.as_str())) {
        Some(key) => Err(format!("the request field {key:?} is not modelled")),
        None => Ok(()),
    }
}

fn parse_release(arguments: &[String]) -> Result<(Op, Option<String>), String> {
    let Some((command, rest)) = arguments.split_first() else {
        return Err("release needs a command".to_owned());
    };
    let (valued, switches): (&[&str], &[&str]) = match command.as_str() {
        "upload" => (&["--repo", "-R"], &[]),
        "edit" => (&["--repo", "-R", "--title", "-t", "--draft"], &[]),
        "verify" => (&["--repo", "-R", "--format"], &[]),
        "verify-asset" => (&["--repo", "-R", "--format"], &[]),
        _ => return Err(format!("release {command} is not modelled")),
    };
    let found = words(rest, valued, switches)?;
    let repository = found
        .one(&["--repo", "-R"])?
        .ok_or_else(|| "a release command names its repository with --repo".to_owned())?;
    if matches!(command.as_str(), "verify" | "verify-asset")
        && found.one(&["--format"])?.as_deref() != Some("json")
    {
        return Err("only --format json is modelled".to_owned());
    }
    let op = match (command.as_str(), found.positional.as_slice()) {
        ("upload", [tag, files @ ..]) if !files.is_empty() => {
            if files.iter().any(|file| file.contains('#')) {
                return Err("an asset label (FILE#LABEL) is not modelled".to_owned());
            }
            Op::Upload {
                tag: tag.clone(),
                files: files.iter().map(PathBuf::from).collect(),
            }
        }
        ("edit", [tag]) => {
            if found.one(&["--draft"])?.as_deref() != Some("false") {
                return Err("release edit is modelled only to publish (--draft=false)".to_owned());
            }
            Op::Edit {
                tag: tag.clone(),
                title: found.one(&["--title", "-t"])?,
            }
        }
        ("verify", [tag]) => Op::Verify { tag: tag.clone() },
        ("verify-asset", [tag, file]) => Op::VerifyAsset {
            tag: tag.clone(),
            file: PathBuf::from(file),
        },
        _ => {
            return Err(format!(
                "release {command} with these words is not modelled"
            ));
        }
    };
    Ok((op, Some(repository)))
}

/// Percent-decode one path segment.
fn decode(segment: &str) -> Result<String, String> {
    let bytes = segment.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            let digits = segment
                .get(index + 1..index + 3)
                .and_then(|digits| u8::from_str_radix(digits, 16).ok())
                .ok_or_else(|| format!("{segment:?} has a malformed escape"))?;
            decoded.push(digits);
            index += 3;
        } else {
            decoded.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8(decoded).map_err(|_| format!("{segment:?} is not UTF-8"))
}

/// `run` and its jobs before they ended.
fn in_progress(mut run: Run) -> Run {
    for (status, conclusion) in run
        .jobs
        .iter_mut()
        .map(|job| (&mut job.status, &mut job.conclusion))
        .chain([(&mut run.status, &mut run.conclusion)])
    {
        *status = "in_progress".to_owned();
        conclusion.clear();
    }
    run
}

/// The state of one call and what it reads lazily.
struct World<'a> {
    state: State,
    paths: &'a Paths,
    remote: PathBuf,
    /// Tag name to (object, object type) in `${remote}`.
    tags: Option<BTreeMap<String, (String, String)>>,
    /// Whether the call answered is itself a reading of a commit's runs.
    reads_commit: bool,
}

impl World<'_> {
    fn tags(&mut self) -> &BTreeMap<String, (String, String)> {
        let remote = self.remote.clone();
        self.tags.get_or_insert_with(|| remote_tags(&remote))
    }

    fn tag_names(&mut self) -> BTreeMap<String, String> {
        self.tags()
            .iter()
            .map(|(name, (object, _))| (name.clone(), object.clone()))
            .collect()
    }

    /// The visible releases, oldest first.
    fn visible(&mut self) -> Vec<usize> {
        let tags = self.tag_names();
        (0..self.state.releases.len())
            .filter(|&index| visible(&self.state.releases[index], &tags))
            .collect()
    }

    /// The visible runs: a run of a tag's push once the tag is in `${remote}`, one of a
    /// branch's push once the branch is at its commit there.
    fn runs(&mut self) -> Vec<Run> {
        let tags = self.tag_names();
        let reads_heads = |run: &Run| run.branch.is_some() || run.in_progress_until.is_some();
        let heads = if self.state.runs.iter().any(reads_heads) {
            remote_refs(&self.remote, "refs/heads")
        } else {
            BTreeMap::new()
        };
        self.state
            .runs
            .iter()
            .filter(|run| run.tag.as_ref().is_none_or(|tag| tags.contains_key(tag)))
            .filter(|run| {
                run.branch.as_ref().is_none_or(|branch| {
                    heads.get(branch).is_some_and(|(at, _)| *at == run.head_sha)
                })
            })
            .cloned()
            .map(|run| {
                let until = run.in_progress_until.as_ref();
                let going = until.is_some_and(|branch| !heads.contains_key(branch));
                if going || self.read_too_early(&run) {
                    in_progress(run)
                } else {
                    run
                }
            })
            .collect()
    }

    /// Whether the readings of the commit's runs so far still find `run` in progress. The
    /// call being answered is not in the journal yet.
    fn read_too_early(&self, run: &Run) -> bool {
        if run.in_progress_for == 0 {
            return false;
        }
        let read = journal(self.paths)
            .map(|calls| {
                calls
                    .iter()
                    .filter(|call| call.operation == "commit-runs")
                    .count()
            })
            .unwrap_or_default();
        read + usize::from(self.reads_commit) <= run.in_progress_for
    }

    fn workflow_id(&self, path: &str) -> Option<u64> {
        self.state
            .workflows
            .iter()
            .find(|workflow| workflow.path == path)
            .map(|workflow| workflow.id)
    }

    /// A run as the REST API answers with it.
    fn run_json(&self, run: &Run) -> Value {
        json!({
            "id": run.id,
            "workflow_id": self.workflow_id(&run.path),
            "event": run.event,
            "head_branch": run.head_branch,
            "head_sha": run.head_sha,
            "path": run.path,
            "status": run.status,
            "conclusion": run.conclusion,
            "run_attempt": run.run_attempt,
            // A run of a tag is created by its push, so it is never older than the
            // push that made it visible; a case needs no clock.
            "created_at": if run.tag.is_some() { now() } else { "2026-01-01T00:00:00Z".to_owned() },
            "repository": {
                "id": self.state.repository_id,
                "full_name": self.state.repository,
                "private": self.state.private,
            },
        })
    }

    fn by_tag(&mut self, tag: &str) -> Option<usize> {
        self.visible()
            .into_iter()
            .find(|&index| self.state.releases[index].tag_name == tag)
    }

    fn by_id(&mut self, id: u64) -> Option<usize> {
        self.visible()
            .into_iter()
            .find(|&index| self.state.releases[index].id == id)
    }

    fn json(&self, index: usize) -> Value {
        self.state.releases[index].json(&self.state.repository)
    }

    fn take_id(&mut self) -> u64 {
        let id = self.state.next_id;
        self.state.next_id += 1;
        id
    }

    /// Publish a draft: GitHub makes it immutable when the repository asks for that.
    fn publish(&mut self, index: usize, changes: &mut Vec<String>) {
        let immutable = self.state.immutable_releases;
        let release = &mut self.state.releases[index];
        if release.draft {
            release.draft = false;
            release.immutable = immutable;
            changes.push(format!("publish {}", release.tag_name));
        }
    }
}

fn body(value: &Value) -> Vec<u8> {
    format!("{value}\n").into_bytes()
}

fn pages(items: Vec<Value>, slurp: bool) -> Vec<u8> {
    if slurp {
        body(&json!([items]))
    } else {
        body(&Value::Array(items))
    }
}

/// Answer one operation, recording in `changes` what it changed.
fn apply(op: &Op, world: &mut World, changes: &mut Vec<String>) -> Result<Vec<u8>, Failure> {
    match op {
        Op::Version => {
            let version = &world.state.gh_version;
            Ok(format!(
                "gh version {version} (2026-01-01)\nhttps://github.com/cli/cli/releases/tag/v{version}\n"
            )
            .into_bytes())
        }
        Op::Repository => {
            let repository = &world.state.repository;
            let (owner, name) = repository.split_once('/').unwrap_or((repository, ""));
            Ok(body(&json!({
                "id": world.state.repository_id,
                "name": name,
                "full_name": repository,
                "owner": {"login": owner},
                "private": world.state.private,
                "html_url": format!("https://github.com/{repository}"),
            })))
        }
        Op::ImmutableReleases => Ok(body(&json!({
            "enabled": world.state.immutable_releases,
            "enforced_by_owner": false,
        }))),
        Op::Releases { slurp } => {
            let omit_drafts = world.state.list_omits_drafts;
            let mut items: Vec<Value> = world
                .visible()
                .into_iter()
                .filter(|&index| !(omit_drafts && world.state.releases[index].draft))
                .map(|index| world.json(index))
                .collect();
            items.reverse();
            Ok(pages(items, *slurp))
        }
        Op::ReleaseByTag { tag } => match world.by_tag(tag) {
            Some(index) if !world.state.releases[index].draft => Ok(body(&world.json(index))),
            _ => Err(http(404, "Not Found")),
        },
        Op::Release { id } => match world.by_id(*id) {
            Some(index) => Ok(body(&world.json(index))),
            None => Err(http(404, "Not Found")),
        },
        Op::Assets { id, slurp } => match world.by_id(*id) {
            Some(index) => {
                let release = &world.state.releases[index];
                let items = release
                    .assets
                    .iter()
                    .map(|asset| asset.json(&world.state.repository, &release.tag_name))
                    .collect();
                Ok(pages(items, *slurp))
            }
            None => Err(http(404, "Not Found")),
        },
        Op::AssetDownload { id } => {
            let found = world.visible().into_iter().any(|index| {
                world.state.releases[index]
                    .assets
                    .iter()
                    .any(|asset| asset.id == *id)
            });
            match found.then(|| std::fs::read(world.paths.asset(*id))) {
                Some(Ok(bytes)) => Ok(bytes),
                _ => Err(http(404, "Not Found")),
            }
        }
        Op::TagRef { tag } => match world.tags().get(tag) {
            Some((object, kind)) => Ok(body(&json!({
                "ref": format!("refs/tags/{tag}"),
                "object": {"sha": object, "type": kind},
            }))),
            None => Err(http(404, "Not Found")),
        },
        Op::CreateDraft { request } => {
            let text = |key: &str| request.get(key).and_then(Value::as_str);
            let Some(tag) = text("tag_name") else {
                return Err(http(422, "Validation Failed"));
            };
            if world.by_tag(tag).is_some() {
                return Err(http(422, "Validation Failed: already_exists"));
            }
            let id = world.take_id();
            world.state.releases.push(Release {
                id,
                tag_name: tag.to_owned(),
                name: text("name").map(str::to_owned),
                body: text("body").unwrap_or_default().to_owned(),
                draft: true,
                prerelease: request.get("prerelease") == Some(&Value::Bool(true)),
                immutable: false,
                target_commitish: text("target_commitish").unwrap_or("main").to_owned(),
                assets: Vec::new(),
                on_tag_push: false,
                attested: None,
            });
            changes.push(format!("create-draft {tag}"));
            Ok(body(&world.json(world.state.releases.len() - 1)))
        }
        Op::PatchRelease { id, request } => {
            let Some(index) = world.by_id(*id) else {
                return Err(http(404, "Not Found"));
            };
            if request.get("draft") == Some(&Value::Bool(false)) {
                world.publish(index, changes);
            }
            let release = &mut world.state.releases[index];
            if let Some(name) = request.get("name").and_then(Value::as_str) {
                release.name = Some(name.to_owned());
            }
            if let Some(text) = request.get("body").and_then(Value::as_str) {
                release.body = text.to_owned();
                changes.push(format!("edit-notes {}", release.tag_name));
            }
            Ok(body(&world.json(index)))
        }
        Op::Edit { tag, title } => {
            let Some(index) = world.by_tag(tag) else {
                return Err(refused(&format!("release not found: {tag}")));
            };
            world.publish(index, changes);
            if let Some(title) = title {
                world.state.releases[index].name = Some(title.clone());
            }
            Ok(format!(
                "{}\n",
                world.json(index)["html_url"].as_str().unwrap_or_default()
            )
            .into_bytes())
        }
        Op::Upload { tag, files } => {
            let Some(index) = world.by_tag(tag) else {
                return Err(refused(&format!("release not found: {tag}")));
            };
            let release = &world.state.releases[index];
            if !release.draft && release.immutable {
                return Err(refused(&format!(
                    "{tag} is an immutable release; its assets cannot change"
                )));
            }
            let mut uploads = Vec::new();
            for file in files {
                let name = file
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_default();
                if release.assets.iter().any(|asset| asset.name == name) {
                    return Err(refused(&format!(
                        "asset under the same name already exists: [{name}]"
                    )));
                }
                let bytes = std::fs::read(file).map_err(|error| {
                    refused(&format!("cannot read {}: {error}", file.display()))
                })?;
                uploads.push((name, bytes));
            }
            for (name, bytes) in uploads {
                let id = world.take_id();
                if let Err(problem) = std::fs::write(world.paths.asset(id), &bytes) {
                    return Err(refused(&format!("cannot store {name}: {problem}")));
                }
                world.state.releases[index].assets.push(Asset {
                    id,
                    name: name.clone(),
                    size: bytes.len() as u64,
                    digest: format!("sha256:{}", sha256::hex_digest(&bytes)),
                });
                changes.push(format!("upload {tag} {name}"));
            }
            Ok(Vec::new())
        }
        Op::Verify { tag } => {
            let index = attested(world, tag)?;
            let object = world
                .tags()
                .get(tag)
                .map(|(object, _)| object.clone())
                .ok_or_else(|| refused(&format!("{tag} is not a tag of the repository")))?;
            let release = &world.state.releases[index];
            let mut subject = vec![json!({
                "uri": format!("pkg:github/{}@{tag}", world.state.repository),
                "digest": {"sha1": object},
            })];
            let attested = release.attested.as_ref().unwrap_or(&release.assets);
            subject.extend(attested.iter().map(|asset| {
                json!({
                    "name": asset.name,
                    "digest": {"sha256": asset.digest.trim_start_matches("sha256:")},
                })
            }));
            Ok(body(&json!({
                "verificationResult": {
                    "statement": {
                        "_type": "https://in-toto.io/Statement/v1",
                        "predicateType": "https://in-toto.io/attestation/release/v0.2",
                        "subject": subject,
                        "predicate": {
                            "repository": world.state.repository,
                            "repositoryId": world.state.repository_id.to_string(),
                            "databaseId": release.id.to_string(),
                            "tag": tag,
                            "purl": format!("pkg:github/{}@{tag}", world.state.repository),
                        },
                    },
                },
            })))
        }
        Op::VerifyAsset { tag, file } => {
            let index = attested(world, tag)?;
            let bytes = std::fs::read(file)
                .map_err(|error| refused(&format!("cannot read {}: {error}", file.display())))?;
            let digest = format!("sha256:{}", sha256::hex_digest(&bytes));
            let release = &world.state.releases[index];
            match release.assets.iter().find(|asset| asset.digest == digest) {
                Some(asset) => Ok(body(&json!({
                    "tag": tag,
                    "asset": {"name": asset.name, "digest": asset.digest},
                    "verified": true,
                }))),
                None => Err(refused(&format!(
                    "{} is not an asset of the attested release {tag}",
                    file.display()
                ))),
            }
        }
        Op::Workflow { file } => {
            let found = world
                .state
                .workflows
                .iter()
                .find(|workflow| workflow.path.rsplit('/').next() == Some(file.as_str()));
            match found {
                Some(workflow) => Ok(body(&json!({
                    "id": workflow.id,
                    "name": file,
                    "path": workflow.path,
                    "state": workflow.state,
                }))),
                None => Err(http(404, "Not Found")),
            }
        }
        Op::WorkflowRuns {
            workflow,
            event,
            head_sha,
            slurp,
        } => {
            let runs: Vec<Value> = world
                .runs()
                .iter()
                .filter(|run| world.workflow_id(&run.path) == Some(*workflow))
                .filter(|run| event.as_ref().is_none_or(|event| run.event == *event))
                .filter(|run| head_sha.as_ref().is_none_or(|sha| run.head_sha == *sha))
                .map(|run| world.run_json(run))
                .collect();
            let page = json!({"total_count": runs.len(), "workflow_runs": runs});
            Ok(if *slurp {
                body(&json!([page]))
            } else {
                body(&page)
            })
        }
        Op::RecentRuns => {
            let mut runs = world.runs();
            runs.sort_by_key(|run| std::cmp::Reverse(run.id));
            let runs: Vec<Value> = runs.iter().map(|run| world.run_json(run)).collect();
            Ok(body(
                &json!({"total_count": runs.len(), "workflow_runs": runs}),
            ))
        }
        Op::CommitRuns {
            head_sha,
            event,
            slurp,
        } => {
            let runs: Vec<Value> = world
                .runs()
                .iter()
                .filter(|run| run.head_sha == *head_sha)
                .filter(|run| event.as_ref().is_none_or(|event| run.event == *event))
                .map(|run| world.run_json(run))
                .collect();
            let page = json!({"total_count": runs.len(), "workflow_runs": runs});
            Ok(if *slurp {
                body(&json!([page]))
            } else {
                body(&page)
            })
        }
        Op::Run { id } => match world.runs().iter().find(|run| run.id == *id) {
            Some(run) => Ok(body(&world.run_json(run))),
            None => Err(http(404, "Not Found")),
        },
        Op::Jobs { id, attempt, slurp } => {
            match world
                .runs()
                .iter()
                .find(|run| run.id == *id && run.run_attempt == *attempt)
            {
                Some(run) => {
                    let jobs: Vec<Value> = run
                        .jobs
                        .iter()
                        .map(|job| {
                            json!({
                                "run_id": run.id,
                                "run_attempt": run.run_attempt,
                                "name": job.name,
                                "head_sha": run.head_sha,
                                "status": job.status,
                                "conclusion": job.conclusion,
                            })
                        })
                        .collect();
                    let page = json!({"total_count": jobs.len(), "jobs": jobs});
                    Ok(if *slurp {
                        body(&json!([page]))
                    } else {
                        body(&page)
                    })
                }
                None => Err(http(404, "Not Found")),
            }
        }
        Op::RunDownload {
            id,
            name,
            directory,
        } => {
            let runs = world.runs();
            let Some(run) = runs.iter().find(|run| run.id == *id) else {
                return Err(refused(&format!("HTTP 404: Not Found (run {id})")));
            };
            let Some(artifact) = run.artifacts.iter().find(|artifact| artifact.name == *name)
            else {
                return Err(refused("no valid artifacts found to download"));
            };
            // An artifact the case cannot deliver is the case's error, not GitHub's
            // answer: recorded as a refusal, so the suite fails the case.
            download(artifact, directory)
                .map(|()| Vec::new())
                .map_err(|problem| {
                    if let Some(scratch) = world.paths.directory.parent() {
                        record_refusal(scratch, &format!("stand-in gh: {problem}"));
                    }
                    refused(&problem)
                })
        }
        Op::AttestationVerify {
            file,
            source_ref,
            source_digest,
            signer_workflow,
            signer_digest,
        } => {
            let bytes = std::fs::read(file)
                .map_err(|error| refused(&format!("cannot read {}: {error}", file.display())))?;
            let digest = format!("sha256:{}", sha256::hex_digest(&bytes));
            let tag = source_ref
                .strip_prefix("refs/tags/")
                .unwrap_or_default()
                .to_owned();
            // GitHub holds provenance for a file only when a run of its tag signed it,
            // and the policy names that run's tag, commit and workflow.
            let attested = world.by_tag(&tag).is_some_and(|index| {
                world.state.releases[index]
                    .assets
                    .iter()
                    .any(|asset| asset.digest == digest)
            });
            let repository = world.state.repository.clone();
            let signer = world.runs().into_iter().find(|run| {
                attested
                    && run.provenance
                    && run.tag.as_deref() == Some(tag.as_str())
                    && run.head_sha == *source_digest
                    && run.head_sha == *signer_digest
                    && signer_workflow.eq_ignore_ascii_case(&format!("{repository}/{}", run.path))
            });
            match signer {
                Some(run) => Ok(body(&json!([{
                    "verificationResult": {
                        "signature": {
                            "certificate": {
                                "runInvocationURI": format!(
                                    "https://github.com/{repository}/actions/runs/{}/attempts/{}",
                                    run.id, run.provenance_attempt
                                ),
                                "sourceRepositoryIdentifier": world.state.repository_id.to_string(),
                                "buildTrigger": "push",
                            }
                        }
                    }
                }]))),
                None => Err(refused(&format!(
                    "no attestations matched the policy for {}",
                    file.display()
                ))),
            }
        }
    }
}

/// The current time in UTC as GitHub writes it, such as `2026-11-27T12:00:00Z`.
fn now() -> String {
    let seconds = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs())
        .unwrap_or_default();
    let (days, rest) = (seconds / 86_400, seconds % 86_400);
    // Days since 1970-01-01 to a civil date (Howard Hinnant's algorithm).
    let z = days as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let day_of_era = z.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_index + 2) / 5 + 1;
    let month = if month_index < 10 {
        month_index + 3
    } else {
        month_index - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rest / 3600,
        rest % 3600 / 60,
        rest % 60
    )
}

/// Write the files of `artifact` into `directory`, as `gh run download` extracts one.
fn download(artifact: &super::Artifact, directory: &Path) -> Result<(), String> {
    std::fs::create_dir_all(directory)
        .map_err(|error| format!("cannot create {}: {error}", directory.display()))?;
    if let Some(source) = &artifact.directory {
        let entries = std::fs::read_dir(source)
            .map_err(|error| format!("the artifact directory {source} cannot be read: {error}"))?;
        for entry in entries {
            let entry = entry.map_err(|error| error.to_string())?;
            if !entry
                .file_type()
                .map_err(|error| error.to_string())?
                .is_file()
            {
                return Err(format!(
                    "the artifact directory {source} holds more than files: {:?}",
                    entry.file_name()
                ));
            }
            std::fs::copy(entry.path(), directory.join(entry.file_name()))
                .map_err(|error| format!("cannot copy {}: {error}", entry.path().display()))?;
        }
    }
    for (name, text) in &artifact.files {
        std::fs::write(directory.join(name), text)
            .map_err(|error| format!("cannot write {name}: {error}"))?;
    }
    Ok(())
}

/// The published, immutable release GitHub has signed a statement for.
fn attested(world: &mut World, tag: &str) -> Result<usize, Failure> {
    match world.by_tag(tag) {
        Some(index)
            if !world.state.releases[index].draft && world.state.releases[index].immutable =>
        {
            Ok(index)
        }
        _ => Err(refused(&format!("no attestations found for release {tag}"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(words: &[&str]) -> Vec<String> {
        words.iter().map(|word| (*word).to_owned()).collect()
    }

    #[test]
    fn the_references_calls_parse_to_their_operations() {
        let cases: [(&[&str], &str); 7] = [
            (&["--version"], "version"),
            (
                &[
                    "api",
                    "--hostname",
                    "github.com",
                    "--method",
                    "GET",
                    "repos/example/project",
                ],
                "repository",
            ),
            (
                &[
                    "api",
                    "--hostname",
                    "github.com",
                    "--method",
                    "GET",
                    "repos/example/project/releases?per_page=100",
                    "--paginate",
                    "--slurp",
                ],
                "releases",
            ),
            (
                &["api", "repos/example/project/releases/tags/v1.2.0"],
                "release-by-tag",
            ),
            (
                &[
                    "api",
                    "--method",
                    "GET",
                    "repos/example/project/releases/assets/7",
                    "-H",
                    "Accept: application/octet-stream",
                ],
                "asset-download",
            ),
            (
                &[
                    "release",
                    "edit",
                    "v1.2.0",
                    "--repo",
                    "example/project",
                    "--draft=false",
                    "--title",
                    "v1.2.0",
                ],
                "publish",
            ),
            (
                &[
                    "release",
                    "verify-asset",
                    "v1.2.0",
                    "app.zip",
                    "--repo",
                    "github.com/example/project",
                    "--format",
                    "json",
                ],
                "verify-asset",
            ),
        ];
        for (arguments, operation) in cases {
            let (op, _) = parse(&strings(arguments)).unwrap_or_else(|problem| panic!("{problem}"));
            assert_eq!(op.name(), operation, "{arguments:?}");
        }
    }

    #[test]
    fn calls_and_options_it_does_not_model_are_errors() {
        for arguments in [
            &["auth", "status"][..],
            &["api", "repos/example/project/releases", "--jq", ".[]"],
            &[
                "api",
                "--hostname",
                "example.invalid",
                "repos/example/project",
            ],
            &["api", "repos/example/project/releases?page=2"],
            &["api", "repos/example/project/releases", "--slurp"],
            &[
                "release",
                "upload",
                "v1",
                "a.zip",
                "--repo",
                "example/project",
                "--clobber",
            ],
            &[
                "release",
                "edit",
                "v1",
                "--repo",
                "example/project",
                "--notes",
                "x",
            ],
            &["release", "verify", "v1", "--repo", "example/project"],
            &["run", "download", "1", "--name", "release-candidate"],
            &[
                "run",
                "download",
                "1",
                "--repo",
                "example/project",
                "--pattern",
                "*",
            ],
            &["run", "list", "--repo", "example/project"],
            &["api", "repos/example/project/actions/runs/35?event=push"],
        ] {
            assert!(parse(&strings(arguments)).is_err(), "{arguments:?}");
        }
    }

    #[test]
    fn the_references_actions_calls_parse_to_their_operations() {
        let cases: [(&[&str], &str); 7] = [
            (
                &[
                    "api",
                    "--hostname",
                    "github.com",
                    "--method",
                    "GET",
                    "repos/example/project/actions/workflows/release.yml",
                ],
                "workflow",
            ),
            (&["api", "repos/example/project/actions/runs/35"], "run"),
            (
                &["api", "repos/example/project/actions/runs?per_page=100"],
                "recent-runs",
            ),
            (
                &[
                    "api",
                    "repos/example/project/actions/workflows/8/runs?event=push&head_sha=abc&per_page=100",
                    "--paginate",
                    "--slurp",
                ],
                "workflow-runs",
            ),
            (
                &[
                    "attestation",
                    "verify",
                    "app.zip",
                    "--hostname",
                    "github.com",
                    "--repo",
                    "example/project",
                    "--source-ref",
                    "refs/tags/v1.2.0",
                    "--source-digest",
                    "abc",
                    "--signer-workflow",
                    "example/project/.github/workflows/release.yml",
                    "--signer-digest",
                    "abc",
                    "--format",
                    "json",
                ],
                "attestation-verify",
            ),
            (
                &[
                    "api",
                    "repos/example/project/actions/runs/35/attempts/1/jobs?per_page=100",
                    "--paginate",
                    "--slurp",
                ],
                "jobs",
            ),
            (
                &[
                    "run",
                    "download",
                    "35",
                    "--repo",
                    "example/project",
                    "--name",
                    "release-candidate",
                    "--dir",
                    "assets",
                ],
                "run-download",
            ),
        ];
        for (arguments, operation) in cases {
            let (op, _) = parse(&strings(arguments)).unwrap_or_else(|problem| panic!("{problem}"));
            assert_eq!(op.name(), operation, "{arguments:?}");
        }
    }

    #[test]
    fn a_tag_in_a_path_segment_is_percent_decoded() {
        assert_eq!(decode("v1.2.0%2Bbuild").unwrap(), "v1.2.0+build");
        assert!(decode("v1%2").is_err());
    }

    #[test]
    fn a_repository_is_named_with_or_without_its_host() {
        assert!(same_repository(
            "github.com/Example/Project",
            "example/project"
        ));
        assert!(same_repository("example/project", "example/project"));
        assert!(!same_repository("example/other", "example/project"));
    }
}

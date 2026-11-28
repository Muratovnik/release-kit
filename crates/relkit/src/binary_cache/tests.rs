use std::collections::HashMap;
use std::io::{Cursor, Write};
use std::sync::{Arc, Barrier};

use super::*;
use crate::pin::Archive;

const EXECUTABLE_BYTES: &[u8] = b"#!/bin/sh\necho relkit pinned build\n";

fn environment(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<OsString> {
    let map: HashMap<String, OsString> = pairs
        .iter()
        .map(|(name, value)| ((*name).to_owned(), OsString::from(value)))
        .collect();
    move |name| map.get(name).cloned()
}

fn absolute(unix: &str) -> PathBuf {
    if cfg!(windows) {
        PathBuf::from(format!("C:{unix}"))
    } else {
        PathBuf::from(unix)
    }
}

#[test]
fn the_cache_root_follows_each_systems_convention() {
    let home = absolute("/srv/home");
    let xdg = absolute("/srv/xdg-cache");
    let local = absolute("/srv/local-app-data");
    let home_text = home.to_string_lossy().into_owned();
    let xdg_text = xdg.to_string_lossy().into_owned();
    let local_text = local.to_string_lossy().into_owned();

    let linux = |pairs: &[(&str, &str)]| root_for(System::Linux, environment(pairs));
    assert_eq!(
        linux(&[("HOME", &home_text)]).expect("root"),
        home.join(".cache/relkit/bin")
    );
    assert_eq!(
        linux(&[("HOME", &home_text), ("XDG_CACHE_HOME", &xdg_text)]).expect("root"),
        xdg.join("relkit/bin")
    );
    // Empty is unset, as `${XDG_CACHE_HOME:-...}` reads it; relative is ignored.
    assert_eq!(
        linux(&[("HOME", &home_text), ("XDG_CACHE_HOME", "")]).expect("root"),
        home.join(".cache/relkit/bin")
    );
    assert_eq!(
        linux(&[("HOME", &home_text), ("XDG_CACHE_HOME", "cache")]).expect("root"),
        home.join(".cache/relkit/bin")
    );
    assert_eq!(
        root_for(
            System::MacOs,
            environment(&[("HOME", &home_text), ("XDG_CACHE_HOME", &xdg_text)])
        )
        .expect("root"),
        home.join("Library/Caches/relkit/bin")
    );
    assert_eq!(
        root_for(
            System::Windows,
            environment(&[("LOCALAPPDATA", &local_text), ("HOME", &home_text)])
        )
        .expect("root"),
        local.join("relkit").join("bin")
    );
}

#[test]
fn a_cache_root_without_its_variable_is_refused_by_the_variables_name() {
    for (system, variable) in [
        (System::Linux, "HOME"),
        (System::MacOs, "HOME"),
        (System::Windows, "LOCALAPPDATA"),
    ] {
        let refused = root_for(system, environment(&[("HOME", ""), ("USERPROFILE", "x")]))
            .expect_err("no root");
        assert_eq!(
            refused.to_string(),
            format!("{variable} is not set, so relkit has no cache for its pinned builds")
        );
    }
}

#[test]
fn an_entry_is_named_by_the_archives_digest_and_the_systems_executable() {
    let root = absolute("/cache");
    let digest = "ab".repeat(32);
    let name = if cfg!(windows) {
        "relkit.exe"
    } else {
        "relkit"
    };
    assert_eq!(entry(&root, &digest), root.join(&digest).join(name));
    assert_eq!(System::Windows.executable(), "relkit.exe");
    assert_eq!(System::Linux.executable(), "relkit");
    assert_eq!(System::MacOs.executable(), "relkit");
}

// A release archive as the release packs it, and a cache to publish it in.

struct Release {
    asset: Asset,
    bytes: Vec<u8>,
}

/// An archive of `members` (name, bytes), named `relkit-<target>.<extension>`.
fn release(kind: Archive, target: &str, members: &[(&str, &[u8])]) -> Release {
    let bytes = match kind {
        Archive::Zip => {
            let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
            let options = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated);
            for (name, bytes) in members {
                zip.start_file(*name, options).expect("member");
                zip.write_all(bytes).expect("write");
            }
            zip.finish().expect("archive").into_inner()
        }
        Archive::TarGz => {
            let encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
            let mut tar = tar::Builder::new(encoder);
            for (name, bytes) in members {
                let mut header = tar::Header::new_gnu();
                header.set_size(bytes.len() as u64);
                header.set_mode(0o755);
                header.set_cksum();
                tar.append_data(&mut header, name, *bytes).expect("member");
            }
            tar.into_inner().expect("tar").finish().expect("gzip")
        }
    };
    let extension = match kind {
        Archive::Zip => "zip",
        Archive::TarGz => "tar.gz",
    };
    Release {
        asset: Asset {
            target: target.to_owned(),
            file: format!("relkit-{target}.{extension}"),
            size: bytes.len() as u64,
            sha256: unpack::sha256(&bytes[..]).expect("digest"),
        },
        bytes,
    }
}

/// The release as published: the executable where the release puts it, beside files
/// that are not it.
fn published(kind: Archive) -> Release {
    let executable = System::current().executable();
    let target = "x86_64-example-target";
    let member = match kind {
        Archive::Zip => executable.to_owned(),
        Archive::TarGz => format!("relkit-{target}/{executable}"),
    };
    let readme = match kind {
        Archive::Zip => "README.md".to_owned(),
        Archive::TarGz => format!("relkit-{target}/README.md"),
    };
    release(
        kind,
        target,
        &[
            (readme.as_str(), b"# relkit\n"),
            (member.as_str(), EXECUTABLE_BYTES),
        ],
    )
}

struct Cache {
    _directory: tempfile::TempDir,
    root: PathBuf,
}

fn cache() -> Cache {
    let directory = tempfile::tempdir().expect("directory");
    let root = dunce::canonicalize(directory.path())
        .expect("canonical")
        .join("relkit")
        .join("bin");
    std::fs::create_dir_all(&root).expect("cache root");
    Cache {
        _directory: directory,
        root,
    }
}

/// Stage `release` as a download would leave it, unpack it and publish it.
fn provision(cache: &Cache, release: &Release) -> Result<Published, Fault> {
    let staging = Staging::create(&cache.root)?;
    let archive = staging.path().join(&release.asset.file);
    std::fs::write(&archive, &release.bytes).expect("the downloaded archive");
    let staged = staging.unpack(&archive, &release.asset)?;
    staging.publish(&staged, &cache.root, &release.asset.sha256)
}

fn partial_entries(cache: &Cache) -> Vec<PathBuf> {
    std::fs::read_dir(cache.root.join(PARTIAL))
        .map(|entries| entries.flatten().map(|entry| entry.path()).collect())
        .unwrap_or_default()
}

#[test]
fn an_archive_of_either_kind_is_unpacked_from_its_place_and_published_as_its_entry() {
    for kind in [Archive::TarGz, Archive::Zip] {
        let cache = cache();
        let release = published(kind);

        let outcome = provision(&cache, &release).expect("published");

        let entry = entry(&cache.root, &release.asset.sha256);
        assert_eq!(outcome, Published::Created(entry.clone()), "{kind:?}");
        assert_eq!(std::fs::read(&entry).expect("the entry"), EXECUTABLE_BYTES);
        assert!(is_published(&cache.root, &release.asset.sha256));
        assert!(
            partial_entries(&cache).is_empty(),
            "{kind:?}: staging removed"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&entry)
                .expect("entry")
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o755, "{kind:?}");
        }
    }
}

#[test]
fn an_executable_anywhere_but_its_releases_place_is_refused() {
    let executable = System::current().executable();
    let target = "x86_64-example-target";
    for (kind, member, wanted) in [
        // A tar.gz keeps it in the directory named after the archive...
        (
            Archive::TarGz,
            executable.to_owned(),
            format!("relkit-{target}/{executable}"),
        ),
        (
            Archive::TarGz,
            format!("dist/{executable}"),
            format!("relkit-{target}/{executable}"),
        ),
        // ...and a ZIP at its root.
        (
            Archive::Zip,
            format!("relkit-{target}/{executable}"),
            executable.to_owned(),
        ),
    ] {
        let cache = cache();
        let release = release(kind, target, &[(member.as_str(), EXECUTABLE_BYTES)]);

        let refused = provision(&cache, &release).expect_err("not where the release puts it");

        assert_eq!(
            refused.to_string(),
            format!("{} contains 0 copies of {wanted}", release.asset.file),
            "{member}"
        );
        assert!(!is_published(&cache.root, &release.asset.sha256));
        assert!(partial_entries(&cache).is_empty());
    }
}

#[test]
fn a_short_or_foreign_archive_is_refused_before_anything_is_unpacked() {
    let cache = cache();
    let release = published(Archive::TarGz);

    let mut short = Release {
        asset: release.asset.clone(),
        bytes: release.bytes[..release.bytes.len() - 1].to_vec(),
    };
    let refused = provision(&cache, &short).expect_err("cut short");
    assert_eq!(
        refused.to_string(),
        format!(
            "{} is {} bytes where the pin names {}: the download was cut short or is not \
             the pinned archive",
            release.asset.file,
            release.asset.size - 1,
            release.asset.size
        )
    );

    short.bytes = release.bytes.clone();
    *short.bytes.last_mut().expect("bytes") ^= 1;
    let refused = provision(&cache, &short).expect_err("other bytes");
    let message = refused.to_string();
    assert!(
        message.starts_with(&format!(
            "SHA-256 mismatch for {}: the pin names {}, the archive has ",
            release.asset.file, release.asset.sha256
        )),
        "{message}"
    );
    assert!(!is_published(&cache.root, &release.asset.sha256));
    assert!(partial_entries(&cache).is_empty());
}

#[test]
fn publication_never_writes_over_an_entry_that_exists() {
    let cache = cache();
    let release = published(Archive::Zip);
    let entry = entry(&cache.root, &release.asset.sha256);
    std::fs::create_dir_all(entry.parent().expect("directory")).expect("entry directory");
    std::fs::write(&entry, b"the entry another run published").expect("existing entry");

    let outcome = provision(&cache, &release).expect("the existing entry is used");

    assert_eq!(outcome, Published::Existing(entry.clone()));
    assert_eq!(
        std::fs::read(&entry).expect("entry"),
        b"the entry another run published"
    );
    assert!(
        partial_entries(&cache).is_empty(),
        "the loser's copy is removed"
    );
}

#[test]
fn an_empty_entry_directory_a_killed_run_left_is_not_an_entry_and_is_filled() {
    let cache = cache();
    let release = published(Archive::TarGz);
    std::fs::create_dir_all(cache.root.join(&release.asset.sha256)).expect("empty directory");
    assert!(!is_published(&cache.root, &release.asset.sha256));

    let outcome = provision(&cache, &release).expect("published");

    assert!(matches!(outcome, Published::Created(_)), "{outcome:?}");
    assert!(is_published(&cache.root, &release.asset.sha256));
}

#[test]
fn of_many_runs_publishing_one_entry_at_once_exactly_one_creates_it_and_all_get_it() {
    const RUNS: usize = 12;
    let cache = Arc::new(cache());
    let release = Arc::new(published(Archive::TarGz));
    let barrier = Arc::new(Barrier::new(RUNS));

    let outcomes: Vec<Published> = (0..RUNS)
        .map(|_| {
            let (cache, release, barrier) = (cache.clone(), release.clone(), barrier.clone());
            std::thread::spawn(move || {
                let staging = Staging::create(&cache.root).expect("staging");
                let archive = staging.path().join(&release.asset.file);
                std::fs::write(&archive, &release.bytes).expect("archive");
                let staged = staging.unpack(&archive, &release.asset).expect("unpacked");
                // Every run has its copy ready; all publish at once.
                barrier.wait();
                staging
                    .publish(&staged, &cache.root, &release.asset.sha256)
                    .expect("published or found")
            })
        })
        .collect::<Vec<_>>()
        .into_iter()
        .map(|run| run.join().expect("the run does not panic"))
        .collect();

    let created = outcomes
        .iter()
        .filter(|outcome| matches!(outcome, Published::Created(_)))
        .count();
    assert_eq!(created, 1, "{outcomes:?}");
    let entry = entry(&cache.root, &release.asset.sha256);
    assert!(outcomes.iter().all(|outcome| outcome.path() == entry));
    assert_eq!(std::fs::read(&entry).expect("entry"), EXECUTABLE_BYTES);
    assert!(
        partial_entries(&cache).is_empty(),
        "{:?}",
        partial_entries(&cache)
    );
}

#[test]
fn a_digest_that_is_not_one_is_never_published() {
    let cache = cache();
    let staging = Staging::create(&cache.root).expect("staging");
    let staged = staging.path().join("relkit");
    std::fs::write(&staged, b"x").expect("staged");

    let refused = staging
        .publish(&staged, &cache.root, "../escape")
        .expect_err("not a digest");

    assert_eq!(
        refused.to_string(),
        "`../escape` is not a SHA-256 digest in lowercase hexadecimal"
    );
    assert!(partial_entries(&cache).is_empty());
}

#[test]
fn an_entry_is_recognised_by_its_canonical_place_in_the_cache() {
    let cache = cache();
    let release = published(Archive::Zip);
    let entry = provision(&cache, &release)
        .expect("published")
        .path()
        .to_owned();

    assert!(is_entry(&entry, &cache.root));

    // A copy elsewhere, in a directory that is not a digest, or under another name.
    let elsewhere = cache.root.join("elsewhere");
    std::fs::create_dir_all(&elsewhere).expect("directory");
    let other = elsewhere.join(System::current().executable());
    std::fs::copy(&entry, &other).expect("copy");
    assert!(!is_entry(&other, &cache.root));
    let upper = cache.root.join("AB".repeat(32));
    std::fs::create_dir_all(&upper).expect("directory");
    let upper_entry = upper.join(System::current().executable());
    std::fs::copy(&entry, &upper_entry).expect("copy");
    assert!(!is_entry(&upper_entry, &cache.root));
    let renamed = entry.with_file_name("relkit-other");
    std::fs::copy(&entry, &renamed).expect("copy");
    assert!(!is_entry(&renamed, &cache.root));
    assert!(!is_entry(
        &cache.root.join("missing").join("relkit"),
        &cache.root
    ));
    // An entry of one cache is not an entry of another.
    assert!(!is_entry(&entry, &elsewhere));
}

#[test]
fn an_entry_reached_through_a_link_or_junction_is_still_recognised() {
    let cache = cache();
    let release = published(Archive::TarGz);
    let entry = provision(&cache, &release)
        .expect("published")
        .path()
        .to_owned();
    let base = cache.root.parent().expect("parent").to_owned();
    let link = base.join("linked-bin");
    link_directory(&cache.root, &link);

    let through_link = link
        .join(&release.asset.sha256)
        .join(System::current().executable());
    assert!(through_link.is_file());
    assert!(is_entry(&through_link, &cache.root));
    assert!(is_entry(&entry, &link), "a root reached through a link");
}

#[cfg(unix)]
fn link_directory(target: &Path, link: &Path) {
    std::os::unix::fs::symlink(target, link).expect("symlink");
}

#[cfg(windows)]
fn link_directory(target: &Path, link: &Path) {
    // A junction needs no privilege, where a directory symlink does.
    let status = std::process::Command::new("cmd")
        .args(["/d", "/c", "mklink", "/J"])
        .arg(link)
        .arg(target)
        .stdout(std::process::Stdio::null())
        .status()
        .expect("cmd");
    assert!(status.success(), "mklink /J failed");
}

#[test]
fn an_entry_is_recognised_whatever_the_spelling_of_the_cache_root() {
    let cache = cache();
    let entry = provision(&cache, &published(Archive::Zip))
        .expect("published")
        .path()
        .to_owned();
    let base = cache.root.parent().expect("parent").to_owned();
    std::fs::create_dir_all(base.join("elsewhere")).expect("directory");
    let around = base
        .join(".")
        .join("elsewhere")
        .join("..")
        .join(cache.root.file_name().expect("bin"));
    assert!(is_entry(&entry, &around), "a root spelled through . and ..");
    if cfg!(windows) {
        // The variable a Windows cache root comes from may name it in another case and
        // with forward slashes, as Git Bash passes it on.
        let respelled = PathBuf::from(
            cache
                .root
                .to_string_lossy()
                .to_uppercase()
                .replace('\\', "/"),
        );
        assert!(is_entry(&entry, &respelled), "{}", respelled.display());
        let entry_respelled =
            PathBuf::from(entry.to_string_lossy().to_lowercase().replace('\\', "/"));
        assert!(
            is_entry(&entry_respelled, &cache.root),
            "{}",
            entry_respelled.display()
        );
    }
}

#[test]
fn a_sweep_removes_only_what_is_older_than_its_age_and_never_a_link() {
    let cache = cache();
    let partial = cache.root.join(PARTIAL);
    let old = partial.join("run-old");
    std::fs::create_dir_all(old.join("nested")).expect("staging");
    std::fs::write(old.join("nested").join("relkit"), b"x").expect("file");
    let outside = cache.root.parent().expect("parent").join("outside");
    std::fs::create_dir_all(&outside).expect("outside");
    std::fs::write(outside.join("kept"), b"kept").expect("file");
    link_directory(&outside, &partial.join("run-link"));
    std::thread::sleep(std::time::Duration::from_millis(50));

    sweep_stale(&cache.root, std::time::Duration::from_secs(24 * 60 * 60));
    assert!(old.is_dir(), "a younger directory stays");

    sweep_stale(&cache.root, std::time::Duration::ZERO);
    assert!(!old.exists(), "an older directory goes");
    assert!(
        partial.join("run-link").symlink_metadata().is_ok(),
        "a link is not removed"
    );
    assert!(outside.join("kept").is_file(), "nor followed");
}

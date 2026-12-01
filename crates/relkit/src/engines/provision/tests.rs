use std::io::{BufRead, BufReader, Cursor, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::{Arc, Mutex};

use super::*;
use crate::engines::{GIT_CLIFF, PINS};
use crate::git;

#[test]
fn the_version_must_stand_on_its_own() {
    assert!(names_version("betterleaks version 1.8.1", "1.8.1"));
    assert!(names_version("lychee 0.24.2\n", "0.24.2"));
    assert!(names_version("v1.8.1-rc", "1.8.1"));
    assert!(!names_version("betterleaks version 1.8.10", "1.8.1"));
    assert!(!names_version("betterleaks version 11.8.1", "1.8.1"));
    assert!(!names_version("1.8.1.2", "1.8.1"));
    assert!(names_version("1.8.10 and 1.8.1", "1.8.1"));
    assert!(!names_version("", "1.8.1"));
}

#[test]
fn an_override_is_named_with_an_underscore_and_still_read_with_a_hyphen() {
    let overrides = |variables: &[(&str, &str)]| {
        let variables: Vec<(String, OsString)> = variables
            .iter()
            .map(|(name, value)| ((*name).to_owned(), (*value).into()))
            .collect();
        Overrides::from_lookup(move |name: &str| {
            variables
                .iter()
                .find(|(variable, _)| variable == name)
                .map(|(_, value)| value.clone())
        })
    };
    let read = overrides(&[
        ("RELKIT_BETTERLEAKS", "b"),
        ("RELKIT_LYCHEE", "l"),
        ("RELKIT_GIT_CLIFF", "new"),
        ("RELKIT_GIT-CLIFF", "old"),
    ]);
    assert_eq!(read.betterleaks.as_deref(), Some(OsStr::new("b")));
    assert_eq!(read.lychee.as_deref(), Some(OsStr::new("l")));
    assert_eq!(read.git_cliff.as_deref(), Some(OsStr::new("new")));
    assert_eq!(read.of(&GIT_CLIFF), Some(OsStr::new("new")));

    // The hyphenated name is the fallback, also when the new one is empty.
    for variables in [
        &[("RELKIT_GIT-CLIFF", "old")][..],
        &[("RELKIT_GIT_CLIFF", ""), ("RELKIT_GIT-CLIFF", "old")],
    ] {
        assert_eq!(
            overrides(variables).git_cliff.as_deref(),
            Some(OsStr::new("old"))
        );
    }
    let none = overrides(&[("RELKIT_GIT-CLIFF", ""), ("RELKIT_GIT_CLIFF", "")]);
    assert_eq!(none.git_cliff, None);
    assert_eq!(overrides(&[("RELKIT_GITCLIFF", "x")]).git_cliff, None);
}

#[test]
fn an_override_that_cannot_run_names_the_executable() {
    let fixture = fixture();
    let mut provisioning = provisioning(&fixture, false, Network::from_env());
    provisioning.overrides.betterleaks = Some("relkit-no-such-engine-anywhere".into());
    let refused =
        resolve(&BETTERLEAKS, &fixture.root, &provisioning, &Cancel::new()).expect_err("missing");
    let message = refused.to_string();
    assert!(message.starts_with("could not run "), "{message}");
    assert!(
        message.contains("relkit-no-such-engine-anywhere"),
        "{message}"
    );
}

#[test]
fn a_tilde_is_the_home_directory() {
    let home = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    let Some(home) = std::env::var_os(home) else {
        return;
    };
    assert_eq!(expand_user(Path::new("~")), PathBuf::from(&home));
    assert_eq!(
        expand_user(Path::new("~/bin/engine")),
        PathBuf::from(&home).join("bin/engine")
    );
    assert_eq!(
        expand_user(Path::new("~other/x")),
        PathBuf::from("~other/x")
    );
}

/// Every pinned archive digest is the one its release publishes, as recorded in
/// `release-sums.txt`, and every recorded archive is pinned. The executable digests have
/// no published counterpart: provisioning refuses an unpacked executable that differs.
#[test]
fn the_pins_are_the_sums_their_releases_publish() {
    let recorded: Vec<[&str; 4]> = include_str!("release-sums.txt")
        .lines()
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(|line| {
            let fields: Vec<&str> = line.split(' ').collect();
            fields
                .try_into()
                .expect("repository release archive sha256")
        })
        .collect();
    let mut assets = 0;
    for pin in &PINS {
        for asset in pin.assets {
            let published: Vec<&str> = recorded
                .iter()
                .filter(|[repository, release, archive, _]| {
                    (*repository, *release, *archive)
                        == (pin.repository, pin.release, asset.filename)
                })
                .map(|[.., sha256]| *sha256)
                .collect();
            assert_eq!(published, [asset.sha256], "{} {}", pin.name, asset.filename);
            assets += 1;
        }
    }
    assert_eq!(recorded.len(), assets, "a recorded archive no pin names");
    assert_eq!(PINS.len(), 3);
    assert_eq!(
        BETTERLEAKS.asset_path(BETTERLEAKS.asset(("linux", "x64")).expect("pinned")),
        "/betterleaks/betterleaks/releases/download/v1.8.1/betterleaks_1.8.1_linux_x64.tar.gz"
    );
    assert!(LYCHEE.asset(("windows", "arm64")).is_none());
}

// A release of an invented engine whose executable reports its version.

const NAME: &str = "fake";
const VERSION: &str = "9.9.9";

#[derive(Clone, Copy, PartialEq)]
enum Format {
    Zip,
    TarGz,
}

struct Release {
    pin: Pin,
    asset: Asset,
    executable: String,
    archive: Vec<u8>,
}

fn leak(text: String) -> &'static str {
    Box::leak(text.into_boxed_str())
}

/// The executable's name and bytes: a script, so the test needs no compiler.
fn script() -> (String, Vec<u8>) {
    if cfg!(windows) {
        (
            format!("{NAME}.cmd"),
            format!("@echo off\r\necho {NAME} version {VERSION}\r\n").into_bytes(),
        )
    } else {
        (
            NAME.to_owned(),
            format!("#!/bin/sh\necho {NAME} version {VERSION}\n").into_bytes(),
        )
    }
}

/// An archive of `members`, each a name and its bytes.
fn archive(format: Format, members: &[(&str, &[u8])]) -> Vec<u8> {
    match format {
        Format::Zip => {
            let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
            let options = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated);
            zip.add_directory("dist/", options).expect("directory");
            for (name, bytes) in members {
                zip.start_file(*name, options).expect("member");
                zip.write_all(bytes).expect("write");
            }
            zip.finish().expect("archive").into_inner()
        }
        Format::TarGz => {
            let encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
            let mut tar = tar::Builder::new(encoder);
            for (name, bytes) in members {
                let mut header = tar::Header::new_gnu();
                header.set_size(bytes.len() as u64);
                header.set_mode(0o644);
                header.set_cksum();
                tar.append_data(&mut header, name, *bytes).expect("member");
            }
            tar.into_inner().expect("tar").finish().expect("gzip")
        }
    }
}

fn release_of(format: Format, members: &[(&str, &[u8])]) -> Release {
    let (executable, bytes) = script();
    let archive = archive(format, members);
    let extension = if format == Format::Zip {
        "zip"
    } else {
        "tar.gz"
    };
    Release {
        pin: Pin {
            name: NAME,
            version: VERSION,
            repository: "example/fake",
            release: "v9.9.9",
            assets: &[],
            superseded: &[],
        },
        asset: Asset {
            platform: ("test", "test"),
            filename: leak(format!("{NAME}-{VERSION}.{extension}")),
            sha256: leak(unpack::sha256(&archive[..]).expect("digest")),
            executable_sha256: leak(unpack::sha256(&bytes[..]).expect("digest")),
        },
        executable,
        archive,
    }
}

/// The release as published: the executable in a directory, beside a file that is not.
fn release(format: Format) -> Release {
    let (executable, bytes) = script();
    let member = format!("dist/{executable}");
    release_of(
        format,
        &[(member.as_str(), &bytes), ("dist/README.md", b"# fake\n")],
    )
}

struct Fixture {
    _directory: tempfile::TempDir,
    root: PathBuf,
    cache: PathBuf,
}

fn fixture() -> Fixture {
    let directory = tempfile::tempdir().expect("directory");
    let base = dunce::canonicalize(directory.path()).expect("canonical");
    let root = base.join("repository");
    std::fs::create_dir(&root).expect("repository");
    Fixture {
        _directory: directory,
        root,
        cache: base.join("cache"),
    }
}

/// Provisioning into the fixture's approved external cache.
fn provisioning(fixture: &Fixture, allow_download: bool, network: Network) -> Provisioning {
    Provisioning {
        overrides: Overrides::default(),
        cache: CacheSettings {
            cache_dir: Some(fixture.cache.clone()),
            approved_external: Some(fixture.cache.clone()),
        },
        allow_download,
        network,
        notices: Notices::to(|_| {}),
    }
}

/// Notices that keep each line for the test to read.
fn heard() -> (Notices, Arc<Mutex<Vec<String>>>) {
    let lines = Arc::new(Mutex::new(Vec::new()));
    let kept = lines.clone();
    let notices = Notices::to(move |line| kept.lock().expect("notices").push(line.to_owned()));
    (notices, lines)
}

/// A network no test reaches: nothing listens on port 9 of the loopback.
fn offline() -> Network {
    Network::platform("https://127.0.0.1:9")
}

fn run(release: &Release, root: &Path, provisioning: &Provisioning) -> Result<PathBuf, Fault> {
    provision(
        &release.pin,
        &release.asset,
        &release.executable,
        root,
        provisioning,
        &Cancel::new(),
    )
}

fn engine_directory(cache: &Path) -> PathBuf {
    cache.join(NAME).join(VERSION)
}

/// The names in the engine's cache directory, sorted.
fn cached(cache: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(engine_directory(cache))
        .map(|entries| {
            entries
                .flatten()
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names
}

fn seed(release: &Release, cache: &Path, bytes: &[u8]) {
    let directory = engine_directory(cache);
    std::fs::create_dir_all(&directory).expect("cache");
    std::fs::write(directory.join(release.asset.filename), bytes).expect("archive");
}

fn sorted(mut names: Vec<String>) -> Vec<String> {
    names.sort();
    names
}

#[test]
fn a_cached_zip_is_verified_and_only_its_executable_unpacked() {
    let fixture = fixture();
    let release = release(Format::Zip);
    seed(&release, &fixture.cache, &release.archive);
    let settings = provisioning(&fixture, false, offline());
    let executable = run(&release, &fixture.root, &settings).expect("provisioned");
    assert_eq!(
        executable,
        engine_directory(&fixture.cache).join(&release.executable)
    );
    // Nothing else of the archive, and no partial file, is left beside it.
    assert_eq!(
        cached(&fixture.cache),
        sorted(vec![
            release.asset.filename.to_owned(),
            release.executable.clone()
        ])
    );
    // A second run uses the cached executable after checking its digest.
    assert_eq!(run(&release, &fixture.root, &settings), Ok(executable));
}

#[test]
fn a_cached_tarball_is_verified_and_its_executable_made_runnable() {
    let fixture = fixture();
    let release = release(Format::TarGz);
    seed(&release, &fixture.cache, &release.archive);
    let settings = provisioning(&fixture, false, offline());
    // The version check runs the executable, so on Unix it has to be executable.
    let executable = run(&release, &fixture.root, &settings).expect("provisioned");
    assert_eq!(
        cached(&fixture.cache),
        sorted(vec![
            release.asset.filename.to_owned(),
            release.executable.clone()
        ])
    );
    assert!(executable.is_file());
}

#[test]
fn a_tampered_archive_is_refused_and_nothing_is_unpacked() {
    let fixture = fixture();
    let release = release(Format::Zip);
    let mut tampered = release.archive.clone();
    tampered.push(0);
    seed(&release, &fixture.cache, &tampered);
    let settings = provisioning(&fixture, false, offline());
    let refused = run(&release, &fixture.root, &settings).expect_err("tampered");
    assert_eq!(
        refused,
        Fault::Failed(format!(
            "SHA-256 mismatch for cached {}: expected {}, got {}",
            release.asset.filename,
            release.asset.sha256,
            unpack::sha256(&tampered[..]).expect("digest")
        ))
    );
    assert_eq!(cached(&fixture.cache), [release.asset.filename]);
}

#[test]
fn without_downloads_a_missing_archive_is_refused_with_its_path() {
    let fixture = fixture();
    let release = release(Format::Zip);
    let settings = provisioning(&fixture, false, offline());
    let refused = run(&release, &fixture.root, &settings).expect_err("not cached");
    let archive = engine_directory(&fixture.cache).join(release.asset.filename);
    assert_eq!(
        refused,
        Fault::Failed(format!(
            "verified archive for fake 9.9.9 is not cached at {}",
            archive.display()
        ))
    );
    assert!(!engine_directory(&fixture.cache).exists());
}

#[test]
fn an_executable_that_does_not_match_its_pin_never_takes_the_cached_name() {
    let fixture = fixture();
    let mut release = release(Format::Zip);
    release.asset.executable_sha256 = leak("0".repeat(64));
    seed(&release, &fixture.cache, &release.archive);
    let settings = provisioning(&fixture, false, offline());
    let refused = run(&release, &fixture.root, &settings).expect_err("mismatch");
    let destination = engine_directory(&fixture.cache).join(&release.executable);
    assert_eq!(
        refused,
        Fault::Failed(format!(
            "SHA-256 mismatch for extracted executable at {}",
            destination.display()
        ))
    );
    assert_eq!(cached(&fixture.cache), [release.asset.filename]);
}

#[test]
fn a_cached_executable_that_was_replaced_is_refused() {
    let fixture = fixture();
    let release = release(Format::Zip);
    seed(&release, &fixture.cache, &release.archive);
    let settings = provisioning(&fixture, false, offline());
    let executable = run(&release, &fixture.root, &settings).expect("provisioned");
    std::fs::write(&executable, b"replaced").expect("replace");
    assert_eq!(
        run(&release, &fixture.root, &settings),
        Err(Fault::Failed(format!(
            "SHA-256 mismatch for cached executable at {}",
            executable.display()
        )))
    );
}

#[test]
fn a_cached_build_the_pin_superseded_is_replaced_from_the_archive() {
    let fixture = fixture();
    let mut release = release(Format::TarGz);
    seed(&release, &fixture.cache, &release.archive);
    let settings = provisioning(&fixture, false, offline());
    let executable = run(&release, &fixture.root, &settings).expect("provisioned");
    let (_, pinned) = script();
    // An earlier release's build of the same version, under the executable's name.
    let earlier = b"an earlier build".as_slice();
    std::fs::write(&executable, earlier).expect("earlier build");
    let earlier_digest = leak(unpack::sha256(earlier).expect("digest"));
    release.pin.superseded = Box::leak(vec![earlier_digest].into_boxed_slice());
    assert_eq!(
        run(&release, &fixture.root, &settings),
        Ok(executable.clone())
    );
    assert_eq!(std::fs::read(&executable).expect("executable"), pinned);
    assert_eq!(
        cached(&fixture.cache),
        sorted(vec![
            release.asset.filename.to_owned(),
            release.executable.clone()
        ])
    );
}

#[test]
fn an_archive_must_carry_exactly_one_executable() {
    let (executable, bytes) = script();
    let first = format!("one/{executable}");
    let second = format!("two/{executable}");
    for format in [Format::Zip, Format::TarGz] {
        for (members, count) in [
            (vec![("dist/README.md", &b"# fake\n"[..])], 0),
            (
                vec![(first.as_str(), &bytes[..]), (second.as_str(), &bytes[..])],
                2,
            ),
        ] {
            let fixture = fixture();
            let release = release_of(format, &members);
            seed(&release, &fixture.cache, &release.archive);
            let settings = provisioning(&fixture, false, offline());
            assert_eq!(
                run(&release, &fixture.root, &settings),
                Err(Fault::Failed(format!(
                    "{} contains {count} copies of {executable}",
                    release.asset.filename
                )))
            );
            assert_eq!(cached(&fixture.cache), [release.asset.filename]);
        }
    }
}

#[test]
fn the_project_cache_is_used_only_when_git_ignores_it() {
    let fixture = fixture();
    let output = git::run(&fixture.root, &["init", "-q"], None, &Cancel::new()).expect("git");
    assert!(output.success());
    let release = release(Format::Zip);
    let cache = fixture.root.join(".cache").join("release-kit");
    seed(&release, &cache, &release.archive);
    let settings = Provisioning {
        cache: CacheSettings::default(),
        ..provisioning(&fixture, false, offline())
    };
    assert_eq!(
        run(&release, &fixture.root, &settings),
        Err(Fault::failed(
            "ignore the project-local release-kit cache before provisioning engines"
        ))
    );
    std::fs::write(fixture.root.join(".gitignore"), ".cache/\n").expect("ignore");
    assert_eq!(
        run(&release, &fixture.root, &settings),
        Ok(engine_directory(&cache).join(&release.executable))
    );
}

// The release host: HTTPS under a certificate authority of the test's own.

struct Server {
    origin: String,
    /// The certificate authority's certificate, DER.
    root: Vec<u8>,
    /// The request line of every request, in order.
    requests: Arc<Mutex<Vec<String>>>,
}

/// Serve `files`, each a path and its body, on the loopback; any other path is a 404. A
/// path listed more than once answers its requests with each body in turn, and every
/// later request with the last.
fn https_server(files: Vec<(String, Vec<u8>)>) -> Server {
    use rcgen::{
        BasicConstraints, CertificateParams, DnType, ExtendedKeyUsagePurpose, IsCa, Issuer,
        KeyPair, KeyUsagePurpose,
    };
    let authority_key = KeyPair::generate().expect("key");
    let mut authority = CertificateParams::new(Vec::<String>::new()).expect("parameters");
    authority.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    authority
        .distinguished_name
        .push(DnType::CommonName, "relkit test authority");
    authority.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign];
    let authority_certificate = authority.self_signed(&authority_key).expect("authority");
    let issuer = Issuer::new(authority, authority_key);
    let key = KeyPair::generate().expect("key");
    let mut leaf = CertificateParams::new(vec!["127.0.0.1".to_owned()]).expect("parameters");
    leaf.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
    leaf.key_usages = vec![KeyUsagePurpose::DigitalSignature];
    let certificate = leaf.signed_by(&key, &issuer).expect("certificate");
    let private = rustls::pki_types::PrivateKeyDer::try_from(key.serialize_der()).expect("key");
    let config = rustls::ServerConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .expect("versions")
    .with_no_client_auth()
    .with_single_cert(vec![certificate.der().clone()], private)
    .expect("config");
    let config = Arc::new(config);
    let listener = TcpListener::bind("127.0.0.1:0").expect("listen");
    let origin = format!("https://{}", listener.local_addr().expect("address"));
    let requests = Arc::new(Mutex::new(Vec::new()));
    let seen = requests.clone();
    let files = Arc::new(files);
    // The server lives as long as the test process; a test never waits for it.
    std::thread::spawn(move || {
        for socket in listener.incoming().flatten() {
            let (config, seen, files) = (config.clone(), seen.clone(), files.clone());
            std::thread::spawn(move || {
                let connection = rustls::ServerConnection::new(config).expect("connection");
                let mut tls = rustls::StreamOwned::new(connection, socket);
                let Some(line) = request_line(&mut tls) else {
                    return;
                };
                let path = line.split(' ').nth(1).unwrap_or_default();
                let earlier = {
                    let mut seen = seen.lock().expect("requests");
                    seen.push(line.clone());
                    seen.iter()
                        .filter(|seen| seen.split(' ').nth(1) == Some(path))
                        .count()
                        - 1
                };
                let bodies: Vec<_> = files.iter().filter(|(served, _)| served == path).collect();
                let answer = bodies.get(earlier).or(bodies.last());
                let (status, body) = match answer {
                    Some((_, body)) => ("200 OK", &body[..]),
                    None => ("404 Not Found", &b""[..]),
                };
                let _ = write!(
                    tls,
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = tls.write_all(body);
                tls.conn.send_close_notify();
                let _ = tls.flush();
            });
        }
    });
    Server {
        origin,
        root: authority_certificate.der().to_vec(),
        requests,
    }
}

/// The first line of a request, its headers read past.
fn request_line(stream: &mut impl std::io::Read) -> Option<String> {
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    reader.read_line(&mut line).ok()?;
    let mut header = String::new();
    while reader.read_line(&mut header).is_ok_and(|read| read > 2) {
        header.clear();
    }
    Some(line.trim_end().to_owned())
}

/// An HTTP proxy that tunnels `CONNECT` and records each request line.
fn connect_proxy() -> (String, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("listen");
    let address = format!("http://{}", listener.local_addr().expect("address"));
    let requests = Arc::new(Mutex::new(Vec::new()));
    let seen = requests.clone();
    std::thread::spawn(move || {
        for mut client in listener.incoming().flatten() {
            let seen = seen.clone();
            std::thread::spawn(move || {
                let Some(line) = request_line(&mut client) else {
                    return;
                };
                seen.lock().expect("requests").push(line.clone());
                let mut parts = line.split(' ');
                let (method, target) = (parts.next(), parts.next().unwrap_or_default());
                let upstream = match (method, TcpStream::connect(target)) {
                    (Some("CONNECT"), Ok(upstream)) => upstream,
                    _ => {
                        let _ = client.write_all(b"HTTP/1.1 502 Bad Gateway\r\n\r\n");
                        return;
                    }
                };
                let _ = client.write_all(b"HTTP/1.1 200 Connection established\r\n\r\n");
                let (mut client_reader, mut upstream_writer) = (
                    client.try_clone().expect("client"),
                    upstream.try_clone().expect("upstream"),
                );
                let forward = std::thread::spawn(move || {
                    let _ = std::io::copy(&mut client_reader, &mut upstream_writer);
                    let _ = upstream_writer.shutdown(Shutdown::Write);
                });
                let (mut upstream, mut client) = (upstream, client);
                let _ = std::io::copy(&mut upstream, &mut client);
                let _ = client.shutdown(Shutdown::Write);
                let _ = forward.join();
            });
        }
    });
    (address, requests)
}

/// A loopback address nothing listens on.
fn closed_port() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("listen");
    let address = listener.local_addr().expect("address");
    drop(listener);
    format!("http://{address}")
}

fn published(release: &Release, body: Vec<u8>) -> Server {
    https_server(vec![(release.pin.asset_path(&release.asset), body)])
}

fn requests(server: &Server) -> Vec<String> {
    server.requests.lock().expect("requests").clone()
}

#[test]
fn a_missing_archive_is_downloaded_from_its_release_path_and_verified() {
    let fixture = fixture();
    let release = release(Format::TarGz);
    let server = published(&release, release.archive.clone());
    let network = Network::local(&server.origin, server.root.clone(), None);
    let settings = provisioning(&fixture, true, network);
    let executable = run(&release, &fixture.root, &settings).expect("provisioned");
    assert_eq!(
        requests(&server),
        ["GET /example/fake/releases/download/v9.9.9/fake-9.9.9.tar.gz HTTP/1.1"]
    );
    assert_eq!(
        std::fs::read(engine_directory(&fixture.cache).join(release.asset.filename))
            .expect("archive"),
        release.archive
    );
    assert_eq!(
        cached(&fixture.cache),
        sorted(vec![
            release.asset.filename.to_owned(),
            release.executable.clone()
        ])
    );
    // The archive is cached now: no second download.
    assert_eq!(run(&release, &fixture.root, &settings), Ok(executable));
    assert_eq!(requests(&server).len(), 1);
}

#[test]
fn a_download_that_does_not_match_its_pin_is_discarded() {
    let fixture = fixture();
    let release = release(Format::Zip);
    let mut tampered = release.archive.clone();
    tampered.push(0);
    let server = published(&release, tampered.clone());
    let network = Network::local(&server.origin, server.root.clone(), None);
    let (notices, lines) = heard();
    let settings = Provisioning {
        notices,
        ..provisioning(&fixture, true, network)
    };
    let mismatch = format!(
        "SHA-256 mismatch for {}: expected {}, got {}",
        release.asset.filename,
        release.asset.sha256,
        unpack::sha256(&tampered[..]).expect("digest")
    );
    let received = format!("received {} bytes from 127.0.0.1", tampered.len());
    assert_eq!(
        run(&release, &fixture.root, &settings),
        Err(Fault::Failed(format!(
            "{mismatch} ({received}; the last of 3 attempts)"
        )))
    );
    assert_eq!(requests(&server).len(), 3);
    // The two attempts another followed are reported; the third is the refusal.
    assert_eq!(
        lines.lock().expect("notices").clone(),
        [
            format!(
                "download of fake-9.9.9.zip, attempt 1 of 3, failed: {mismatch} ({received}); \
                 trying again in 1s"
            ),
            format!(
                "download of fake-9.9.9.zip, attempt 2 of 3, failed: {mismatch} ({received}); \
                 trying again in 2s"
            ),
        ]
    );
    // Neither the archive nor its partial download is kept.
    assert_eq!(cached(&fixture.cache), Vec::<String>::new());
}

#[test]
fn a_download_that_does_not_match_its_pin_is_tried_again() {
    let fixture = fixture();
    let release = release(Format::Zip);
    let mut tampered = release.archive.clone();
    tampered.push(0);
    let path = release.pin.asset_path(&release.asset);
    let server = https_server(vec![
        (path.clone(), tampered.clone()),
        (path, release.archive.clone()),
    ]);
    let network = Network::local(&server.origin, server.root.clone(), None);
    let (notices, lines) = heard();
    let settings = Provisioning {
        notices,
        ..provisioning(&fixture, true, network)
    };
    run(&release, &fixture.root, &settings).expect("provisioned");
    assert_eq!(requests(&server).len(), 2);
    assert_eq!(
        lines.lock().expect("notices").clone(),
        [format!(
            "download of fake-9.9.9.zip, attempt 1 of 3, failed: SHA-256 mismatch for \
             fake-9.9.9.zip: expected {}, got {} (received {} bytes from 127.0.0.1); trying \
             again in 1s",
            release.asset.sha256,
            unpack::sha256(&tampered[..]).expect("digest"),
            tampered.len()
        )]
    );
    assert_eq!(
        std::fs::read(engine_directory(&fixture.cache).join(release.asset.filename))
            .expect("archive"),
        release.archive
    );
    assert_eq!(
        cached(&fixture.cache),
        sorted(vec![
            release.asset.filename.to_owned(),
            release.executable.clone()
        ])
    );
}

#[test]
fn a_host_the_operating_system_does_not_trust_is_refused() {
    let fixture = fixture();
    let release = release(Format::Zip);
    let server = published(&release, release.archive.clone());
    // The same server, checked by the platform's verifier instead of the test's root.
    let settings = provisioning(&fixture, true, Network::platform(&server.origin));
    let refused = run(&release, &fixture.root, &settings)
        .expect_err("untrusted")
        .to_string();
    assert!(
        refused.contains("the server's TLS certificate is not trusted"),
        "{refused}"
    );
    assert!(refused.contains("set HTTPS_PROXY"), "{refused}");
    assert!(requests(&server).is_empty(), "no request was sent");
    assert_eq!(cached(&fixture.cache), Vec::<String>::new());
}

#[test]
fn an_error_status_is_refused_by_its_code() {
    let fixture = fixture();
    let release = release(Format::Zip);
    let server = https_server(Vec::new());
    let network = Network::local(&server.origin, server.root.clone(), None);
    let settings = provisioning(&fixture, true, network);
    let refused = run(&release, &fixture.root, &settings)
        .expect_err("not found")
        .to_string();
    let url = format!(
        "{}/example/fake/releases/download/v9.9.9/fake-9.9.9.zip",
        server.origin
    );
    assert!(
        refused.starts_with(&format!(
            "could not download {url}: the server answered HTTP 404"
        )),
        "{refused}"
    );
    assert_eq!(cached(&fixture.cache), Vec::<String>::new());
}

#[test]
fn the_download_goes_through_the_proxy() {
    let fixture = fixture();
    let release = release(Format::Zip);
    let server = published(&release, release.archive.clone());
    let (proxy, tunnelled) = connect_proxy();
    let proxy = ureq::Proxy::new(&proxy).expect("proxy");
    let network = Network::local(&server.origin, server.root.clone(), Some(proxy));
    let settings = provisioning(&fixture, true, network);
    run(&release, &fixture.root, &settings).expect("provisioned");
    let host = server.origin.trim_start_matches("https://");
    assert_eq!(
        tunnelled.lock().expect("requests").clone(),
        [format!("CONNECT {host} HTTP/1.1")]
    );
    assert_eq!(requests(&server).len(), 1);
}

#[test]
fn a_proxy_that_cannot_be_reached_is_named_with_the_setting_to_check() {
    let fixture = fixture();
    let release = release(Format::Zip);
    let server = published(&release, release.archive.clone());
    let proxy = closed_port();
    // A user name and password in the proxy's URL never reach the message.
    let with_credentials = proxy.replacen("http://", "http://someone:Pa55word@", 1);
    let network = Network::local(
        &server.origin,
        server.root.clone(),
        Some(ureq::Proxy::new(&with_credentials).expect("proxy")),
    );
    let settings = provisioning(&fixture, true, network);
    let refused = run(&release, &fixture.root, &settings)
        .expect_err("refused")
        .to_string();
    assert!(
        refused.contains(&format!("through the proxy {proxy}: ")),
        "{refused}"
    );
    assert!(!refused.contains("someone"), "{refused}");
    assert!(!refused.contains("Pa55word"), "{refused}");
    assert!(refused.contains("HTTPS_PROXY"), "{refused}");
    assert!(requests(&server).is_empty());
}

#[test]
fn an_external_cache_is_written_only_at_its_approved_path() {
    let fixture = fixture();
    let release = release(Format::Zip);
    let server = published(&release, release.archive.clone());
    let network = Network::local(&server.origin, server.root.clone(), None);
    let mut settings = provisioning(&fixture, true, network);
    settings.cache.approved_external = None;
    let refused = run(&release, &fixture.root, &settings)
        .expect_err("unapproved")
        .to_string();
    assert!(
        refused.starts_with("external cache writes need explicit approval"),
        "{refused}"
    );
    assert!(requests(&server).is_empty());
    assert!(!fixture.cache.exists());
}

//! A local release mirror: plain HTTP on 127.0.0.1, serving the files of one directory
//! by name, as `RELKIT_DOWNLOAD_URL` names a mirror of the release's downloads.
//!
//! It listens on a port the system picks, answers each connection on a thread of its
//! own and closes it after one response, and stops when dropped. Each file can be made
//! to misbehave as a network does ([`Behaviour`]), and every request is logged with the
//! status it got, so a case can tell how often a client tried.

use std::collections::HashMap;
use std::io::{self, BufRead, BufReader, Write};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use crate::pack::{self, Packed};

/// How the mirror answers for one file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Behaviour {
    /// The file's bytes: the default.
    Serve,
    /// 404, as for a file the directory does not hold.
    NotFound,
    /// 500 for the next this many requests, then the file.
    FailFirst(u32),
    /// The full length announced, only this many bytes sent, then the connection closed.
    Truncate(usize),
    /// The full length announced, only this many bytes sent, then the connection held
    /// open without a byte more until the mirror stops, as a stalled download is.
    Stall(usize),
    /// The file after a pause before the response's head.
    Pause(Duration),
    /// These bytes instead of the file's.
    Replace(Vec<u8>),
}

/// One request the mirror answered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub method: String,
    /// The requested file's name, without the leading `/`.
    pub file: String,
    pub status: u16,
}

struct State {
    directory: PathBuf,
    behaviours: Mutex<HashMap<String, Behaviour>>,
    /// Requests seen per file, for [`Behaviour::FailFirst`].
    counts: Mutex<HashMap<String, u32>>,
    log: Mutex<Vec<Request>>,
    echo: AtomicBool,
    stopping: AtomicBool,
}

/// A running mirror.
pub struct Mirror {
    address: SocketAddr,
    state: Arc<State>,
    accept: Option<JoinHandle<()>>,
}

impl Mirror {
    /// Serve `directory` on a free port of 127.0.0.1.
    pub fn serve(directory: &Path) -> io::Result<Mirror> {
        let listener = TcpListener::bind(("127.0.0.1", 0))?;
        let address = listener.local_addr()?;
        let state = Arc::new(State {
            directory: directory.to_path_buf(),
            behaviours: Mutex::new(HashMap::new()),
            counts: Mutex::new(HashMap::new()),
            log: Mutex::new(Vec::new()),
            echo: AtomicBool::new(false),
            stopping: AtomicBool::new(false),
        });
        let shared = Arc::clone(&state);
        let accept = std::thread::spawn(move || {
            for stream in listener.incoming() {
                if shared.stopping.load(Ordering::SeqCst) {
                    break;
                }
                let Ok(stream) = stream else { continue };
                let state = Arc::clone(&shared);
                std::thread::spawn(move || {
                    let _ = answer(stream, &state);
                });
            }
        });
        Ok(Mirror {
            address,
            state,
            accept: Some(accept),
        })
    }

    /// The base address to set `RELKIT_DOWNLOAD_URL` to: files are at `<url>/<name>`.
    pub fn url(&self) -> String {
        format!("http://{}", self.address)
    }

    /// Answer requests for `file` as `behaviour` says from now on; a count of failures
    /// starts with the next request.
    pub fn set(&self, file: &str, behaviour: Behaviour) {
        lock(&self.state.counts).remove(file);
        lock(&self.state.behaviours).insert(file.to_owned(), behaviour);
    }

    /// Every request answered so far, in order.
    pub fn requests(&self) -> Vec<Request> {
        lock(&self.state.log).clone()
    }

    /// Also write each request to standard error as it is answered.
    pub fn echo(&self, on: bool) {
        self.state.echo.store(on, Ordering::SeqCst);
    }
}

impl Drop for Mirror {
    fn drop(&mut self) {
        self.state.stopping.store(true, Ordering::SeqCst);
        // Wake the accepting thread so it sees the flag.
        let _ = TcpStream::connect(self.address);
        if let Some(accept) = self.accept.take() {
            let _ = accept.join();
        }
    }
}

/// The mirror a case runs against: the relkit under test packed for this host, served
/// with its `sha256.sum` for the case's lifetime.
pub struct Served {
    pub mirror: Mirror,
    pub packed: Packed,
}

impl Served {
    /// Pack `relkit` into `directory` and serve it.
    pub fn start(relkit: &Path, directory: &Path) -> Result<Served, String> {
        Served::start_with_readme(relkit, directory, pack::README)
    }

    /// [`Served::start`] with `readme` in the archive: a release of the same relkit
    /// whose archive has another digest.
    pub fn start_with_readme(
        relkit: &Path,
        directory: &Path,
        readme: &[u8],
    ) -> Result<Served, String> {
        let packed = pack::pack_with_readme(relkit, &pack::host_target(), directory, readme)?;
        pack::write_sums(directory, std::slice::from_ref(&packed))?;
        let mirror = Mirror::serve(directory)
            .map_err(|error| format!("cannot start the release mirror: {error}"))?;
        Ok(Served { mirror, packed })
    }

    /// The value of a placeholder the mirror provides: `${mirror}` (its address, for
    /// `RELKIT_DOWNLOAD_URL`), `${archive}`, `${archive_size}` and `${archive_sha256}`
    /// (the packed archive for this host, as a pin names it).
    pub fn placeholder(&self, name: &str) -> Option<String> {
        match name {
            "mirror" => Some(self.mirror.url()),
            "archive" => Some(self.packed.file.clone()),
            "archive_size" => Some(self.packed.size.to_string()),
            "archive_sha256" => Some(self.packed.sha256.clone()),
            _ => None,
        }
    }
}

/// The placeholders [`Served::placeholder`] answers.
pub const PLACEHOLDERS: [&str; 4] = ["mirror", "archive", "archive_size", "archive_sha256"];

/// The README of the second release's archive, which gives it another digest.
pub const NEXT_README: &[u8] =
    b"# relkit\n\nPacked by the conformance suite as the next release.\n";

/// The placeholders of the second release of `fixture.next_release`: each names for it
/// what the placeholder without `next_` names for the first.
pub const NEXT_PLACEHOLDERS: [&str; 4] = [
    "next_mirror",
    "next_archive",
    "next_archive_size",
    "next_archive_sha256",
];

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Read one request and answer it.
fn answer(stream: TcpStream, state: &State) -> io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(30)))?;
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut request_line = String::new();
    reader.read_line(&mut request_line)?;
    // The headers are read and ignored; the mirror answers by path alone.
    let mut header = String::new();
    while reader.read_line(&mut header)? > 0 && header != "\r\n" && header != "\n" {
        header.clear();
    }
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or_default().to_owned();
    let target = parts.next().unwrap_or_default();
    let file = target
        .strip_prefix('/')
        .unwrap_or(target)
        .split(['?', '#'])
        .next()
        .unwrap_or_default()
        .to_owned();
    let behaviour = lock(&state.behaviours)
        .get(&file)
        .cloned()
        .unwrap_or(Behaviour::Serve);
    let stall = matches!(behaviour, Behaviour::Stall(_));
    let seen = {
        let mut counts = lock(&state.counts);
        let count = counts.entry(file.clone()).or_insert(0);
        *count += 1;
        *count
    };
    let plain = !file.is_empty()
        && !file.starts_with('.')
        && !file.contains(['/', '\\', ':'])
        && file != "..";
    let bytes = if plain {
        std::fs::read(state.directory.join(&file)).ok()
    } else {
        None
    };

    let (status, body, sent) = match (&method[..], behaviour, bytes) {
        ("GET" | "HEAD", Behaviour::NotFound, _) | ("GET" | "HEAD", _, None) => {
            (404, b"not found\n".to_vec(), None)
        }
        ("GET" | "HEAD", Behaviour::FailFirst(failures), _) if seen <= failures => {
            (500, b"failing on purpose\n".to_vec(), None)
        }
        ("GET" | "HEAD", Behaviour::Truncate(keep) | Behaviour::Stall(keep), Some(bytes)) => {
            let keep = keep.min(bytes.len());
            (200, bytes, Some(keep))
        }
        ("GET" | "HEAD", Behaviour::Pause(pause), Some(bytes)) => {
            std::thread::sleep(pause);
            (200, bytes, None)
        }
        ("GET" | "HEAD", Behaviour::Replace(other), Some(_)) => (200, other, None),
        ("GET" | "HEAD", _, Some(bytes)) => (200, bytes, None),
        _ => (405, b"method not allowed\n".to_vec(), None),
    };
    lock(&state.log).push(Request {
        method: method.clone(),
        file: file.clone(),
        status,
    });
    if state.echo.load(Ordering::SeqCst) {
        eprintln!("relkit-mirror: {method} /{file} {status}");
    }
    let reason = match status {
        200 => "OK",
        404 => "Not Found",
        405 => "Method Not Allowed",
        _ => "Internal Server Error",
    };
    let mut stream = stream;
    write!(
        stream,
        "HTTP/1.1 {status} {reason}\r\nContent-Length: {}\r\nContent-Type: application/octet-stream\r\nConnection: close\r\n\r\n",
        body.len()
    )?;
    if method != "HEAD" {
        let end = sent.unwrap_or(body.len());
        stream.write_all(&body[..end])?;
    }
    stream.flush()?;
    if stall && status == 200 {
        while !state.stopping.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(50));
        }
    }
    stream.shutdown(Shutdown::Both)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;
    use std::time::Instant;

    /// A GET over a fresh connection: the status and the body as far as it came.
    fn get(mirror: &Mirror, file: &str) -> (u16, Option<usize>, Vec<u8>) {
        let mut stream = TcpStream::connect(mirror.address).expect("connect");
        write!(stream, "GET /{file} HTTP/1.1\r\nHost: mirror\r\n\r\n").expect("request");
        let mut response = Vec::new();
        stream.read_to_end(&mut response).expect("response");
        let split = response
            .windows(4)
            .position(|window| window == b"\r\n\r\n")
            .expect("a head");
        let head = String::from_utf8_lossy(&response[..split]).into_owned();
        let status = head[9..12].parse().expect("status");
        let length = head
            .lines()
            .find_map(|line| line.strip_prefix("Content-Length: "))
            .map(|value| value.parse().expect("length"));
        (status, length, response[split + 4..].to_vec())
    }

    fn mirror() -> (tempfile::TempDir, Mirror) {
        let directory = tempfile::tempdir().expect("directory");
        std::fs::write(directory.path().join("relkit-t.zip"), b"archive bytes").expect("file");
        let mirror = Mirror::serve(directory.path()).expect("serve");
        (directory, mirror)
    }

    #[test]
    fn a_file_is_served_by_name_and_anything_else_is_not_found() {
        let (_directory, mirror) = mirror();
        assert!(mirror.url().starts_with("http://127.0.0.1:"));

        assert_eq!(
            get(&mirror, "relkit-t.zip"),
            (200, Some(13), b"archive bytes".to_vec())
        );
        assert_eq!(get(&mirror, "missing.zip").0, 404);
        assert_eq!(get(&mirror, "../relkit-t.zip").0, 404);
        assert_eq!(get(&mirror, "").0, 404);
        let files: Vec<(String, u16)> = mirror
            .requests()
            .into_iter()
            .map(|request| (request.file, request.status))
            .collect();
        assert_eq!(
            files,
            [
                ("relkit-t.zip".to_owned(), 200),
                ("missing.zip".to_owned(), 404),
                ("../relkit-t.zip".to_owned(), 404),
                (String::new(), 404),
            ]
        );
    }

    #[test]
    fn each_behaviour_answers_as_its_network_would() {
        let (_directory, mirror) = mirror();
        let file = "relkit-t.zip";

        mirror.set(file, Behaviour::FailFirst(2));
        assert_eq!(get(&mirror, file).0, 500);
        assert_eq!(get(&mirror, file).0, 500);
        assert_eq!(get(&mirror, file).0, 200);

        mirror.set(file, Behaviour::Truncate(4));
        assert_eq!(get(&mirror, file), (200, Some(13), b"arch".to_vec()));

        mirror.set(file, Behaviour::Replace(b"other bytes!!".to_vec()));
        assert_eq!(
            get(&mirror, file),
            (200, Some(13), b"other bytes!!".to_vec())
        );

        mirror.set(file, Behaviour::NotFound);
        assert_eq!(get(&mirror, file).0, 404);

        mirror.set(file, Behaviour::Pause(Duration::from_millis(300)));
        let started = Instant::now();
        assert_eq!(get(&mirror, file).0, 200);
        assert!(started.elapsed() >= Duration::from_millis(300));

        assert_eq!(mirror.requests().len(), 7);
    }
}

//! Fetching an engine's release archive over HTTPS.
//!
//! The server's certificate is checked by the operating system's verifier, so a root
//! certificate an organisation installs there is trusted as every other program on the
//! machine trusts it. The proxy comes from the environment only, as `HTTPS_PROXY`,
//! `HTTP_PROXY`, `ALL_PROXY` and `NO_PROXY` set it, on every platform; a proxy set only
//! in the Windows system settings is not read.

use std::io::{Read, Write};
use std::sync::Arc;
use std::time::{Duration, Instant};

use ureq::tls::{RootCerts, TlsConfig};
use ureq::{Agent, Proxy, ResponseExt};

use crate::fault::Fault;
use crate::process::Cancel;

/// How many times a download is tried.
pub const ATTEMPTS: u64 = 3;
/// The host every pinned release is published on.
const RELEASE_HOST: &str = "https://github.com";
/// How long connecting, the response's head and each read of its body may take: what
/// the reference allows each network operation.
const NETWORK_TIMEOUT: Duration = Duration::from_secs(120);
/// The largest archive relkit accepts. The pinned archives are a few megabytes; the
/// bound keeps a misbehaving server from filling the disk before the digest is checked.
const ARCHIVE_LIMIT: u64 = 256 * 1024 * 1024;
const USER_AGENT: &str = "release-kit";

/// Where release archives come from and how the connection to it is checked.
#[derive(Debug, Clone)]
pub struct Network {
    origin: String,
    roots: Roots,
    proxy: Option<Proxy>,
    /// Refuse a plain `http://` address, and a redirect to one.
    https_only: bool,
}

#[derive(Debug, Clone)]
enum Roots {
    /// The operating system's certificate verifier.
    Platform,
    /// Only these roots: a test's own certificate authority.
    #[cfg(test)]
    Only(Vec<ureq::tls::Certificate<'static>>),
}

impl Network {
    /// The release host, the operating system's verifier and the environment's proxy.
    pub fn from_env() -> Network {
        Network {
            origin: RELEASE_HOST.to_owned(),
            roots: Roots::Platform,
            proxy: Proxy::try_from_env(),
            https_only: true,
        }
    }

    /// This network, also reaching plain `http://` addresses: for a download whose size
    /// and digest are checked against a pin, which the transport cannot change, such as
    /// a local mirror `RELKIT_DOWNLOAD_URL` names.
    pub fn allowing_http(self) -> Network {
        Network {
            https_only: false,
            ..self
        }
    }

    /// A test's release host at `origin`, trusted by the certificate authority `root`
    /// alone, reached directly or through `proxy`.
    #[cfg(test)]
    pub fn local(origin: &str, root: Vec<u8>, proxy: Option<Proxy>) -> Network {
        Network {
            origin: origin.to_owned(),
            roots: Roots::Only(vec![ureq::tls::Certificate::from_der(&root).to_owned()]),
            proxy,
            https_only: true,
        }
    }

    /// A test's release host at `origin`, checked by the operating system's verifier.
    #[cfg(test)]
    pub fn platform(origin: &str) -> Network {
        Network {
            origin: origin.to_owned(),
            roots: Roots::Platform,
            proxy: None,
            https_only: true,
        }
    }

    /// The address of `path` on the release host.
    pub fn url(&self, path: &str) -> String {
        format!("{}{path}", self.origin)
    }

    fn agent(&self) -> Agent {
        let roots = match &self.roots {
            Roots::Platform => RootCerts::PlatformVerifier,
            #[cfg(test)]
            Roots::Only(certificates) => RootCerts::new_with_certs(certificates),
        };
        Agent::config_builder()
            .tls_config(
                TlsConfig::builder()
                    .root_certs(roots)
                    .unversioned_rustls_crypto_provider(Arc::new(
                        rustls::crypto::ring::default_provider(),
                    ))
                    .build(),
            )
            .proxy(self.proxy.clone())
            .https_only(self.https_only)
            .user_agent(USER_AGENT)
            .timeout_connect(Some(NETWORK_TIMEOUT))
            .timeout_recv_response(Some(NETWORK_TIMEOUT))
            .timeout_per_read(Some(NETWORK_TIMEOUT))
            .build()
            .new_agent()
    }

    /// Write the body at `url` into `output`, noting in `received` what arrived. A
    /// failure names the address, the proxy when one is used, and what to set when the
    /// network needs one.
    pub fn fetch(
        &self,
        url: &str,
        output: &mut dyn Write,
        received: &mut Received,
        cancel: &Cancel,
    ) -> Result<(), Fault> {
        self.transfer(url, output, received, cancel)
            .map_err(|failure| match failure {
                Failure::Network(error) => Fault::Failed(self.explain(url, &error)),
                Failure::Store(error) => Fault::Failed(format!("could not store {url}: {error}")),
                Failure::Interrupted => Fault::Interrupted,
            })
    }

    /// Write the body at `url` into `output`, for a caller that words a failure itself.
    /// `received` notes what arrived, whether or not the transfer succeeds.
    pub fn transfer(
        &self,
        url: &str,
        output: &mut dyn Write,
        received: &mut Received,
        cancel: &Cancel,
    ) -> Result<(), Failure> {
        received.host = url
            .parse::<ureq::http::Uri>()
            .ok()
            .and_then(|uri| uri.host().map(str::to_owned));
        // An error status is refused below as ureq would refuse it, once the host it
        // came from is known.
        let response = self
            .agent()
            .get(url)
            .config()
            .http_status_as_error(false)
            .build()
            .call()
            .map_err(Failure::Network)?;
        if let Some(host) = response.get_uri().host() {
            received.host = Some(host.to_owned());
        }
        let status = response.status();
        if status.is_client_error() || status.is_server_error() {
            return Err(Failure::Network(ureq::Error::StatusCode(status.as_u16())));
        }
        let mut body = response
            .into_body()
            .into_with_config()
            .limit(ARCHIVE_LIMIT)
            .reader();
        let mut buffer = vec![0; 64 * 1024];
        loop {
            if cancel.requested() {
                return Err(Failure::Interrupted);
            }
            let read = body
                .read(&mut buffer)
                .map_err(|error| Failure::Network(ureq::Error::Io(error)))?;
            if read == 0 {
                return Ok(());
            }
            received.bytes += read as u64;
            output.write_all(&buffer[..read]).map_err(Failure::Store)?;
        }
    }

    /// Where `url` redirects to, as its `Location` header names it, without following
    /// the redirect: such as the release `…/releases/latest` names. `None` when the
    /// answer is not a redirect.
    pub fn location(&self, url: &str) -> Result<Option<String>, Failure> {
        let response = self
            .agent()
            .get(url)
            .config()
            .max_redirects(0)
            .build()
            .call()
            .map_err(Failure::Network)?;
        if !response.status().is_redirection() {
            return Ok(None);
        }
        Ok(response
            .headers()
            .get("location")
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned))
    }

    fn explain(&self, url: &str, error: &ureq::Error) -> String {
        let via = match &self.proxy {
            Some(proxy) => format!(" through the proxy {}", shown(proxy)),
            None => String::new(),
        };
        let advice = match &self.proxy {
            Some(_) => "; check the proxy HTTPS_PROXY names, or set NO_PROXY for this host",
            None => {
                "; if this network reaches the internet through a proxy, set HTTPS_PROXY \
                 (relkit reads the proxy only from the environment)"
            }
        };
        let offline = "; or provision the engine without a download";
        if let Some(certificate) = untrusted_certificate(error) {
            return format!(
                "could not download {url}{via}: the server's TLS certificate is not trusted \
                 ({certificate}); a proxy that inspects TLS needs its root certificate in the \
                 operating system's trust store{advice}{offline}"
            );
        }
        match error {
            ureq::Error::StatusCode(code) => {
                format!("could not download {url}{via}: the server answered HTTP {code}{offline}")
            }
            ureq::Error::BodyExceedsLimit(limit) => {
                format!("could not download {url}{via}: the archive is larger than {limit} bytes")
            }
            ureq::Error::Timeout(phase) => {
                format!("could not download {url}{via}: timed out ({phase}){advice}{offline}")
            }
            other => format!("could not download {url}{via}: {other}{advice}{offline}"),
        }
    }
}

/// Why a transfer stopped.
#[derive(Debug)]
pub enum Failure {
    /// The request failed, or the response or its body did.
    Network(ureq::Error),
    /// The body could not be written where it was going.
    Store(std::io::Error),
    Interrupted,
}

/// What one transfer received: the bytes of the body and the host of the address the
/// response came from after redirects, or of the address asked for when no response
/// came. Only the host: a redirect's full address can carry signed query parameters.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Received {
    pub bytes: u64,
    pub host: Option<String>,
}

impl std::fmt::Display for Received {
    /// `received 12 bytes from github.com`.
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let unit = if self.bytes == 1 { "byte" } else { "bytes" };
        write!(formatter, "received {} {unit}", self.bytes)?;
        match &self.host {
            Some(host) => write!(formatter, " from {host}"),
            None => Ok(()),
        }
    }
}

/// Run `attempt` until it succeeds, at most [`ATTEMPTS`] times, with a pause of one and
/// then two seconds between attempts. Each attempt is given its number, from 1, and
/// returns `Err(Some(problem))` for a problem another attempt may not have, or
/// `Err(None)` for an interruption, which ends the attempts at once, as a stop
/// requested during a pause does. `retrying` hears each problem another attempt
/// follows, with the number of the attempt that had it, before the pause; the last
/// attempt's problem is returned.
pub fn retried<T, P>(
    cancel: &Cancel,
    mut attempt: impl FnMut(u64) -> Result<T, Option<P>>,
    mut retrying: impl FnMut(u64, &P),
) -> Result<T, Option<P>> {
    let mut number = 1;
    loop {
        let problem = match attempt(number) {
            Ok(value) => return Ok(value),
            Err(None) => return Err(None),
            Err(Some(problem)) => problem,
        };
        if number == ATTEMPTS {
            return Err(Some(problem));
        }
        retrying(number, &problem);
        if !pause(Duration::from_secs(number), cancel) {
            return Err(None);
        }
        number += 1;
    }
}

/// Wait `duration` unless a stop is requested first; whether the wait ran out.
fn pause(duration: Duration, cancel: &Cancel) -> bool {
    let until = Instant::now() + duration;
    while Instant::now() < until {
        if cancel.requested() {
            return false;
        }
        std::thread::sleep(Duration::from_millis(50).min(until - Instant::now()));
    }
    !cancel.requested()
}

/// What went wrong in `error`, naming neither the address nor the proxy: either may
/// carry a user name and password, and the message ends up in logs that others read.
pub fn reason(error: &ureq::Error) -> String {
    if let Some(certificate) = untrusted_certificate(error) {
        return format!("the server's TLS certificate is not trusted ({certificate})");
    }
    match error {
        ureq::Error::StatusCode(code) => format!("the server answered HTTP {code}"),
        ureq::Error::Timeout(phase) => format!("timed out ({phase})"),
        ureq::Error::BodyExceedsLimit(limit) => {
            format!("the archive is larger than {limit} bytes")
        }
        ureq::Error::HostNotFound => "the host was not found".to_owned(),
        ureq::Error::ConnectionFailed => "the connection failed".to_owned(),
        ureq::Error::Io(error) => error.to_string(),
        ureq::Error::RequireHttpsOnly(_) => "the address is not HTTPS".to_owned(),
        ureq::Error::TooManyRedirects | ureq::Error::RedirectFailed => {
            "the redirects did not lead to the file".to_owned()
        }
        _ => "the request failed".to_owned(),
    }
}

/// The proxy's address without the user name and password its URL may carry: an error
/// message ends up in logs that others read.
fn shown(proxy: &Proxy) -> String {
    let scheme = proxy.uri().scheme_str().unwrap_or("http");
    format!("{scheme}://{}:{}", proxy.host(), proxy.port())
}

/// The certificate problem behind `error`, when the TLS handshake refused the server.
fn untrusted_certificate(error: &ureq::Error) -> Option<String> {
    let ureq::Error::Io(io) = error else {
        return None;
    };
    match io.get_ref()?.downcast_ref::<rustls::Error>()? {
        rustls::Error::InvalidCertificate(certificate) => Some(format!("{certificate:?}")),
        _ => None,
    }
}

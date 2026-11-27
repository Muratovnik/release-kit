//! Fetching an engine's release archive over HTTPS.
//!
//! The server's certificate is checked by the operating system's verifier, so a root
//! certificate an organisation installs there is trusted as every other program on the
//! machine trusts it. The proxy comes from the environment only, as `HTTPS_PROXY`,
//! `HTTP_PROXY`, `ALL_PROXY` and `NO_PROXY` set it, on every platform; a proxy set only
//! in the Windows system settings is not read.

use std::io::{Read, Write};
use std::sync::Arc;
use std::time::Duration;

use ureq::tls::{RootCerts, TlsConfig};
use ureq::{Agent, Proxy};

use crate::fault::Fault;
use crate::process::Cancel;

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
        }
    }

    /// A test's release host at `origin`, checked by the operating system's verifier.
    #[cfg(test)]
    pub fn platform(origin: &str) -> Network {
        Network {
            origin: origin.to_owned(),
            roots: Roots::Platform,
            proxy: None,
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
            .https_only(true)
            .user_agent(USER_AGENT)
            .timeout_connect(Some(NETWORK_TIMEOUT))
            .timeout_recv_response(Some(NETWORK_TIMEOUT))
            .timeout_per_read(Some(NETWORK_TIMEOUT))
            .build()
            .new_agent()
    }

    /// Write the body at `url` into `output`. A failure names the address, the proxy
    /// when one is used, and what to set when the network needs one.
    pub fn fetch(&self, url: &str, output: &mut dyn Write, cancel: &Cancel) -> Result<(), Fault> {
        let failed = |error: ureq::Error| Fault::Failed(self.explain(url, &error));
        let response = self.agent().get(url).call().map_err(failed)?;
        let mut body = response
            .into_body()
            .into_with_config()
            .limit(ARCHIVE_LIMIT)
            .reader();
        let mut buffer = vec![0; 64 * 1024];
        loop {
            if cancel.requested() {
                return Err(Fault::Interrupted);
            }
            let read = body
                .read(&mut buffer)
                .map_err(|error| failed(ureq::Error::Io(error)))?;
            if read == 0 {
                return Ok(());
            }
            output
                .write_all(&buffer[..read])
                .map_err(|error| Fault::Failed(format!("could not store {url}: {error}")))?;
        }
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

//! TLS for the HTTP client. This is the only file that names `rustls`, `ring`, or
//! `webpki_roots`, so another TLS library changes nothing else. Certificates are always
//! verified: there is no switch, and there must not be one (docs/http-provider.md, TLS).

use std::ffi::OsStr;
use std::io::{self, Read, Write};
use std::sync::Arc;

use rustls::pki_types::pem::{self, PemObject};
use rustls::pki_types::{CertificateDer, ServerName};
use rustls::{ClientConfig, ClientConnection, RootCertStore, StreamOwned};

use crate::http::{HttpFail, is_timeout, unavailable};

/// Which certificates to trust, or why that is not known
#[derive(Clone)]
pub struct Client(Result<Arc<ClientConfig>, String>);

impl Client {
    /// Trust the certificates in the PEM file `ca_file`, or Mozilla's when it is `None`.
    ///
    /// An unusable file fails each fetch, since falling back would hide the mistake.
    ///
    /// # Panics
    ///
    /// Never: `ring` supports the default protocol versions.
    #[must_use]
    pub fn new(ca_file: Option<&OsStr>) -> Client {
        let roots = match ca_file {
            None => Ok(webpki_roots::TLS_SERVER_ROOTS.iter().cloned().collect()),
            Some(file) => {
                read_roots(file).map_err(|error| format!("{}: {error}", file.to_string_lossy()))
            }
        };
        Client(roots.map(|roots| {
            #[expect(
                deprecated,
                reason = "ring has no post-quantum key exchange, which is accepted"
            )]
            let provider = Arc::new(rustls::crypto::ring::default_provider());
            let mut config = ClientConfig::builder_with_provider(provider)
                .with_safe_default_protocol_versions()
                .expect("ring supports TLS 1.2 and 1.3")
                .with_root_certificates(roots)
                .with_no_client_auth();
            config.alpn_protocols = vec![b"http/1.1".to_vec()];
            Arc::new(config)
        }))
    }

    /// Whether there is a set of certificates to trust.
    pub(crate) fn ready(&self) -> Result<(), HttpFail> {
        self.config().map(|_| ())
    }

    fn config(&self) -> Result<&Arc<ClientConfig>, HttpFail> {
        let failed = |why: &String| unavailable("bad SSL_CERT_FILE", why);
        self.0.as_ref().map_err(failed)
    }

    /// Shake hands over `stream` with a server whose certificate is for `host`, a DNS name or
    /// an IP address. The result reports an end without `close_notify` as `UnexpectedEof`.
    pub(crate) fn connect<S: Read + Write>(
        &self,
        host: &str,
        mut stream: S,
    ) -> Result<impl Read + Write + use<S>, HttpFail> {
        let name = ServerName::try_from(host.to_string())
            .map_err(|_| unavailable("bad url", "no certificate can be for this host"))?;
        let mut connection = ClientConnection::new(Arc::clone(self.config()?), name)
            .map_err(|error| unavailable("tls failed", error.to_string()))?;
        while connection.is_handshaking() {
            connection
                .complete_io(&mut stream)
                .map_err(|error| unavailable(handshake_reason(&error), error.to_string()))?;
        }
        Ok(StreamOwned::new(connection, stream))
    }
}

fn read_roots(file: &OsStr) -> Result<RootCertStore, pem::Error> {
    let certificates = CertificateDer::pem_file_iter(file)?.collect::<Result<Vec<_>, _>>()?;
    let mut roots = RootCertStore::empty();
    match roots.add_parsable_certificates(certificates) {
        (0, _) => Err(pem::Error::NoItemsFound),
        _ => Ok(roots),
    }
}

fn handshake_reason(error: &io::Error) -> &'static str {
    let tls = error.get_ref().and_then(|error| error.downcast_ref());
    match tls {
        Some(rustls::Error::InvalidCertificate(_)) => "bad certificate",
        _ if is_timeout(error) => "timeout",
        _ => "tls failed",
    }
}

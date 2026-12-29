//! A TLS server on loopback that plays a script, for tests of the HTTP client. A test file
//! includes it with `#[path = "support/server.rs"] mod server;`.
#![allow(dead_code)]

use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use rustls::{ServerConfig, ServerConnection, StreamOwned};

/// The test CA, as `SSL_CERT_FILE` names it
pub const CA: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/net/ca.pem");

/// How a connection ends after the bytes of its reply
#[derive(Clone, Copy)]
pub enum End {
    /// With a TLS `close_notify`
    Close,
    /// With the TCP connection only, as an attacker can end it
    Cut,
    /// When the client leaves
    Wait,
}

/// What one connection sends once it has read a request
pub struct Reply {
    pub text: String,
    pub end: End,
    /// How long to wait before each byte. `None` sends the text at once
    pub pace: Option<Duration>,
}

impl Reply {
    pub fn new(text: impl Into<String>, end: End) -> Reply {
        Reply {
            text: text.into(),
            end,
            pace: None,
        }
    }

    pub fn ok(body: &str) -> Reply {
        let length = body.len();
        let head = format!("HTTP/1.1 200 OK\r\nContent-Length: {length}\r\n\r\n");
        Reply::new(head + body, End::Close)
    }

    pub fn redirect(status: u16, location: &str) -> Reply {
        let head = format!("HTTP/1.1 {status} Moved\r\nLocation: {location}\r\n\r\n");
        Reply::new(head, End::Close)
    }
}

/// What a client sent
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub sni: Option<String>,
    pub alpn: Option<String>,
    pub text: String,
}

pub struct Server {
    pub address: SocketAddr,
    requests: Arc<Mutex<Vec<Request>>>,
}

impl Server {
    /// Serve `replies`, one for each connection in turn, with `tests/net/{certificate}.pem`.
    pub fn start(certificate: &str, replies: Vec<Reply>) -> Server {
        Server::with_versions(certificate, rustls::ALL_VERSIONS, replies)
    }

    pub fn with_versions(
        certificate: &str,
        versions: &[&'static rustls::SupportedProtocolVersion],
        replies: Vec<Reply>,
    ) -> Server {
        let net = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/net");
        let chain = CertificateDer::from_pem_file(format!("{net}/{certificate}.pem")).unwrap();
        let key = PrivateKeyDer::from_pem_file(format!("{net}/key.pem")).unwrap();
        #[expect(
            deprecated,
            reason = "ring has no post-quantum key exchange, which is accepted"
        )]
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let mut config = ServerConfig::builder_with_provider(provider)
            .with_protocol_versions(versions)
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(vec![chain], key)
            .unwrap();
        config.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
        let config = Arc::new(config);

        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let address = listener.local_addr().unwrap();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&requests);
        thread::spawn(move || {
            for reply in replies {
                let (tcp, _) = listener.accept().unwrap();
                // A client that refuses the certificate or gives up is part of some tests
                let _ = serve(tcp, &config, &reply, &log);
            }
        });
        Server { address, requests }
    }

    /// The requests read so far
    pub fn requests(&self) -> Vec<Request> {
        self.requests.lock().unwrap().clone()
    }
}

fn serve(
    tcp: TcpStream,
    config: &Arc<ServerConfig>,
    reply: &Reply,
    log: &Mutex<Vec<Request>>,
) -> std::io::Result<()> {
    let connection = ServerConnection::new(Arc::clone(config)).unwrap();
    let mut stream = StreamOwned::new(connection, tcp);
    let mut text = Vec::new();
    while !text.ends_with(b"\r\n\r\n") {
        let mut byte = [0];
        stream.read_exact(&mut byte)?;
        text.push(byte[0]);
    }
    let alpn = stream.conn.alpn_protocol();
    log.lock().unwrap().push(Request {
        sni: stream.conn.server_name().map(str::to_string),
        alpn: alpn.map(|name| String::from_utf8_lossy(name).into_owned()),
        text: String::from_utf8(text).unwrap(),
    });
    match reply.pace {
        None => stream.write_all(reply.text.as_bytes())?,
        Some(pace) => {
            for byte in reply.text.as_bytes() {
                thread::sleep(pace);
                stream.write_all(&[*byte])?;
                stream.flush()?;
            }
        }
    }
    stream.flush()?;
    match reply.end {
        End::Close => {
            stream.conn.send_close_notify();
            stream.flush()
        }
        End::Cut => Ok(()),
        End::Wait => stream.read(&mut [0]).map(|_| ()),
    }
}

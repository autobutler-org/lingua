//! `http::get` against a TLS server on loopback. No test here uses the internet: a name that a
//! test does not list panics, and every address but `127.0.0.1` meets the production filter.

#[path = "support/server.rs"]
mod server;

use std::cell::{Cell, RefCell};
use std::ffi::OsStr;
use std::io::{self, ErrorKind, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener};
use std::thread;
use std::time::{Duration, Instant};

use lingua::http::{self, CALL_LIMIT, HttpFail, Net, is_public};
use lingua::tls;
use server::{End, Reply, Server};

const LOCALHOST: IpAddr = IpAddr::V4(Ipv4Addr::LOCALHOST);
const SHORT: Duration = Duration::from_millis(200);
const LONG: Duration = Duration::from_secs(20);

/// A name and its answers, in the order of the lookups. The last one repeats
type Answers<'a> = (&'a str, Vec<Vec<SocketAddr>>);

struct Client {
    ca: Option<String>,
    connect: Duration,
    total: Duration,
    calls: u32,
}

impl Default for Client {
    fn default() -> Client {
        Client {
            ca: Some(server::CA.to_string()),
            connect: LONG,
            total: LONG,
            calls: 0,
        }
    }
}

impl Client {
    /// The result, and each `name:port` looked up
    fn get(&self, url: &str, dns: &[Answers]) -> (Result<String, HttpFail>, Vec<String>) {
        let asked = RefCell::new(Vec::new());
        let resolve = |name: &str, port: u16, _: Duration| {
            let (_, answers) = dns
                .iter()
                .find(|(listed, _)| *listed == name)
                .unwrap_or_else(|| panic!("looked up {name}"));
            let query = format!("{name}:{port}");
            let earlier = asked.borrow().iter().filter(|q| **q == query).count();
            asked.borrow_mut().push(query);
            Ok(answers[earlier.min(answers.len() - 1)].clone())
        };
        let net = Net {
            resolve: &resolve,
            allow: &|ip| ip == LOCALHOST || is_public(ip),
            connect: self.connect,
            total: self.total,
            tls: tls::Client::new(self.ca.as_ref().map(OsStr::new)),
            calls: Cell::new(self.calls),
        };
        let result = http::get(url, &net);
        (result, asked.into_inner())
    }
}

/// Fetch `url`, where each name in `dns` has one answer
fn get(url: &str, dns: &[(&str, SocketAddr)]) -> Result<String, HttpFail> {
    let dns: Vec<_> = dns
        .iter()
        .map(|(name, ip)| (*name, vec![vec![*ip]]))
        .collect();
    Client::default().get(url, &dns).0
}

fn reason(result: Result<String, HttpFail>) -> &'static str {
    match result {
        Err(HttpFail::Unavailable { reason, .. }) => reason,
        other => panic!("expected Unavailable, got {other:?}"),
    }
}

#[allow(clippy::unnecessary_wraps)]
fn body(text: &str) -> Result<String, HttpFail> {
    Ok(text.to_string())
}

fn address(text: &str) -> SocketAddr {
    text.parse().unwrap()
}

/// An address on loopback that nothing listens on
fn closed() -> SocketAddr {
    let listener = TcpListener::bind((LOCALHOST, 0)).unwrap();
    listener.local_addr().unwrap()
}

fn assert_no_connection(listener: &TcpListener) {
    listener.set_nonblocking(true).unwrap();
    let error = listener.accept().unwrap_err();
    assert_eq!(error.kind(), ErrorKind::WouldBlock);
}

#[test]
fn fetches_by_name() {
    let server = Server::start("localhost", vec![Reply::ok("h\u{e9}llo")]);
    let got = get(
        "https://LocalHost/a/b?c=d#e",
        &[("localhost", server.address)],
    );
    assert_eq!(got, body("h\u{e9}llo"));
    let [request] = &server.requests()[..] else {
        panic!("one request")
    };
    assert_eq!(request.sni.as_deref(), Some("localhost"));
    assert_eq!(request.alpn.as_deref(), Some("http/1.1"));
    assert_eq!(
        request.text,
        "GET /a/b?c=d HTTP/1.1\r\nHost: localhost\r\nUser-Agent: lingua\r\nAccept: */*\r\n\
         Accept-Encoding: identity\r\nConnection: close\r\n\r\n"
    );
}

#[test]
fn fetches_by_address() {
    let server = Server::start("localhost", vec![Reply::ok("hello")]);
    let port = server.address.port();
    let url = format!("https://127.0.0.1:{port}/");
    let (got, asked) = Client::default().get(&url, &[("127.0.0.1", vec![vec![server.address]])]);
    assert_eq!(got, body("hello"));
    assert_eq!(asked, [format!("127.0.0.1:{port}")]);
    let [request] = &server.requests()[..] else {
        panic!("one request")
    };
    assert_eq!(request.sni, None);
    let host = format!("\r\nHost: 127.0.0.1:{port}\r\n");
    assert!(request.text.contains(&host), "{}", request.text);
}

#[test]
fn speaks_tls_1_2_and_1_3() {
    for version in [&rustls::version::TLS12, &rustls::version::TLS13] {
        let open = "HTTP/1.1 200 OK\r\n\r\nhello";
        for (end, want) in [
            (End::Close, Ok("hello")),
            (End::Cut, Err("connection lost")),
        ] {
            let replies = vec![Reply::new(open, end)];
            let server = Server::with_versions("localhost", &[version], replies);
            let got = get("https://localhost/", &[("localhost", server.address)]);
            match want {
                Ok(text) => assert_eq!(got, body(text), "{version:?}"),
                Err(why) => assert_eq!(reason(got), why, "{version:?}"),
            }
        }
    }
}

#[test]
fn refuses_bad_certificates() {
    let refused = |certificate: &str, ca: Option<&str>| {
        let server = Server::start(certificate, vec![Reply::ok("secret")]);
        let client = Client {
            ca: ca.map(str::to_string),
            ..Client::default()
        };
        let dns = [("localhost", vec![vec![server.address]])];
        let (got, _) = client.get("https://localhost/", &dns);
        assert_eq!(server.requests(), [], "{certificate}");
        let Err(HttpFail::Unavailable { reason, detail }) = got else {
            panic!("{certificate}: {got:?}")
        };
        assert!(detail.starts_with("localhost: "), "{detail}");
        reason
    };
    // Unknown to the compiled-in roots
    assert_eq!(refused("localhost", None), "bad certificate");
    assert_eq!(refused("expired", Some(server::CA)), "bad certificate");
    assert_eq!(refused("other", Some(server::CA)), "bad certificate");
}

#[test]
fn verifies_an_address_against_the_addresses_of_the_certificate() {
    let server = Server::start("other", vec![Reply::ok("secret")]);
    let got = get("https://127.0.0.1/", &[("127.0.0.1", server.address)]);
    assert_eq!(reason(got), "bad certificate");
}

#[test]
fn refuses_a_bad_certificate_file() {
    let key = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/net/key.pem");
    for file in ["", "no/such/file.pem", key, env!("CARGO_MANIFEST_DIR")] {
        let client = Client {
            ca: Some(file.to_string()),
            ..Client::default()
        };
        // Before any lookup, and after the URL is judged
        assert_eq!(
            reason(client.get("https://localhost/", &[]).0),
            "bad SSL_CERT_FILE"
        );
        assert_eq!(reason(client.get("http://localhost/", &[]).0), "not https");
    }
}

#[test]
fn judges_the_url_before_any_lookup() {
    assert_eq!(reason(get("http://localhost/", &[])), "not https");
    assert_eq!(reason(get("https://user@localhost/", &[])), "bad url");
}

#[test]
fn follows_three_redirects() {
    let first = Server::start(
        "localhost",
        vec![
            Reply::redirect(301, "../x?y"),
            Reply::redirect(307, "https://127.0.0.1/z"),
        ],
    );
    let second = Server::start(
        "localhost",
        vec![Reply::redirect(308, "/end"), Reply::ok("hello")],
    );
    let dns = [("localhost", first.address), ("127.0.0.1", second.address)];
    assert_eq!(get("https://localhost/a/b/c", &dns), body("hello"));
    let lines = |server: &Server| -> Vec<String> {
        let requests = server.requests();
        let lines = requests
            .iter()
            .map(|r| r.text.lines().next().unwrap().to_string());
        lines.collect()
    };
    assert_eq!(
        lines(&first),
        ["GET /a/b/c HTTP/1.1", "GET /a/x?y HTTP/1.1"]
    );
    assert_eq!(lines(&second), ["GET /z HTTP/1.1", "GET /end HTTP/1.1"]);
}

#[test]
fn refuses_a_fourth_redirect() {
    for last in ["/again", "http://localhost/", "/b ad"] {
        let mut replies: Vec<_> = (0..3).map(|_| Reply::redirect(302, "/again")).collect();
        replies.push(Reply::redirect(302, last));
        let server = Server::start("localhost", replies);
        let got = get("https://localhost/", &[("localhost", server.address)]);
        assert_eq!(reason(got), "too many redirects", "{last}");
        assert_eq!(server.requests().len(), 4);
    }
}

#[test]
fn judges_each_location() {
    for (location, want) in [
        ("http://localhost/", "not https"),
        ("file:///etc/passwd", "not https"),
        ("https://user@localhost/", "bad url"),
    ] {
        let server = Server::start("localhost", vec![Reply::redirect(302, location)]);
        let got = get("https://localhost/", &[("localhost", server.address)]);
        assert_eq!(reason(got), want, "{location}");
    }
}

#[test]
fn reports_statuses() {
    for (text, code) in [
        ("HTTP/1.1 404 Not Found\r\n\r\n", 404),
        ("HTTP/1.1 302 Found\r\n\r\n", 302),
        (
            "HTTP/1.1 302 Found\r\nLocation: /a\r\nLocation: /b\r\n\r\n",
            302,
        ),
    ] {
        let server = Server::start("localhost", vec![Reply::new(text, End::Close)]);
        let got = get("https://localhost/", &[("localhost", server.address)]);
        assert_eq!(got, Err(HttpFail::Status(code)));
    }
}

#[test]
fn refuses_a_redirect_to_a_non_public_address() {
    let trap = TcpListener::bind((LOCALHOST, 0)).unwrap();
    let metadata = address("169.254.169.254:443");
    for (location, name, answer) in [
        (
            "https://169.254.169.254/latest",
            "169.254.169.254",
            vec![metadata],
        ),
        // The address that may be connected to is not, because of its neighbor
        (
            "https://evil.example/",
            "evil.example",
            vec![trap.local_addr().unwrap(), metadata],
        ),
    ] {
        let server = Server::start("localhost", vec![Reply::redirect(302, location)]);
        let dns = [
            ("localhost", vec![vec![server.address]]),
            (name, vec![answer]),
        ];
        let (got, asked) = Client::default().get("https://localhost/", &dns);
        assert_eq!(reason(got), "non-public address");
        assert_eq!(asked, ["localhost:443".to_string(), format!("{name}:443")]);
    }
    assert_no_connection(&trap);
}

#[test]
fn refuses_an_answer_that_mixes_public_and_private_addresses() {
    let trap = TcpListener::bind((LOCALHOST, 0)).unwrap();
    let good = trap.local_addr().unwrap();
    let private = address("10.0.0.1:443");
    for answer in [vec![good, private], vec![private, good]] {
        let dns = [("localhost", vec![answer])];
        let (got, _) = Client::default().get("https://localhost/", &dns);
        assert_eq!(reason(got), "non-public address");
    }
    assert_no_connection(&trap);
}

#[test]
fn resolves_once_per_hop() {
    // A name whose second answer is private: DNS rebinding
    let private = vec![address("10.0.0.1:443")];
    let server = Server::start("localhost", vec![Reply::ok("hello")]);
    let dns = [("localhost", vec![vec![server.address], private.clone()])];
    let (got, asked) = Client::default().get("https://localhost/", &dns);
    assert_eq!(got, body("hello"));
    assert_eq!(asked, ["localhost:443"]);

    let server = Server::start("localhost", vec![Reply::redirect(302, "/next")]);
    let dns = [("localhost", vec![vec![server.address], private])];
    let (got, asked) = Client::default().get("https://localhost/", &dns);
    assert_eq!(reason(got), "non-public address");
    assert_eq!(asked, ["localhost:443", "localhost:443"]);
}

#[test]
fn tries_each_address() {
    let server = Server::start("localhost", vec![Reply::ok("hello")]);
    let dns = [("localhost", vec![vec![closed(), server.address]])];
    assert_eq!(
        Client::default().get("https://localhost/", &dns).0,
        body("hello")
    );

    let dns = [("localhost", vec![vec![closed(), closed()]])];
    let (got, _) = Client::default().get("https://localhost/", &dns);
    assert_eq!(reason(got), "connection failed");
}

#[test]
fn reports_failed_lookups() {
    let fetch = |answer: &dyn Fn() -> io::Result<Vec<SocketAddr>>| {
        let left = Cell::new(Duration::ZERO);
        let net = Net {
            resolve: &|_, _, within| {
                left.set(within);
                answer()
            },
            allow: &is_public,
            connect: SHORT,
            total: LONG,
            tls: tls::Client::new(None),
            calls: Cell::new(0),
        };
        let got = reason(http::get("https://localhost/", &net));
        // The lookup is told how long it has
        assert!(left.get() > Duration::ZERO && left.get() <= SHORT);
        got
    };
    assert_eq!(fetch(&|| Ok(vec![])), "name not found");
    assert_eq!(
        fetch(&|| Err(io::Error::other("no such host"))),
        "name not found"
    );
    assert_eq!(fetch(&|| Err(ErrorKind::TimedOut.into())), "timeout");
}

/// Numeric hosts that are not addresses to a URL parser. The resolver needs no DNS for them
#[test]
fn refuses_disguised_loopback_addresses() {
    let net = Net::system(false, None);
    for host in ["127.0.0.1", "127.1", "2130706433", "0x7f000001", "[::1]"] {
        let got = http::get(&format!("https://{host}/"), &net);
        assert_eq!(reason(got), "non-public address", "{host}");
    }
}

#[test]
fn allows_non_public_addresses_when_told_to() {
    let server = Server::start("localhost", vec![Reply::ok("hello")]);
    let net = Net::system(true, Some(OsStr::new(server::CA)));
    let url = format!("https://{}/", server.address);
    assert_eq!(http::get(&url, &net), body("hello"));
}

#[test]
fn stops_at_the_total_deadline() {
    let client = Client {
        total: SHORT,
        ..Client::default()
    };
    let fetch = |address| {
        let start = Instant::now();
        let dns = [("localhost", vec![vec![address]])];
        let got = client.get("https://localhost/", &dns).0;
        let took = start.elapsed();
        assert!(took >= SHORT && took < LONG / 2, "{took:?}");
        reason(got)
    };
    // The kernel accepts the connection, and nothing answers the handshake
    let silent = TcpListener::bind((LOCALHOST, 0)).unwrap();
    assert_eq!(fetch(silent.local_addr().unwrap()), "timeout");
    // Each byte arrives long before the deadline
    let slow = Reply {
        pace: Some(SHORT / 10),
        ..Reply::ok(&"x".repeat(1000))
    };
    assert_eq!(
        fetch(Server::start("localhost", vec![slow]).address),
        "timeout"
    );
    let stalled = Reply::new("HTTP/1.1 200 OK\r\n\r\nhello", End::Wait);
    assert_eq!(
        fetch(Server::start("localhost", vec![stalled]).address),
        "timeout"
    );
}

#[test]
fn requires_a_whole_body() {
    let short = "HTTP/1.1 200 OK\r\nContent-Length: 9\r\n\r\nhello";
    for end in [End::Close, End::Cut] {
        let server = Server::start("localhost", vec![Reply::new(short, end)]);
        let got = get("https://localhost/", &[("localhost", server.address)]);
        assert_eq!(reason(got), "connection lost");
    }
}

#[test]
fn limits_the_body() {
    let head = "HTTP/1.1 200 OK\r\n\r\n";
    let full = "x".repeat(http::BODY_LIMIT);
    let replies = vec![
        Reply::new(format!("{head}{full}"), End::Close),
        Reply::new(format!("{head}{full}x"), End::Wait),
    ];
    let server = Server::start("localhost", replies);
    let fetch = || get("https://localhost/", &[("localhost", server.address)]);
    assert_eq!(fetch(), Ok(full));
    assert_eq!(fetch(), Err(HttpFail::TooBig));
}

#[test]
fn reports_other_tls_failures() {
    for answer in ["", "HTTP/1.1 400 Bad Request\r\n\r\n"] {
        let listener = TcpListener::bind((LOCALHOST, 0)).unwrap();
        let address = listener.local_addr().unwrap();
        thread::spawn(move || {
            let (mut tcp, _) = listener.accept().unwrap();
            let _ = tcp.write_all(answer.as_bytes());
        });
        let got = get("https://localhost/", &[("localhost", address)]);
        assert_eq!(reason(got), "tls failed", "{answer:?}");
    }
}

#[test]
fn limits_the_calls() {
    let server = Server::start("localhost", vec![Reply::ok("hello")]);
    let dns = [("localhost", vec![vec![server.address]])];
    let after = |calls| {
        let client = Client {
            calls,
            ..Client::default()
        };
        client.get("https://localhost/", &dns)
    };
    assert_eq!(after(CALL_LIMIT - 1).0, body("hello"));
    assert_eq!(after(CALL_LIMIT), (Err(HttpFail::TooManyCalls), vec![]));

    let net = Net::system(false, None);
    for _ in 0..CALL_LIMIT {
        assert_eq!(reason(http::get("http://a/", &net)), "not https");
    }
    assert_eq!(http::get("http://a/", &net), Err(HttpFail::TooManyCalls));
}

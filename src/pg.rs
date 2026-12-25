//! `catalog.columns` (docs/lingua1.md, Prelude): the columns of one table, over the PostgreSQL
//! v3 protocol. It sends one fixed, parameterized query and nothing else.
//!
//! An error is a short reason that a program can see and print, so it never holds a part of
//! the URL or a server's own message, which may quote what the server was sent.

use std::hash::{BuildHasher, RandomState};
use std::io::{ErrorKind, Read, Write};
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream, ToSocketAddrs};
use std::time::{Duration, Instant};

use crate::sha256::digest;

/// Each column's name and SQL type, in ordinal order.
pub type Columns = Vec<(String, String)>;

const CONNECT: Duration = Duration::from_secs(5);
/// From the first byte sent to the last row read, authentication included.
const QUERY: Duration = Duration::from_secs(30);
/// PostgreSQL's own cap on the columns of a result.
const MAX_COLUMNS: usize = 1664;
/// More than any message this client has a use for.
const MAX_MESSAGE: usize = 64 << 10;

const SQL: &str = "SELECT column_name, data_type FROM information_schema.columns \
    WHERE table_schema = 'public' AND table_name = $1 ORDER BY ordinal_position";

const AUTH_FAILED: &str = "authentication failed";
const BAD_AUTH: &str = "unsupported authentication method";
const PROTOCOL: &str = "protocol error";
const TIMEOUT: &str = "timeout";

/// The columns of `table` in schema `public` of the database at `url`.
///
/// # Errors
/// The `DbUnavailable` reason.
pub fn columns(url: &str, table: &str) -> Result<Columns, String> {
    columns_within(url, table, CONNECT, QUERY)
}

fn columns_within(
    url: &str,
    table: &str,
    connect: Duration,
    query: Duration,
) -> Result<Columns, String> {
    let target = Target::parse(url)?;
    let stream = target.connect(Instant::now() + connect)?;
    let mut conn = Conn {
        stream,
        deadline: Instant::now() + query,
    };
    conn.start(&target)?;
    let columns = conn.query(table)?;
    // Terminate; the answer is already here, so a failure to say goodbye is not one
    let _ = conn.send(b'X', &[]);
    if columns.is_empty() {
        return Err("no such table".into());
    }
    Ok(columns)
}

// Holds the password, so it is not `Debug`
#[cfg_attr(test, derive(PartialEq))]
struct Target {
    host: String,
    port: u16,
    user: String,
    password: Option<String>,
    database: String,
}

impl Target {
    // `postgres://[user[:password]@][host][:port][/database][?params]`
    fn parse(url: &str) -> Result<Self, String> {
        let invalid = || "invalid url".to_owned();
        let Some(("postgres" | "postgresql", rest)) = url.split_once("://") else {
            return Err("unsupported scheme".into());
        };
        let (rest, params) = rest.split_once('?').unwrap_or((rest, ""));
        for param in params.split('&') {
            // There is no TLS here, so what asks for it must not go out in the clear
            match param.split_once('=') {
                Some(("sslmode", "disable" | "allow" | "prefer")) => {}
                Some(("sslmode", _) | ("channel_binding", "require")) => {
                    return Err("tls is not supported".into());
                }
                _ => {}
            }
        }
        let (authority, database) = rest.split_once('/').unwrap_or((rest, ""));
        let (login, address) = authority.rsplit_once('@').unwrap_or(("", authority));
        let (user, password) = match login.split_once(':') {
            Some((user, password)) => (user, Some(password)),
            None => (login, None),
        };
        let (host, port) = match address.strip_prefix('[') {
            Some(v6) => {
                let (host, port) = v6.split_once(']').ok_or_else(invalid)?;
                match port.strip_prefix(':') {
                    Some(port) => (host, port),
                    None if port.is_empty() => (host, ""),
                    None => return Err(invalid()),
                }
            }
            None => address.split_once(':').unwrap_or((address, "")),
        };
        let decode = |text: &str| percent_decode(text).ok_or_else(invalid);
        let mut user = decode(user)?;
        if user.is_empty() {
            // As `psql` does, the name of whoever runs this
            user = std::env::var("USER")
                .or_else(|_| std::env::var("USERNAME"))
                .unwrap_or_else(|_| "postgres".into());
        }
        let database = Some(decode(database)?).filter(|d| !d.is_empty());
        Ok(Target {
            host: Some(decode(host)?)
                .filter(|h| !h.is_empty())
                .unwrap_or_else(|| "localhost".into()),
            port: match port {
                "" => 5432,
                port => port.parse().map_err(|_| invalid())?,
            },
            password: password.map(decode).transpose()?,
            database: database.unwrap_or_else(|| user.clone()),
            user,
        })
    }

    // The first address that answers
    fn connect(&self, deadline: Instant) -> Result<TcpStream, String> {
        // ponytail: the system resolver has its own time limit and std cannot shorten it;
        // resolve on a thread if a slow resolver ever holds up a check.
        let addresses: Vec<SocketAddr> = if self.host.eq_ignore_ascii_case("localhost") {
            // Always loopback (RFC 6761). A static glibc cannot look it up without the
            // system's NSS libraries, which the Docker image does not have.
            vec![
                (Ipv4Addr::LOCALHOST, self.port).into(),
                (Ipv6Addr::LOCALHOST, self.port).into(),
            ]
        } else {
            (self.host.as_str(), self.port)
                .to_socket_addrs()
                .map_err(|_| "cannot resolve host")?
                .collect()
        };
        let mut reason = "cannot resolve host".to_owned();
        for address in addresses {
            match TcpStream::connect_timeout(&address, remaining(deadline)?) {
                Ok(stream) => return Ok(stream),
                Err(e) => reason = io_reason(&e),
            }
        }
        Err(reason)
    }

    fn password(&self) -> Result<&str, String> {
        let missing = || "the server asks for a password and `[db] url` has none".to_owned();
        self.password.as_deref().ok_or_else(missing)
    }
}

// `None` for a bad escape, bytes that are not UTF-8, or a NUL, which ends a protocol string
fn percent_decode(text: &str) -> Option<String> {
    let mut out = Vec::with_capacity(text.len());
    let mut bytes = text.bytes();
    while let Some(b) = bytes.next() {
        out.push(match b {
            b'%' => {
                let mut digit = || char::from(bytes.next()?).to_digit(16);
                u8::try_from(digit()? * 16 + digit()?).ok()?
            }
            b => b,
        });
    }
    String::from_utf8(out).ok().filter(|t| !t.contains('\0'))
}

fn remaining(deadline: Instant) -> Result<Duration, String> {
    let left = deadline.saturating_duration_since(Instant::now());
    if left.is_zero() {
        return Err(TIMEOUT.into());
    }
    Ok(left)
}

// The kind's fixed text: an error's own message may name the address
fn io_reason(e: &std::io::Error) -> String {
    match e.kind() {
        ErrorKind::TimedOut | ErrorKind::WouldBlock => TIMEOUT.into(),
        kind => kind.to_string(),
    }
}

struct Conn {
    stream: TcpStream,
    deadline: Instant,
}

impl Conn {
    // Each read and write waits no longer than what is left of the deadline, so a server that
    // sends one byte at a time cannot stretch it
    fn write(&mut self, mut bytes: &[u8]) -> Result<(), String> {
        while !bytes.is_empty() {
            let left = remaining(self.deadline)?;
            let sent = self
                .stream
                .set_write_timeout(Some(left))
                .and_then(|()| self.stream.write(bytes));
            match sent {
                Ok(0) => return Err("connection closed".into()),
                Ok(n) => bytes = &bytes[n..],
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(e) => return Err(io_reason(&e)),
            }
        }
        Ok(())
    }

    fn read(&mut self, mut bytes: &mut [u8]) -> Result<(), String> {
        while !bytes.is_empty() {
            let left = remaining(self.deadline)?;
            let got = self
                .stream
                .set_read_timeout(Some(left))
                .and_then(|()| self.stream.read(bytes));
            match got {
                Ok(0) => return Err("connection closed".into()),
                Ok(n) => bytes = &mut bytes[n..],
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(e) => return Err(io_reason(&e)),
            }
        }
        Ok(())
    }

    fn send(&mut self, tag: u8, body: &[u8]) -> Result<(), String> {
        self.write(&message(tag, body)?)
    }

    // The next message that is not a notice, a parameter's value, or a notification.
    // An ErrorResponse is `Err`.
    fn receive(&mut self) -> Result<(u8, Vec<u8>), String> {
        loop {
            let mut head = [0; 5];
            self.read(&mut head)?;
            let [tag, len @ ..] = head;
            let len = u32::from_be_bytes(len) as usize;
            if !(4..=MAX_MESSAGE).contains(&len) {
                return Err(PROTOCOL.into());
            }
            let mut body = vec![0; len - 4];
            self.read(&mut body)?;
            match tag {
                b'N' | b'S' | b'A' => {}
                b'E' => return Err(server_error(&body)),
                _ => return Ok((tag, body)),
            }
        }
    }

    // An authentication request: its code and data
    fn receive_auth(&mut self) -> Result<(u32, Vec<u8>), String> {
        let (tag, body) = self.receive()?;
        match body.split_first_chunk() {
            Some((code, data)) if tag == b'R' => Ok((u32::from_be_bytes(*code), data.to_vec())),
            _ => Err(PROTOCOL.into()),
        }
    }

    // StartupMessage, authentication, and the wait for ReadyForQuery
    fn start(&mut self, target: &Target) -> Result<(), String> {
        let mut startup = 196_608_u32.to_be_bytes().to_vec(); // version 3.0
        for text in [
            "user",
            &target.user,
            "database",
            &target.database,
            "client_encoding",
            "UTF8",
            "",
        ] {
            startup.extend(text.as_bytes());
            startup.push(0);
        }
        self.write(&sized(&startup)?)?;
        match self.receive_auth()? {
            (0, _) => {}
            (3, _) => {
                let password = [target.password()?.as_bytes(), b"\0"].concat();
                self.send(b'p', &password)?;
                self.authenticated()?;
            }
            (10, mechanisms) if mechanisms.split(|b| *b == 0).any(|m| m == SCRAM) => {
                self.scram(target.password()?)?;
                self.authenticated()?;
            }
            _ => return Err(BAD_AUTH.into()),
        }
        // BackendKeyData comes first
        while self.receive()?.0 != b'Z' {}
        Ok(())
    }

    fn authenticated(&mut self) -> Result<(), String> {
        match self.receive_auth()? {
            (0, _) => Ok(()),
            _ => Err(AUTH_FAILED.into()),
        }
    }

    // SCRAM-SHA-256 (RFC 5802, RFC 7677) without channel binding
    fn scram(&mut self, password: &str) -> Result<(), String> {
        // PostgreSQL takes the user from the startup message and ignores `n=`
        let nonce = nonce();
        let first = format!("n=,r={nonce}");
        let initial = [
            SCRAM,
            b"\0",
            &sized_field(format!("n,,{first}").as_bytes())?,
        ]
        .concat();
        self.send(b'p', &initial)?;

        let (11, challenge) = self.receive_auth()? else {
            return Err(AUTH_FAILED.into());
        };
        let challenge = String::from_utf8(challenge).map_err(|_| PROTOCOL)?;
        let (joint, salt, rounds) = parse_challenge(&challenge).ok_or(PROTOCOL)?;
        if !joint.starts_with(&nonce) {
            return Err(AUTH_FAILED.into());
        }
        let last = format!("c=biws,r={joint}"); // base64 of `n,,`
        let signed = format!("{first},{challenge},{last}");
        // ponytail: no SASLprep, which changes only a password with non-ASCII compatibility
        // characters; add it if one of those cannot log in.
        let keys = scram(
            password.as_bytes(),
            &salt,
            rounds,
            signed.as_bytes(),
            self.deadline,
        )
        .ok_or(TIMEOUT)?;
        let last = format!("{last},p={}", base64(&keys.proof));
        self.send(b'p', last.as_bytes())?;

        // The server proves that it knows the password too
        let expected = format!("v={}", base64(&keys.server_signature));
        match self.receive_auth()? {
            (12, signature) if signature == expected.as_bytes() => Ok(()),
            _ => Err(AUTH_FAILED.into()),
        }
    }

    // One extended query: the unnamed statement, with `table` as its text parameter
    fn query(&mut self, table: &str) -> Result<Columns, String> {
        let parse = [b"\0", SQL.as_bytes(), b"\0\0\x01\0\0\0\x19"].concat(); // 25 is text
        let bind = [
            b"\0\0\0\0\0\x01",
            &sized_field(table.as_bytes())?[..],
            b"\0\0",
        ]
        .concat();
        let request = [
            message(b'P', &parse)?,
            message(b'B', &bind)?,
            message(b'E', &[0; 5])?, // the unnamed portal, every row
            message(b'S', &[])?,
        ]
        .concat();
        self.write(&request)?;
        let mut columns = Columns::new();
        loop {
            match self.receive()? {
                (b'D', row) if columns.len() < MAX_COLUMNS => {
                    columns.push(parse_row(&row).ok_or(PROTOCOL)?);
                }
                (b'1' | b'2' | b'C', _) => {}
                (b'Z', _) => return Ok(columns),
                _ => return Err(PROTOCOL.into()),
            }
        }
    }
}

// `body` after its length, which counts itself
fn sized(body: &[u8]) -> Result<Vec<u8>, String> {
    let len = i32::try_from(body.len() + 4).map_err(|_| "message too long")?;
    Ok([&len.to_be_bytes()[..], body].concat())
}

fn message(tag: u8, body: &[u8]) -> Result<Vec<u8>, String> {
    Ok([&[tag][..], &sized(body)?].concat())
}

// `bytes` after their length, which does not count itself
fn sized_field(bytes: &[u8]) -> Result<Vec<u8>, String> {
    let len = i32::try_from(bytes.len()).map_err(|_| "message too long")?;
    Ok([&len.to_be_bytes()[..], bytes].concat())
}

// A DataRow of exactly two texts, neither of them null
fn parse_row(row: &[u8]) -> Option<(String, String)> {
    fn text(row: &[u8]) -> Option<(String, &[u8])> {
        let (len, rest) = row.split_first_chunk()?;
        let (text, rest) =
            rest.split_at_checked(usize::try_from(i32::from_be_bytes(*len)).ok()?)?;
        Some((String::from_utf8(text.to_vec()).ok()?, rest))
    }
    let (name, rest) = text(row.strip_prefix(b"\0\x02")?)?;
    let (sql_type, rest) = text(rest)?;
    rest.is_empty().then_some((name, sql_type))
}

// An ErrorResponse as a reason: its SQLSTATE, never its message
fn server_error(body: &[u8]) -> String {
    let code = body
        .split(|b| *b == 0)
        .find_map(|field| field.strip_prefix(b"C"))
        .and_then(|code| std::str::from_utf8(code).ok())
        .filter(|code| code.len() == 5 && code.bytes().all(|b| b.is_ascii_alphanumeric()));
    match code {
        Some("28000" | "28P01") => AUTH_FAILED.into(),
        Some("3D000") => "no such database".into(),
        Some(code) => format!("server error {code}"),
        None => "server error".into(),
    }
}

const SCRAM: &[u8] = b"SCRAM-SHA-256";

// `r=<nonce>,s=<salt>,i=<iterations>`; an extension after those is ignored
fn parse_challenge(text: &str) -> Option<(&str, Vec<u8>, u32)> {
    let mut parts = text.split(',');
    let nonce = parts.next()?.strip_prefix("r=")?;
    let salt = unbase64(parts.next()?.strip_prefix("s=")?)?;
    let rounds = parts.next()?.strip_prefix("i=")?.parse().ok()?;
    (rounds > 0).then_some((nonce, salt, rounds))
}

// std's only randomness is the hasher keys, which the operating system seeds. A nonce must be
// fresh rather than secret, and SHA-256 hides the keys.
fn nonce() -> String {
    let words: Vec<u8> = (0..4u64)
        .flat_map(|i| {
            let now = std::time::SystemTime::now();
            RandomState::new().hash_one((i, now)).to_be_bytes()
        })
        .collect();
    base64(&digest(&words)[..18])
}

/// What each side of SCRAM-SHA-256 sends to prove that it knows the password.
pub struct Scram {
    pub proof: [u8; 32],
    pub server_signature: [u8; 32],
}

/// The SCRAM-SHA-256 proofs over the exchange `signed` (RFC 5802, section 3), or `None` when
/// the server's choice of `rounds` runs past `deadline`.
#[must_use]
pub fn scram(
    password: &[u8],
    salt: &[u8],
    rounds: u32,
    signed: &[u8],
    deadline: Instant,
) -> Option<Scram> {
    // PBKDF2 with one block of output
    let mut block = hmac(password, &[salt, &1u32.to_be_bytes()].concat());
    let mut salted = block;
    for _ in 1..rounds {
        if Instant::now() >= deadline {
            return None;
        }
        block = hmac(password, &block);
        salted = xor(salted, block);
    }
    let client_key = hmac(&salted, b"Client Key");
    Some(Scram {
        proof: xor(client_key, hmac(&digest(&client_key), signed)),
        server_signature: hmac(&hmac(&salted, b"Server Key"), signed),
    })
}

fn xor(a: [u8; 32], b: [u8; 32]) -> [u8; 32] {
    std::array::from_fn(|i| a[i] ^ b[i])
}

// HMAC-SHA-256 (RFC 2104)
fn hmac(key: &[u8], text: &[u8]) -> [u8; 32] {
    let mut block = [0; 64];
    if key.len() > block.len() {
        block[..32].copy_from_slice(&digest(key));
    } else {
        block[..key.len()].copy_from_slice(key);
    }
    let inner = digest(&[&block.map(|b| b ^ 0x36)[..], text].concat());
    digest(&[&block.map(|b| b ^ 0x5c)[..], &inner].concat())
}

const BASE64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// `bytes` in base64 with padding (RFC 4648).
#[must_use]
pub fn base64(bytes: &[u8]) -> String {
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let at = |i| u32::from(chunk.get(i).copied().unwrap_or(0));
        let word = at(0) << 16 | at(1) << 8 | at(2);
        for i in 0..4 {
            out.push(if i > chunk.len() {
                '='
            } else {
                char::from(BASE64[(word >> (18 - 6 * i) & 63) as usize])
            });
        }
    }
    out
}

fn unbase64(text: &str) -> Option<Vec<u8>> {
    let digits = text.trim_end_matches('=');
    if !text.len().is_multiple_of(4) || text.len() - digits.len() > 2 {
        return None;
    }
    let (mut out, mut word, mut bits) = (Vec::new(), 0u32, 0);
    for b in digits.bytes() {
        let digit = BASE64.iter().position(|d| *d == b)?;
        word = word << 6 | u32::try_from(digit).ok()?;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(u8::try_from(word >> bits & 0xff).ok()?);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    fn hex(bytes: &[u8]) -> String {
        let digits = bytes.iter().flat_map(|b| [b >> 4, b & 15]);
        digits
            .map(|d| char::from_digit(d.into(), 16).unwrap())
            .collect()
    }

    fn far() -> Instant {
        Instant::now() + QUERY
    }

    #[test]
    fn rfc_4231_hmac_vectors() {
        assert_eq!(
            hex(&hmac(b"Jefe", b"what do ya want for nothing?")),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
        let long = b"Test Using Larger Than Block-Size Key - Hash Key First";
        assert_eq!(
            hex(&hmac(&[0xaa; 131], long)),
            "60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54"
        );
    }

    #[test]
    fn the_rfc_7677_exchange() {
        let first = "n=user,r=rOprNGfwEbeRWgbNEkqO";
        let challenge = "r=rOprNGfwEbeRWgbNEkqO%hvYDpWUa2RaTCAfuxFIlj)hNlF$k0,s=W22ZaJ0SNY7soEsUEjb6gQ==,i=4096";
        let (nonce, salt, rounds) = parse_challenge(challenge).unwrap();
        let signed = format!("{first},{challenge},c=biws,r={nonce}");
        let keys = scram(b"pencil", &salt, rounds, signed.as_bytes(), far()).unwrap();
        assert_eq!(
            base64(&keys.proof),
            "dHzbZapWIk4jUhN+Ute9ytag9zjfMHgsqmmiz7AndVQ="
        );
        assert_eq!(
            base64(&keys.server_signature),
            "6rriTRBi23WpRR/wtup+mMhUZUn/dB5nLTJRsjl95G4="
        );
        assert_ne!(super::nonce(), super::nonce());
    }

    #[test]
    fn a_huge_round_count_stops_at_the_deadline() {
        let soon = Instant::now() + Duration::from_millis(20);
        assert!(scram(b"p", b"s", u32::MAX, b"", soon).is_none());
    }

    #[test]
    fn base64_round_trips_and_rejects_junk() {
        for (bytes, text) in [
            (&b""[..], ""),
            (b"f", "Zg=="),
            (b"fo", "Zm8="),
            (b"foo", "Zm9v"),
            (b"\xfb\xff", "+/8="),
        ] {
            assert_eq!(base64(bytes), text);
            assert_eq!(unbase64(text).as_deref(), Some(bytes));
        }
        for bad in ["Zg", "Z===", "Zm9*", "Zm=v"] {
            assert_eq!(unbase64(bad), None, "{bad}");
        }
    }

    #[test]
    fn urls() {
        let target =
            |host: &str, port, user: &str, password: Option<&str>, database: &str| Target {
                host: host.into(),
                port,
                user: user.into(),
                password: password.map(Into::into),
                database: database.into(),
            };
        for (url, expected) in [
            (
                "postgres://ann:p%40%3a@db.example:6000/shop?sslmode=prefer&x=1",
                target("db.example", 6000, "ann", Some("p@:"), "shop"),
            ),
            (
                "postgresql://ann@[::1]:7/",
                target("::1", 7, "ann", None, "ann"),
            ),
            (
                "postgres://ann:@[::1]",
                target("::1", 5432, "ann", Some(""), "ann"),
            ),
            (
                "postgres://ann@/shop",
                target("localhost", 5432, "ann", None, "shop"),
            ),
        ] {
            assert!(Target::parse(url) == Ok(expected), "{url}");
        }
        for (url, reason) in [
            ("mysql://h/db", "unsupported scheme"),
            ("shop", "unsupported scheme"),
            ("postgres://h:port/db", "invalid url"),
            ("postgres://h:65536/db", "invalid url"),
            ("postgres://[::1/db", "invalid url"),
            ("postgres://[::1]7/db", "invalid url"),
            ("postgres://u:%zz@h/db", "invalid url"),
            ("postgres://u%00x@h/db", "invalid url"),
            ("postgres://h/db?sslmode=require", "tls is not supported"),
            (
                "postgres://h/db?sslmode=verify-full",
                "tls is not supported",
            ),
            (
                "postgres://h/db?channel_binding=require",
                "tls is not supported",
            ),
        ] {
            assert_eq!(Target::parse(url).err().as_deref(), Some(reason), "{url}");
        }
    }

    // The reason for a server that sends `bytes`, one every 10 ms, and then stays silent
    fn reason(bytes: &'static [u8], query: Duration) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            for byte in bytes {
                std::thread::sleep(Duration::from_millis(10));
                if stream.write_all(&[*byte]).is_err() {
                    return;
                }
            }
            // Until the client hangs up
            let _ = std::io::copy(&mut stream, &mut std::io::sink());
        });
        let url = format!("postgres://ann@localhost:{port}/shop");
        columns_within(&url, "orders", CONNECT, query).unwrap_err()
    }

    #[test]
    fn a_silent_or_dripping_server_is_a_timeout() {
        let short = Duration::from_millis(100);
        assert_eq!(reason(b"", short), "timeout");
        // A notice of 1000 bytes: each arrives well inside the limit, all of them do not
        let started = Instant::now();
        assert_eq!(
            reason(
                b"N\0\0\x03\xe8aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
                short
            ),
            "timeout"
        );
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn a_server_that_breaks_the_protocol() {
        assert_eq!(reason(b"HTTP/1.1", QUERY), PROTOCOL);
        assert_eq!(reason(b"R\0\0\0\x03", QUERY), PROTOCOL);
        assert_eq!(reason(b"Z\0\0\0\x05I", QUERY), PROTOCOL);
        assert_eq!(
            reason(b"R\0\0\0\x08\0\0\0\x03", QUERY),
            "the server asks for a password and `[db] url` has none"
        );
        assert_eq!(server_error(b"SFATAL\0C3D000\0Mx\0\0"), "no such database");
        assert_eq!(server_error(b"C42501\0Msecret\0\0"), "server error 42501");
        assert_eq!(server_error(b"Csecret\0\0"), "server error");
    }

    #[test]
    fn rows() {
        assert_eq!(
            parse_row(b"\0\x02\0\0\0\x02id\0\0\0\x04text"),
            Some(("id".into(), "text".into()))
        );
        for bad in [
            &b""[..],
            b"\0\x01\0\0\0\x02id",
            b"\0\x02\0\0\0\x02id\xff\xff\xff\xff",
            b"\0\x02\0\0\0\x02id\0\0\0\x05text",
            b"\0\x02\0\0\0\x02id\0\0\0\x04text!",
        ] {
            assert_eq!(parse_row(bad), None, "{bad:?}");
        }
    }
}

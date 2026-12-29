//! The HTTP/1.1 client of `http_get`. This file has the parts that need no socket: URLs, the
//! address filter, and the response reader. The rules are in docs/http-provider.md.

use std::cell::{Cell, RefCell};
use std::io::{self, BufRead, BufReader, ErrorKind, Read};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

#[cfg(not(target_family = "wasm"))]
mod client;
#[cfg(not(target_family = "wasm"))]
pub use client::{CALL_LIMIT, Net, Resolve, get};

/// Largest decoded body, in bytes
pub const BODY_LIMIT: usize = 1 << 20;
/// Largest total of the status lines, headers, and trailers of one response, in bytes
pub const HEAD_LIMIT: usize = 64 << 10;

/// Why a fetch gave no text
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HttpFail {
    /// `reason` is one of the closed list in the design. `detail` is for a person: it is not
    /// stable, and the caller escapes it before printing
    Unavailable {
        reason: &'static str,
        detail: String,
    },
    Status(u16),
    /// The body is over [`BODY_LIMIT`]
    TooBig,
    /// The comptime root has made all the calls it may
    TooManyCalls,
}

/// The calls of [`get`] that one comptime root makes. The checker may evaluate a root again from
/// its start, and evaluation is deterministic, so a call made before has its result kept: it
/// neither fetches again nor counts again.
#[derive(Default)]
pub struct Calls {
    #[cfg(not(target_family = "wasm"))]
    net: std::cell::OnceCell<Net<'static>>,
    // ponytail: at most `CALL_LIMIT` bodies, outside the root's heap limit; share the text with
    // the interpreter if 100 MiB ever matters
    made: RefCell<Vec<Result<String, HttpFail>>>,
    next: Cell<usize>,
}

impl Calls {
    /// The root is evaluated from its start again.
    pub(crate) fn restart(&self) {
        self.next.set(0);
    }

    /// Make the next call, or repeat its result.
    pub(crate) fn get(
        &self,
        url: &str,
        allow_non_public: impl FnOnce() -> bool,
    ) -> Result<String, HttpFail> {
        let next = self.next.replace(self.next.get() + 1);
        if let Some(made) = self.made.borrow().get(next) {
            return made.clone();
        }
        let result = self.fetch(url, allow_non_public);
        self.made.borrow_mut().push(result.clone());
        result
    }

    #[cfg(not(target_family = "wasm"))]
    fn fetch(
        &self,
        url: &str,
        allow_non_public: impl FnOnce() -> bool,
    ) -> Result<String, HttpFail> {
        let net = self.net.get_or_init(|| {
            Net::system(
                allow_non_public(),
                std::env::var_os("SSL_CERT_FILE").as_deref(),
            )
        });
        get(url, net)
    }

    /// The checker reports `L072` for the call, so none is evaluated
    #[cfg(target_family = "wasm")]
    #[allow(clippy::unused_self)]
    fn fetch(&self, _: &str, _: impl FnOnce() -> bool) -> Result<String, HttpFail> {
        Err(unavailable("connection failed", "no sockets"))
    }
}

pub(crate) fn unavailable(reason: &'static str, detail: impl Into<String>) -> HttpFail {
    HttpFail::Unavailable {
        reason,
        detail: detail.into(),
    }
}

fn not_https() -> HttpFail {
    unavailable("not https", "the URL does not start with https://")
}

fn bad_url(detail: &str) -> HttpFail {
    unavailable("bad url", detail)
}

fn bad_response(detail: &str) -> HttpFail {
    unavailable("bad response", detail)
}

fn lost() -> HttpFail {
    unavailable("connection lost", "the response is incomplete")
}

/// An `https` URL, split into what a connection and a request need
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Url {
    /// A lowercase name, or an IPv6 address without its brackets. Only the latter has a `:`
    pub host: String,
    pub port: u16,
    /// Path and query, as sent in the request line
    pub target: String,
}

impl Url {
    /// Parse the argument of `http_get`.
    ///
    /// # Errors
    ///
    /// `"not https"` or `"bad url"`.
    pub fn parse(text: &str) -> Result<Url, HttpFail> {
        let rest = text.strip_prefix("https://").ok_or_else(not_https)?;
        Url::from_authority(without_fragment(rest)?)
    }

    /// Resolve a `Location` against this URL, by RFC 3986 section 5.2.
    ///
    /// # Errors
    ///
    /// `"not https"` or `"bad url"`.
    pub fn join(&self, location: &str) -> Result<Url, HttpFail> {
        // A `:` before the path can only end a scheme. A relative path may not contain one there
        let first = location.split(['/', '?', '#']).next().unwrap_or_default();
        let relative = match first.split_once(':') {
            None => location,
            Some((scheme, ""))
                if scheme.eq_ignore_ascii_case("https")
                    && location[first.len()..].starts_with("//") =>
            {
                &location[first.len()..]
            }
            Some(_) => return Err(not_https()),
        };
        let relative = without_fragment(relative)?;
        if let Some(rest) = relative.strip_prefix("//") {
            let url = Url::from_authority(rest)?;
            let target = remove_dot_segments(&url.target);
            return Ok(Url { target, ..url });
        }
        let base = self.target.split('?').next().unwrap_or_default();
        let target = match relative.as_bytes().first() {
            None => self.target.clone(),
            Some(b'?') => format!("{base}{relative}"),
            Some(b'/') => remove_dot_segments(relative),
            Some(_) => {
                let directory = base.rfind('/').map_or("/", |slash| &base[..=slash]);
                remove_dot_segments(&format!("{directory}{relative}"))
            }
        };
        Ok(Url {
            target,
            ..self.clone()
        })
    }

    /// Parse what follows `https://`, without a fragment
    fn from_authority(rest: &str) -> Result<Url, HttpFail> {
        let (authority, target) = rest.split_at(rest.find(['/', '?']).unwrap_or(rest.len()));
        if authority.contains('@') {
            return Err(bad_url("user information before the host"));
        }
        let (host, port) = if let Some(rest) = authority.strip_prefix('[') {
            let (ip, port) = rest
                .split_once(']')
                .ok_or_else(|| bad_url("no `]` after the IPv6 address"))?;
            let ip: Ipv6Addr = ip
                .parse()
                .map_err(|_| bad_url("the host in brackets is not an IPv6 address"))?;
            (ip.to_string(), port)
        } else {
            let (name, port) = authority.split_at(authority.find(':').unwrap_or(authority.len()));
            let legal = |byte: u8| byte.is_ascii_alphanumeric() || b"-_.".contains(&byte);
            if !(1..=253).contains(&name.len()) || !name.bytes().all(legal) {
                return Err(bad_url("the host is not a DNS name"));
            }
            (name.to_ascii_lowercase(), port)
        };
        let port = if port.is_empty() {
            443
        } else {
            port.strip_prefix(':')
                .filter(|digits| digits.bytes().all(|byte| byte.is_ascii_digit()))
                .and_then(|digits| digits.parse().ok())
                .filter(|&port| port != 0)
                .ok_or_else(|| bad_url("the port is not 1 through 65535"))?
        };
        let slash = if target.starts_with('/') { "" } else { "/" };
        Ok(Url {
            host,
            port,
            target: format!("{slash}{target}"),
        })
    }
}

/// Check every byte of `text`, then drop its fragment
fn without_fragment(text: &str) -> Result<&str, HttpFail> {
    let legal = |byte: u8| byte.is_ascii_graphic() && !b"\"<>\\^`{|}".contains(&byte);
    if !text.bytes().all(legal) {
        return Err(bad_url("a character that must be percent-encoded"));
    }
    Ok(text.split('#').next().unwrap_or_default())
}

/// RFC 3986 section 5.2.4, on the path of a target that starts with `/`
fn remove_dot_segments(target: &str) -> String {
    let (path, query) = target.split_at(target.find('?').unwrap_or(target.len()));
    let mut kept = Vec::new();
    let mut segments = path.split('/').skip(1).peekable();
    while let Some(segment) = segments.next() {
        if segment == ".." {
            kept.pop();
        }
        if !matches!(segment, "." | "..") {
            kept.push(segment);
        } else if segments.peek().is_none() {
            // `/a/.` and `/a/b/..` name the directory `/a/`
            kept.push("");
        }
    }
    format!("/{}{query}", kept.join("/"))
}

/// Whether `ip` is globally reachable unicast, and so may be connected to
#[must_use]
pub fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => is_public_v4(ip),
        IpAddr::V6(ip) => is_public_v6(ip),
    }
}

fn is_public_v4(ip: Ipv4Addr) -> bool {
    !matches!(
        ip.octets(),
        [0 | 10 | 127 | 224..=255, ..]
            | [100, 64..=127, ..]
            | [169, 254, ..]
            | [172, 16..=31, ..]
            | [192, 0, 0 | 2, _]
            | [192, 88, 99, _]
            | [192, 168, ..]
            | [198, 18 | 19, ..]
            | [198, 51, 100, _]
            | [203, 0, 113, _]
    )
}

/// Allows only global unicast space, then subtracts, so a range assigned later is refused
fn is_public_v6(ip: Ipv6Addr) -> bool {
    match ip.segments() {
        // NAT64: what matters is the IPv4 address the gateway will connect to
        [0x64, 0xff9b, 0, 0, 0, 0, hi, lo] => {
            is_public_v4(Ipv4Addr::from((u32::from(hi) << 16) | u32::from(lo)))
        }
        [0x2001, 0..=0x1ff | 0xdb8, ..] | [0x2002, ..] | [0x3fff, 0..=0xfff, ..] => false,
        [first, ..] => first & 0xe000 == 0x2000,
    }
}

/// A response that is not a failure
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Response {
    Body(String),
    /// The `Location` of a redirect, not yet parsed
    Redirect(String),
}

/// Read one response, after any `1xx` ones, and no byte past it when its length is known.
///
/// A stream that can tell a truncated end from a real one reports the first as
/// `UnexpectedEof`, a TLS failure as `InvalidData`, and an expired deadline as `WouldBlock` or
/// `TimedOut`.
///
/// # Errors
///
/// `"bad response"`, `"connection lost"`, `"timeout"`, `"tls failed"`, `"body is not UTF-8"`, the
/// status when it is neither a success nor a redirect, or [`HttpFail::TooBig`].
pub fn read_response(stream: impl Read) -> Result<Response, HttpFail> {
    let mut stream = BufReader::new(stream);
    let mut budget = HEAD_LIMIT;
    let head = loop {
        let head = read_head(&mut stream, &mut budget)?;
        if head.status >= 200 {
            break head;
        }
    };
    match head.status {
        204 | 205 => Ok(Response::Body(String::new())),
        200..=299 => {
            let body = read_body(&mut stream, &head, &mut budget)?;
            String::from_utf8(body)
                .map(Response::Body)
                .map_err(|error| unavailable("body is not UTF-8", error.utf8_error().to_string()))
        }
        301 | 302 | 303 | 307 | 308 => match head.values("location")[..] {
            [location] => Ok(Response::Redirect(location.to_string())),
            _ => Err(HttpFail::Status(head.status)),
        },
        _ => Err(HttpFail::Status(head.status)),
    }
}

struct Head {
    /// HTTP/1.0, which has no transfer codings
    old: bool,
    status: u16,
    /// Lowercase names, and values without the space around them
    headers: Vec<(String, String)>,
}

impl Head {
    fn values(&self, name: &str) -> Vec<&str> {
        let matching = self.headers.iter().filter(|(header, _)| header == name);
        matching.map(|(_, value)| value.as_str()).collect()
    }
}

/// An expired socket timeout is the first on Unix and the second on Windows
pub(crate) fn is_timeout(error: &io::Error) -> bool {
    matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut)
}

fn read_failed(error: &io::Error) -> HttpFail {
    let reason = match error.kind() {
        _ if is_timeout(error) => "timeout",
        // How the TLS library reports an alert or a forged record
        ErrorKind::InvalidData => "tls failed",
        _ => "connection lost",
    };
    unavailable(reason, error.to_string())
}

/// Read one line and drop its CRLF. The line, with its CRLF, is taken from `budget`
fn read_line(stream: &mut impl BufRead, budget: &mut usize) -> Result<String, HttpFail> {
    let mut line = Vec::new();
    stream
        .take(*budget as u64)
        .read_until(b'\n', &mut line)
        .map_err(|error| read_failed(&error))?;
    if !line.ends_with(b"\n") {
        return Err(if line.len() == *budget {
            bad_response("a line, or the whole head, is too long")
        } else {
            lost()
        });
    }
    *budget -= line.len();
    line.strip_suffix(b"\r\n")
        .filter(|line| !line.iter().any(|byte| b"\r\0".contains(byte)))
        .map(|line| String::from_utf8_lossy(line).into_owned())
        .ok_or_else(|| bad_response("a line does not end in CRLF, or contains CR or NUL"))
}

fn read_head(stream: &mut impl BufRead, budget: &mut usize) -> Result<Head, HttpFail> {
    let line = read_line(stream, budget)?;
    let mut parts = line.splitn(3, ' ');
    let old = match parts.next() {
        Some("HTTP/1.1") => false,
        Some("HTTP/1.0") => true,
        _ => return Err(bad_response("not HTTP/1.1 or HTTP/1.0")),
    };
    let status = parts
        .next()
        .filter(|code| code.len() == 3 && code.bytes().all(|byte| byte.is_ascii_digit()))
        .and_then(|code| code.parse().ok())
        .filter(|code| (100..=599).contains(code))
        .ok_or_else(|| bad_response("the status is not 100 through 599"))?;
    Ok(Head {
        old,
        status,
        headers: read_headers(stream, budget)?,
    })
}

/// Read headers or trailers, and the empty line after them
fn read_headers(
    stream: &mut impl BufRead,
    budget: &mut usize,
) -> Result<Vec<(String, String)>, HttpFail> {
    // A folded line and a space before the colon both fail here, as names with a space in them
    let legal = |byte: u8| byte.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&byte);
    let mut headers = Vec::new();
    loop {
        let line = read_line(stream, budget)?;
        if line.is_empty() {
            return Ok(headers);
        }
        let (name, value) = line
            .split_once(':')
            .filter(|(name, _)| !name.is_empty() && name.bytes().all(legal))
            .ok_or_else(|| bad_response("a malformed header"))?;
        headers.push((
            name.to_ascii_lowercase(),
            value.trim_matches([' ', '\t']).to_string(),
        ));
    }
}

/// Read the body of a success, framed by RFC 9112 section 6.3
fn read_body(
    stream: &mut impl BufRead,
    head: &Head,
    budget: &mut usize,
) -> Result<Vec<u8>, HttpFail> {
    let codings = head.values("content-encoding");
    let mut codings = codings.iter().flat_map(|value| value.split(','));
    if !codings.all(|coding| is(coding, "") || is(coding, "identity")) {
        return Err(bad_response("a Content-Encoding other than identity"));
    }
    match (
        &head.values("transfer-encoding")[..],
        &head.values("content-length")[..],
    ) {
        ([], []) => {
            let mut body = Vec::new();
            stream
                .take(BODY_LIMIT as u64 + 1)
                .read_to_end(&mut body)
                .map_err(|error| read_failed(&error))?;
            if body.len() > BODY_LIMIT {
                return Err(HttpFail::TooBig);
            }
            Ok(body)
        }
        ([], [length]) => {
            let length =
                parse_size(length, 10).ok_or_else(|| bad_response("a malformed Content-Length"))?;
            let mut body = Vec::new();
            read_sized(stream, length, &mut body)?;
            Ok(body)
        }
        ([coding], []) if !head.old && is(coding, "chunked") => read_chunks(stream, budget),
        ([], _) => Err(bad_response("a repeated Content-Length")),
        (_, []) => Err(bad_response("a transfer coding other than chunked")),
        _ => Err(bad_response("both Transfer-Encoding and Content-Length")),
    }
}

fn is(coding: &str, name: &str) -> bool {
    coding.trim().eq_ignore_ascii_case(name)
}

/// Digits only. A number too large for `usize` is `usize::MAX`, which is over any limit
fn parse_size(text: &str, radix: u32) -> Option<usize> {
    let digits = !text.is_empty() && text.chars().all(|digit| digit.is_digit(radix));
    digits.then(|| usize::from_str_radix(text, radix).unwrap_or(usize::MAX))
}

/// Append exactly `size` bytes to `body`
fn read_sized(stream: &mut impl BufRead, size: usize, body: &mut Vec<u8>) -> Result<(), HttpFail> {
    if size > BODY_LIMIT - body.len() {
        return Err(HttpFail::TooBig);
    }
    let count = stream
        .take(size as u64)
        .read_to_end(body)
        .map_err(|error| read_failed(&error))?;
    if count < size { Err(lost()) } else { Ok(()) }
}

fn read_chunks(stream: &mut impl BufRead, budget: &mut usize) -> Result<Vec<u8>, HttpFail> {
    let mut body = Vec::new();
    loop {
        // Not part of the head: a body of many small chunks is legal
        let mut limit = HEAD_LIMIT;
        let line = read_line(stream, &mut limit)?;
        let size = line.split(';').next().unwrap_or_default();
        let size = parse_size(size.trim_end_matches([' ', '\t']), 16)
            .ok_or_else(|| bad_response("a malformed chunk size"))?;
        if size == 0 {
            read_headers(stream, budget)?;
            return Ok(body);
        }
        read_sized(stream, size, &mut body)?;
        if !read_line(stream, &mut 2)?.is_empty() {
            return Err(bad_response("a chunk longer than its size"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{self, ErrorKind};

    fn reason<T: std::fmt::Debug>(result: Result<T, HttpFail>) -> &'static str {
        match result {
            Err(HttpFail::Unavailable { reason, .. }) => reason,
            other => panic!("expected Unavailable, got {other:?}"),
        }
    }

    fn url(host: &str, port: u16, target: &str) -> Url {
        Url {
            host: host.to_string(),
            port,
            target: target.to_string(),
        }
    }

    #[test]
    fn accepts_urls() {
        let long = "a".repeat(253);
        for (text, host, port, target) in [
            ("https://example.com", "example.com", 443, "/"),
            ("https://example.com/", "example.com", 443, "/"),
            ("https://EXAMPLE.Com/A?B=C", "example.com", 443, "/A?B=C"),
            ("https://a_b-1.example/", "a_b-1.example", 443, "/"),
            (
                "https://xn--bcher-kva.example",
                "xn--bcher-kva.example",
                443,
                "/",
            ),
            ("https://a:1/", "a", 1, "/"),
            ("https://a:65535/", "a", 65535, "/"),
            ("https://a:443", "a", 443, "/"),
            ("https://a?q=/x", "a", 443, "/?q=/x"),
            ("https://a#f", "a", 443, "/"),
            ("https://a/p?q#f?g", "a", 443, "/p?q"),
            // The rest is sent as written, and `@` matters only in the authority
            ("https://a/x/../%7e/./@b//", "a", 443, "/x/../%7e/./@b//"),
            ("https://[2606:4700::1111]/", "2606:4700::1111", 443, "/"),
            (
                "https://[2606:4700:0::ABCD]:8443/x",
                "2606:4700::abcd",
                8443,
                "/x",
            ),
            // Numeric hosts are names here. The address filter judges what they resolve to
            ("https://127.1/", "127.1", 443, "/"),
            ("https://2130706433/", "2130706433", 443, "/"),
            ("https://0x7f000001/", "0x7f000001", 443, "/"),
            (&format!("https://{long}/"), &long, 443, "/"),
        ] {
            assert_eq!(Url::parse(text), Ok(url(host, port, target)), "{text}");
        }
    }

    #[test]
    fn refuses_other_schemes_first() {
        for text in [
            "",
            "example.com",
            "http://example.com",
            "HTTPS://example.com",
            "https:/example.com",
            "https:example.com",
            " https://example.com",
            "//example.com",
            "file:///etc/passwd",
            "http://bad host/\r\n",
        ] {
            assert_eq!(reason(Url::parse(text)), "not https", "{text:?}");
        }
    }

    #[test]
    fn refuses_bad_urls() {
        for bad in (0..=b' ').chain(*b"\"<>\\^`{|}\x7f") {
            for text in [
                format!("https://a/{}", bad as char),
                format!("https://a/#{}", bad as char),
            ] {
                assert_eq!(reason(Url::parse(&text)), "bad url", "{text:?}");
            }
        }
        let long = format!("https://{}/", "a".repeat(254));
        for text in [
            "https://",
            "https:///path",
            "https://?q",
            "https://:443/",
            "https://b\u{fc}cher.example/",
            "https://a/\u{fc}",
            "https://user@a/",
            "https://user:pw@a/",
            "https://a@/",
            "https://a%2eb/",
            "https://a,b/",
            "https://a:/",
            "https://a:0/",
            "https://a:65536/",
            "https://a:+1/",
            "https://a:-1/",
            "https://a:0x50/",
            "https://a:1:2/",
            "https://::1/",
            "https://[::1/",
            "https://[]/",
            "https://[::1]x/",
            "https://[::1]:/",
            "https://[fe80::1%25en0]/",
            "https://[127.0.0.1]/",
            "https://[a]/",
            &long,
        ] {
            assert_eq!(reason(Url::parse(text)), "bad url", "{text:?}");
        }
    }

    /// The examples of RFC 3986 section 5.4 that stay on one host, then our own
    #[test]
    fn resolves_relative_locations() {
        let base = url("a", 8443, "/b/c/d;p?q");
        for (location, target) in [
            ("g", "/b/c/g"),
            ("./g", "/b/c/g"),
            ("g/", "/b/c/g/"),
            ("/g", "/g"),
            ("?y", "/b/c/d;p?y"),
            ("g?y", "/b/c/g?y"),
            ("#s", "/b/c/d;p?q"),
            ("g#s", "/b/c/g"),
            ("g?y#s", "/b/c/g?y"),
            (";x", "/b/c/;x"),
            ("g;x", "/b/c/g;x"),
            ("", "/b/c/d;p?q"),
            (".", "/b/c/"),
            ("./", "/b/c/"),
            ("..", "/b/"),
            ("../", "/b/"),
            ("../g", "/b/g"),
            ("../..", "/"),
            ("../../", "/"),
            ("../../g", "/g"),
            ("../../../g", "/g"),
            ("../../../../g", "/g"),
            ("/./g", "/g"),
            ("/../g", "/g"),
            ("g.", "/b/c/g."),
            (".g", "/b/c/.g"),
            ("g..", "/b/c/g.."),
            ("..g", "/b/c/..g"),
            ("./../g", "/b/g"),
            ("./g/.", "/b/c/g/"),
            ("g/./h", "/b/c/g/h"),
            ("g/../h", "/b/c/h"),
            ("g;x=1/./y", "/b/c/g;x=1/y"),
            ("g;x=1/../y", "/b/c/y"),
            ("g?y/./x", "/b/c/g?y/./x"),
            ("g?y/../x", "/b/c/g?y/../x"),
            ("g#s/../x", "/b/c/g"),
            ("/x?u=http://y", "/x?u=http://y"),
            ("g/a:b", "/b/c/g/a:b"),
        ] {
            assert_eq!(
                base.join(location),
                Ok(url("a", 8443, target)),
                "{location:?}"
            );
        }
        // The query of the current URL is not part of its path
        assert_eq!(url("a", 443, "/x?y/z").join("g"), Ok(url("a", 443, "/g")));
    }

    #[test]
    fn resolves_locations_on_another_host() {
        let base = url("a", 8443, "/b?q");
        for (location, want) in [
            ("https://B.example/x/../y", url("b.example", 443, "/y")),
            ("HttpS://b:1", url("b", 1, "/")),
            ("//b/x", url("b", 443, "/x")),
            ("//b?x/../y", url("b", 443, "/?x/../y")),
        ] {
            assert_eq!(base.join(location), Ok(want), "{location:?}");
        }
    }

    #[test]
    fn refuses_bad_locations() {
        let base = url("a", 443, "/");
        for location in [
            "http://a/",
            "http:g",
            "https:g",
            "https:/g",
            "ftp://a/",
            "javascript:alert(1)",
            "b.example:443/x",
        ] {
            assert_eq!(reason(base.join(location)), "not https", "{location:?}");
        }
        for location in [
            "/a b",
            "/\r\nX: y",
            "/\u{fffd}",
            "/x#\u{e9}",
            "//u@b/",
            "//",
            "https://b:0/",
        ] {
            assert_eq!(reason(base.join(location)), "bad url", "{location:?}");
        }
    }

    fn public(ip: &str) -> bool {
        is_public(ip.parse().unwrap())
    }

    #[test]
    fn refuses_non_public_ipv4() {
        // The first and last address of a range, and the public neighbors outside it
        for [before, first, last, after] in [
            ["9.255.255.255", "10.0.0.0", "10.255.255.255", "11.0.0.0"],
            [
                "100.63.255.255",
                "100.64.0.0",
                "100.127.255.255",
                "100.128.0.0",
            ],
            [
                "126.255.255.255",
                "127.0.0.0",
                "127.255.255.255",
                "128.0.0.0",
            ],
            [
                "169.253.255.255",
                "169.254.0.0",
                "169.254.255.255",
                "169.255.0.0",
            ],
            [
                "172.15.255.255",
                "172.16.0.0",
                "172.31.255.255",
                "172.32.0.0",
            ],
            ["191.255.255.255", "192.0.0.0", "192.0.0.255", "192.0.1.0"],
            ["192.0.1.255", "192.0.2.0", "192.0.2.255", "192.0.3.0"],
            [
                "192.88.98.255",
                "192.88.99.0",
                "192.88.99.255",
                "192.88.100.0",
            ],
            [
                "192.167.255.255",
                "192.168.0.0",
                "192.168.255.255",
                "192.169.0.0",
            ],
            [
                "198.17.255.255",
                "198.18.0.0",
                "198.19.255.255",
                "198.20.0.0",
            ],
            [
                "198.51.99.255",
                "198.51.100.0",
                "198.51.100.255",
                "198.51.101.0",
            ],
            [
                "203.0.112.255",
                "203.0.113.0",
                "203.0.113.255",
                "203.0.114.0",
            ],
        ] {
            assert!(public(before), "{before}");
            assert!(!public(first), "{first}");
            assert!(!public(last), "{last}");
            assert!(public(after), "{after}");
        }
        // Ranges at an end of the space, or beside another refused one
        for ip in ["1.0.0.0", "223.255.255.255", "8.8.8.8"] {
            assert!(public(ip), "{ip}");
        }
        for ip in [
            "0.0.0.0",
            "0.255.255.255",
            "169.254.169.254",
            "224.0.0.0",
            "239.255.255.255",
            "240.0.0.0",
            "255.255.255.255",
        ] {
            assert!(!public(ip), "{ip}");
        }
    }

    #[test]
    fn refuses_non_public_ipv6() {
        const REST: &str = "ffff:ffff:ffff:ffff:ffff:ffff";
        for [before, first, last, after] in [
            ["2000:ffff", "2001:0", "2001:1ff", "2001:200"],
            ["2001:db7", "2001:db8", "2001:db8", "2001:db9"],
            ["2001:ffff", "2002:0", "2002:ffff", "2003:0"],
            ["3ffe:ffff", "3fff:0", "3fff:fff", "3fff:1000"],
        ] {
            assert!(public(&format!("{before}:{REST}")), "{before}");
            assert!(!public(&format!("{first}::")), "{first}");
            assert!(!public(&format!("{last}:{REST}")), "{last}");
            assert!(public(&format!("{after}::")), "{after}");
        }
        // Global unicast space, and the addresses just outside it
        assert!(!public(&format!("1fff:ffff:{REST}")));
        assert!(public("2000::"));
        assert!(public("2606:4700::1111"));
        assert!(public(&format!("3fff:ffff:{REST}")));
        assert!(!public("4000::"));
        // Refused ranges whose neighbors are refused too
        for [first, last] in [
            ["::", "::1"],
            ["::ffff:0.0.0.0", "::ffff:255.255.255.255"],
            ["::ffff:8.8.8.8", "::8.8.8.8"],
            ["64:ff9b:1::", "64:ff9b:1:ffff:ffff:ffff:ffff:ffff"],
            ["fc00::", "fdff:ffff:ffff:ffff:ffff:ffff:ffff:ffff"],
            ["fe80::", "febf:ffff:ffff:ffff:ffff:ffff:ffff:ffff"],
            ["fec0::", "feff:ffff:ffff:ffff:ffff:ffff:ffff:ffff"],
            ["ff00::", "ffff:ffff:ffff:ffff:ffff:ffff:ffff:ffff"],
        ] {
            assert!(!public(first), "{first}");
            assert!(!public(last), "{last}");
        }
    }

    #[test]
    fn judges_nat64_by_its_ipv4_address() {
        for ip in ["1.0.0.0", "8.8.8.8", "9.255.255.255", "223.255.255.255"] {
            assert!(public(&format!("64:ff9b::{ip}")), "{ip}");
        }
        for ip in [
            "0.0.0.0",
            "10.0.0.0",
            "127.0.0.1",
            "169.254.169.254",
            "255.255.255.255",
        ] {
            assert!(!public(&format!("64:ff9b::{ip}")), "{ip}");
        }
        assert!(!public("64:ff9a:ffff:ffff:ffff:ffff:808:808"));
        assert!(!public("64:ff9b::1:808:808"));
    }

    /// Serves its bytes a few at a time, then ends the way `end` says
    struct Script {
        bytes: Vec<u8>,
        at: usize,
        step: usize,
        end: Option<ErrorKind>,
    }

    impl Read for Script {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            let rest = &self.bytes[self.at..];
            let count = rest.len().min(buffer.len()).min(self.step);
            if count == 0 && !buffer.is_empty() {
                return self.end.map_or(Ok(0), |kind| Err(kind.into()));
            }
            buffer[..count].copy_from_slice(&rest[..count]);
            self.at += count;
            Ok(count)
        }
    }

    fn read_until(bytes: impl AsRef<[u8]>, end: Option<ErrorKind>) -> Result<Response, HttpFail> {
        let run = |step| {
            read_response(Script {
                bytes: bytes.as_ref().to_vec(),
                at: 0,
                step,
                end,
            })
        };
        let whole = run(usize::MAX);
        // How the bytes are split over reads makes no difference
        assert_eq!(whole, run(1));
        whole
    }

    fn read(bytes: impl AsRef<[u8]>) -> Result<Response, HttpFail> {
        read_until(bytes, None)
    }

    /// Like `read`, for a stream that fails if anything past `bytes` is read
    fn read_exactly(bytes: impl AsRef<[u8]>) -> Result<Response, HttpFail> {
        read_until(bytes, Some(ErrorKind::Other))
    }

    #[allow(clippy::unnecessary_wraps)]
    fn body(text: &str) -> Result<Response, HttpFail> {
        Ok(Response::Body(text.to_string()))
    }

    #[test]
    fn reads_a_body_of_declared_length() {
        for head in [
            "HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\n",
            "HTTP/1.0 299 \r\ncontent-length:\t 5 \t\r\n\r\n",
            "HTTP/1.1 201\r\nX: a:b\r\nEmpty:\r\nCONTENT-LENGTH:005\r\nContent-Encoding: Identity\r\n\r\n",
            "HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 103 Early Hints\r\nLink: x\r\nContent-Length: 9\r\n\r\nHTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\n",
        ] {
            assert_eq!(
                read_exactly(format!("{head}hello")),
                body("hello"),
                "{head:?}"
            );
            assert_eq!(
                read(format!("{head}hello, extra")),
                body("hello"),
                "{head:?}"
            );
            for end in [
                None,
                Some(ErrorKind::UnexpectedEof),
                Some(ErrorKind::ConnectionReset),
            ] {
                assert_eq!(
                    reason(read_until(format!("{head}hell"), end)),
                    "connection lost"
                );
            }
        }
        assert_eq!(
            read_exactly("HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n"),
            body("")
        );
    }

    #[test]
    fn refuses_a_bad_head() {
        for head in [
            "",
            "\r\n",
            "HTTP/1.1\r\n",
            "HTTP/1.1  200 OK\r\n",
            "HTTP/1.1 20 OK\r\n",
            "HTTP/1.1 2000 OK\r\n",
            "HTTP/1.1 +20 OK\r\n",
            "HTTP/1.1 099 OK\r\n",
            "HTTP/1.1 600 OK\r\n",
            "HTTP/1.1 200OK\r\n",
            "HTTP/2 200 OK\r\n",
            "HTTP/1.2 200 OK\r\n",
            "http/1.1 200 OK\r\n",
            "ICY 200 OK\r\n",
            "HTTP/1.1 200 OK\n",
            "HTTP/1.1 200 O\rK\r\n",
            "HTTP/1.1 200 OK\r\nA: b\n",
            "HTTP/1.1 200 OK\r\nA: b\rc\r\n",
            "HTTP/1.1 200 OK\r\nA: b\r\r\n",
            "HTTP/1.1 200 OK\r\nA: b\0c\r\n",
            "HTTP/1.1 200 OK\r\nA: b\r\n folded\r\n",
            "HTTP/1.1 200 OK\r\nA: b\r\n\tfolded: x\r\n",
            "HTTP/1.1 200 OK\r\nA : b\r\n",
            "HTTP/1.1 200 OK\r\nA\r\n",
            "HTTP/1.1 200 OK\r\n: b\r\n",
            "HTTP/1.1 200 OK\r\nA(: b\r\n",
            // The same rules apply before a final response and to any status
            "HTTP/1.1 100 Continue\r\nA : b\r\n\r\nHTTP/1.1 200 OK\r\n",
            "HTTP/1.1 404 Not Found\r\nA : b\r\n",
        ] {
            assert_eq!(
                reason(read(format!("{head}\r\n"))),
                "bad response",
                "{head:?}"
            );
        }
    }

    #[test]
    fn reports_a_connection_that_ends_in_the_head() {
        for text in [
            "",
            "HTTP/1.1 200 OK",
            "HTTP/1.1 200 OK\r\n",
            "HTTP/1.1 200 OK\r\nContent-Length: 0\r\n",
            "HTTP/1.1 100 Continue\r\n\r\n",
        ] {
            assert_eq!(reason(read(text)), "connection lost", "{text:?}");
            for kind in [ErrorKind::WouldBlock, ErrorKind::TimedOut] {
                assert_eq!(reason(read_until(text, Some(kind))), "timeout", "{text:?}");
            }
        }
    }

    #[test]
    fn limits_the_head() {
        // `size` bytes of head in total, the last header padded to fit
        let head = |start: &str, size: usize| {
            let pad = size - start.len() - "X: \r\n\r\n".len();
            format!("{start}X: {}\r\n\r\n", "x".repeat(pad))
        };
        for start in [
            "HTTP/1.1 200 OK\r\nContent-Length: 2\r\n",
            "HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 200 OK\r\nContent-Length: 2\r\n",
        ] {
            assert_eq!(read(head(start, HEAD_LIMIT) + "hi"), body("hi"));
            assert_eq!(
                reason(read(head(start, HEAD_LIMIT + 1) + "hi")),
                "bad response"
            );
        }
        // Without a line end, or without an end at all
        assert_eq!(reason(read("x".repeat(HEAD_LIMIT))), "bad response");
        assert_eq!(reason(read_response(io::repeat(b'x'))), "bad response");
        let hints = "HTTP/1.1 103 Early Hints\r\n\r\n".repeat(HEAD_LIMIT / 28 + 1);
        assert_eq!(reason(read(hints)), "bad response");
    }

    #[test]
    fn maps_statuses() {
        for code in [301, 302, 303, 307, 308] {
            let start = format!("HTTP/1.1 {code} Moved\r\n");
            assert_eq!(
                read_exactly(format!(
                    "{start}Location: /x?y \r\nContent-Length: 9\r\n\r\n"
                )),
                Ok(Response::Redirect("/x?y".to_string()))
            );
            for location in ["", "Location: /x\r\nlocation: /x\r\n"] {
                assert_eq!(
                    read_exactly(format!("{start}{location}\r\n")),
                    Err(HttpFail::Status(code))
                );
            }
        }
        for code in [300, 304, 305, 306, 400, 404, 500, 599] {
            assert_eq!(
                read_exactly(format!(
                    "HTTP/1.1 {code} No\r\nLocation: /x\r\nContent-Length: 99999999\r\n\r\n"
                )),
                Err(HttpFail::Status(code))
            );
        }
        for code in [204, 205] {
            assert_eq!(
                read_exactly(format!("HTTP/1.1 {code} Empty\r\n\r\n")),
                body("")
            );
        }
        // A byte that is not UTF-8 is kept as something the URL parser refuses
        let location = read(b"HTTP/1.1 302 Found\r\nLocation: /\xff\r\n\r\n");
        assert_eq!(location, Ok(Response::Redirect("/\u{fffd}".to_string())));
    }

    #[test]
    fn refuses_ambiguous_framing() {
        for headers in [
            "Content-Length: 5\r\nTransfer-Encoding: chunked\r\n",
            "Transfer-Encoding: chunked\r\nContent-Length: 99999999\r\n",
            "Content-Length: 5\r\nContent-Length: 5\r\n",
            "Content-Length: 5, 5\r\n",
            "Content-Length:\r\n",
            "Content-Length: +5\r\n",
            "Content-Length: -5\r\n",
            "Content-Length: 0x5\r\n",
            "Transfer-Encoding:\r\n",
            "Transfer-Encoding: gzip\r\n",
            "Transfer-Encoding: identity\r\n",
            "Transfer-Encoding: gzip, chunked\r\n",
            "Transfer-Encoding: chunked, chunked\r\n",
            "Transfer-Encoding: chunked\r\nTransfer-Encoding: chunked\r\n",
            "Content-Length: 5\r\nContent-Encoding: gzip\r\n",
            "Content-Length: 5\r\nContent-Encoding: identity, br\r\n",
            "Content-Length: 5\r\nContent-Encoding: identity\r\nContent-Encoding: br\r\n",
        ] {
            let text = format!("HTTP/1.1 200 OK\r\n{headers}\r\n5\r\nhello\r\n0\r\n\r\n");
            assert_eq!(reason(read(text)), "bad response", "{headers:?}");
        }
        // HTTP/1.0 has no transfer codings (RFC 9112 section 6.1)
        let old = "HTTP/1.0 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n";
        assert_eq!(reason(read(old)), "bad response");
    }

    const CHUNKED: &str = "HTTP/1.1 200 OK\r\nTransfer-Encoding: Chunked\r\n\r\n";

    #[test]
    fn decodes_chunks() {
        for (chunks, want) in [
            ("0\r\n\r\n", ""),
            ("5\r\nhello\r\n0\r\n\r\n", "hello"),
            (
                "3\r\nh\r\n\r\n00A\r\n0123456789\r\n000\r\n\r\n",
                "h\r\n0123456789",
            ),
            (
                "2;a=b;c=\"d\"\r\nhi\r\n0 ; x\r\nTrailer: x\r\nOther: y\r\n\r\n",
                "hi",
            ),
        ] {
            assert_eq!(
                read_exactly(format!("{CHUNKED}{chunks}")),
                body(want),
                "{chunks:?}"
            );
        }
        // A character split over two chunks
        let split = [CHUNKED.as_bytes(), b"1\r\n\xc3\r\n1\r\n\xa9\r\n0\r\n\r\n"].concat();
        assert_eq!(read_exactly(split), body("\u{e9}"));
    }

    #[test]
    fn refuses_bad_chunks() {
        for chunks in [
            "\r\nhello\r\n0\r\n\r\n",
            "g\r\n",
            "+5\r\nhello\r\n0\r\n\r\n",
            "0x5\r\nhello\r\n0\r\n\r\n",
            " 5\r\nhello\r\n0\r\n\r\n",
            ";a\r\n\r\n",
            "5\nhello\r\n0\r\n\r\n",
            "5;a\rb\r\nhello\r\n0\r\n\r\n",
            "5\r\nhello!\r\n0\r\n\r\n",
            "5\r\nhello\n0\r\n\r\n",
            "0\r\nTrailer : x\r\n\r\n",
        ] {
            assert_eq!(
                reason(read(format!("{CHUNKED}{chunks}"))),
                "bad response",
                "{chunks:?}"
            );
        }
    }

    #[test]
    fn reports_truncated_chunks() {
        let chunks = "5;a=b\r\nhello\r\n0\r\nTrailer: x\r\n\r\n";
        for end in 0..chunks.len() {
            let text = format!("{CHUNKED}{}", &chunks[..end]);
            assert_eq!(
                reason(read(text)),
                "connection lost",
                "{:?}",
                &chunks[..end]
            );
        }
    }

    #[test]
    fn limits_trailers_and_chunk_lines() {
        let trailer = |size: usize| {
            let used = CHUNKED.len() + "X: \r\n\r\n".len();
            format!("{CHUNKED}0\r\nX: {}\r\n\r\n", "x".repeat(size - used))
        };
        assert_eq!(read(trailer(HEAD_LIMIT)), body(""));
        assert_eq!(reason(read(trailer(HEAD_LIMIT + 1))), "bad response");
        let extension = |size: usize| {
            format!(
                "{CHUNKED}1;{}\r\nx\r\n0\r\n\r\n",
                "x".repeat(size - "1;\r\n".len())
            )
        };
        assert_eq!(read(extension(HEAD_LIMIT)), body("x"));
        assert_eq!(reason(read(extension(HEAD_LIMIT + 1))), "bad response");
    }

    #[test]
    fn reads_a_body_that_ends_with_the_connection() {
        let text = "HTTP/1.1 200 OK\r\n\r\nhello";
        assert_eq!(read(text), body("hello"));
        for (kind, want) in [
            (ErrorKind::UnexpectedEof, "connection lost"),
            (ErrorKind::ConnectionReset, "connection lost"),
            (ErrorKind::WouldBlock, "timeout"),
            (ErrorKind::TimedOut, "timeout"),
            (ErrorKind::InvalidData, "tls failed"),
        ] {
            assert_eq!(reason(read_until(text, Some(kind))), want);
        }
    }

    #[test]
    fn limits_the_body() {
        const { assert!(BODY_LIMIT == 1_048_576) };
        let full = "x".repeat(BODY_LIMIT);
        let sized = |size: usize| format!("HTTP/1.1 200 OK\r\nContent-Length: {size}\r\n\r\n");
        assert_eq!(read_exactly(sized(BODY_LIMIT) + &full), body(&full));
        // Refused before the body is read
        assert_eq!(read_exactly(sized(BODY_LIMIT + 1)), Err(HttpFail::TooBig));
        let huge = "HTTP/1.1 200 OK\r\nContent-Length: 99999999999999999999999\r\n\r\n";
        assert_eq!(read_exactly(huge), Err(HttpFail::TooBig));

        let open = "HTTP/1.1 200 OK\r\n\r\n";
        assert_eq!(read(format!("{open}{full}")), body(&full));
        // Refused at the first byte over, without waiting for an end
        assert_eq!(
            read_exactly(format!("{open}{full}x")),
            Err(HttpFail::TooBig)
        );

        let half = BODY_LIMIT / 2;
        let chunk = format!("{half:x}\r\n{}\r\n", &full[..half]);
        assert_eq!(
            read_exactly(format!("{CHUNKED}{chunk}{chunk}0\r\n\r\n")),
            body(&full)
        );
        assert_eq!(
            read(format!("{CHUNKED}{chunk}{chunk}1\r\nx\r\n0\r\n\r\n")),
            Err(HttpFail::TooBig)
        );
        assert_eq!(
            read(format!("{CHUNKED}1\r\nx\r\nfffffffffffffffffffff\r\n")),
            Err(HttpFail::TooBig)
        );
    }

    #[test]
    fn requires_utf8() {
        for head in [
            "Content-Length: 1\r\n",
            "Content-Type: text/plain; charset=latin1\r\n",
        ] {
            let text = [format!("HTTP/1.1 200 OK\r\n{head}\r\n").as_bytes(), b"\xe9"].concat();
            assert_eq!(reason(read(text)), "body is not UTF-8");
        }
    }
}

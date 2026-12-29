//! `http_get`: name lookup, connection, and redirects, all under one deadline. TLS is in
//! `src/tls.rs`.

use std::cell::Cell;
use std::ffi::OsStr;
use std::io::{self, ErrorKind, Read, Write};
use std::net::{IpAddr, SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use super::{
    HttpFail, Response, Url, is_public, is_timeout, read_failed, read_response, unavailable,
};
use crate::tls;

/// Most calls of [`get`] with one [`Net`], and so in one comptime root
pub const CALL_LIMIT: u32 = 100;
const REDIRECT_LIMIT: usize = 3;

/// The addresses of a host and port, found within a time limit
pub type Resolve<'a> = &'a dyn Fn(&str, u16, Duration) -> io::Result<Vec<SocketAddr>>;

/// What a fetch may use. Each comptime root has its own, for the sake of `calls`
pub struct Net<'a> {
    pub resolve: Resolve<'a>,
    /// Whether an address may be connected to
    pub allow: &'a dyn Fn(IpAddr) -> bool,
    /// Bounds the lookup and the TCP connection of one hop
    pub connect: Duration,
    /// Bounds a whole call
    pub total: Duration,
    pub tls: tls::Client,
    /// Calls made so far
    pub calls: Cell<u32>,
}

impl Net<'_> {
    /// The network of this host, with the limits of the language. `ca_file` is the value of the
    /// environment variable `SSL_CERT_FILE`.
    #[must_use]
    pub fn system(allow_non_public: bool, ca_file: Option<&OsStr>) -> Net<'static> {
        Net {
            resolve: &lookup,
            allow: if allow_non_public {
                &|_| true
            } else {
                &is_public
            },
            connect: Duration::from_secs(5),
            total: Duration::from_secs(30),
            tls: tls::Client::new(ca_file),
            calls: Cell::new(0),
        }
    }
}

/// Fetch the text at `url`.
///
/// # Errors
///
/// Any [`HttpFail`]. The reasons are listed under Results in docs/http-provider.md.
pub fn get(url: &str, net: &Net) -> Result<String, HttpFail> {
    if net.calls.get() >= CALL_LIMIT {
        return Err(HttpFail::TooManyCalls);
    }
    net.calls.set(net.calls.get() + 1);
    let deadline = Instant::now() + net.total;
    let mut url = Url::parse(url)?;
    net.tls.ready()?;
    for _ in 0..REDIRECT_LIMIT {
        match hop(&url, net, deadline)? {
            Response::Body(body) => return Ok(body),
            Response::Redirect(location) => url = url.join(&location)?,
        }
    }
    match hop(&url, net, deadline)? {
        Response::Body(body) => Ok(body),
        Response::Redirect(_) => Err(unavailable("too many redirects", "a fourth redirect")),
    }
}

/// Make one request, on a connection of its own
fn hop(url: &Url, net: &Net, deadline: Instant) -> Result<Response, HttpFail> {
    let fetch = || {
        let tcp = connect(url, net, deadline)?;
        let mut stream = net.tls.connect(&url.host, Timed { tcp, deadline })?;
        stream
            .write_all(request(url).as_bytes())
            .and_then(|()| stream.flush())
            .map_err(|error| read_failed(&error))?;
        read_response(stream)
    };
    // A redirect may have led to a host the person has not heard of
    fetch().map_err(|fail| match fail {
        HttpFail::Unavailable { reason, detail } => {
            unavailable(reason, format!("{}: {detail}", url.host))
        }
        fail => fail,
    })
}

fn request(url: &Url) -> String {
    let host = if url.host.contains(':') {
        format!("[{}]", url.host)
    } else {
        url.host.clone()
    };
    let port = match url.port {
        443 => String::new(),
        port => format!(":{port}"),
    };
    format!(
        "GET {} HTTP/1.1\r\nHost: {host}{port}\r\nUser-Agent: lingua\r\nAccept: */*\r\n\
         Accept-Encoding: identity\r\nConnection: close\r\n\r\n",
        url.target
    )
}

/// Look the host up once, judge every address, and connect to one of them. Nothing after this
/// uses the name to find the server
fn connect(url: &Url, net: &Net, deadline: Instant) -> Result<TcpStream, HttpFail> {
    let deadline = deadline.min(Instant::now() + net.connect);
    let failed = |reason, error: &io::Error| {
        let reason = if is_timeout(error) { "timeout" } else { reason };
        unavailable(reason, error.to_string())
    };
    let addresses = time_left(deadline)
        .and_then(|left| (net.resolve)(&url.host, url.port, left))
        .map_err(|error| failed("name not found", &error))?;
    if let Some(refused) = addresses.iter().find(|a| !(net.allow)(a.ip())) {
        return Err(unavailable("non-public address", refused.ip().to_string()));
    }
    let mut last = unavailable("name not found", "no addresses");
    for (address, untried) in addresses.iter().zip((1..=addresses.len()).rev()) {
        // An address that never answers leaves the others their share of the time
        let share = u32::try_from(untried).unwrap_or(u32::MAX);
        let attempt =
            time_left(deadline).and_then(|left| TcpStream::connect_timeout(address, left / share));
        match attempt {
            Ok(tcp) => return Ok(tcp),
            Err(error) => last = failed("connection failed", &error),
        }
    }
    Err(last)
}

/// The time until `deadline`, which is not zero
fn time_left(deadline: Instant) -> io::Result<Duration> {
    let left = deadline.saturating_duration_since(Instant::now());
    // Socket timeouts count microseconds, and refuse zero
    if left < Duration::from_millis(1) {
        return Err(ErrorKind::TimedOut.into());
    }
    Ok(left)
}

/// The OS resolver
fn lookup(host: &str, port: u16, within: Duration) -> io::Result<Vec<SocketAddr>> {
    let host = host.to_string();
    on_worker(within, move || {
        (host.as_str(), port)
            .to_socket_addrs()
            .map(Iterator::collect)
    })
}

/// Run `task`, which has no time limit of its own, and stop waiting for it after `within`.
// ponytail: an abandoned thread lives until the OS resolver gives up, and under `lingua build
// --serve` several can overlap; a DNS client in this crate if that ever matters
fn on_worker<T: Send + 'static>(
    within: Duration,
    task: impl FnOnce() -> io::Result<T> + Send + 'static,
) -> io::Result<T> {
    let (sender, receiver) = mpsc::channel();
    thread::Builder::new().spawn(move || {
        // Nobody is waiting any more when this fails
        let _ = sender.send(task());
    })?;
    receiver
        .recv_timeout(within)
        .unwrap_or_else(|error| match error {
            RecvTimeoutError::Timeout => Err(ErrorKind::TimedOut.into()),
            RecvTimeoutError::Disconnected => Err(io::Error::other("the lookup panicked")),
        })
}

/// A socket on which nothing waits past `deadline`, however the bytes trickle in
struct Timed {
    tcp: TcpStream,
    deadline: Instant,
}

impl Read for Timed {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.tcp.set_read_timeout(Some(time_left(self.deadline)?))?;
        self.tcp.read(buffer)
    }
}

impl Write for Timed {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.tcp
            .set_write_timeout(Some(time_left(self.deadline)?))?;
        self.tcp.write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.tcp.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stops_waiting_for_a_stalled_lookup() {
        let start = Instant::now();
        let stalled = on_worker(Duration::from_millis(200), || {
            thread::sleep(Duration::from_secs(20));
            Ok(())
        });
        assert_eq!(stalled.unwrap_err().kind(), ErrorKind::TimedOut);
        assert!(start.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn writes_the_host_header() {
        for (url, host) in [
            ("https://a.example/", "a.example"),
            ("https://a.example:8443/", "a.example:8443"),
            ("https://[2606:4700::1111]/", "[2606:4700::1111]"),
            ("https://[2606:4700::1111]:1/", "[2606:4700::1111]:1"),
        ] {
            let request = request(&Url::parse(url).unwrap());
            assert!(request.contains(&format!("\r\nHost: {host}\r\n")), "{url}");
        }
    }
}

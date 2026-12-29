# HTTP Provider: TLS and Network Runtime

| | |
|---|---|
| **Document** | Design of `http_get`: the TLS client, the HTTP/1.1 client, address checks, timeouts, and the offline test harness (issue #148) |
| **Author** | placeholder |
| **Date** | 2026-12-25 |
| **Status** | Accepted. The [amendments](#amendments-to-lingua1md) are in force. [lingua1.md](lingua1.md) is normative. Where this page and it disagree, lingua1.md wins. This page is normative for the details it links here for: [URLs](#urls), [Addresses](#addresses), and [Request and response](#request-and-response). All five steps of the [plan](#implementation-plan) are done. The client is `src/http.rs`, `src/http/client.rs`, and `src/tls.rs` |
| **Audience** | Engineers changing `src/check`, `src/eval`, `src/provider.rs`, `Cargo.toml`, and the release build |

[Prelude](lingua1.md#prelude) and [Security & Privacy](lingua1.md#security--privacy) fix what the operation does: HTTPS GET only, public addresses only, 3 redirects, 5 seconds to connect, 30 seconds in total, 1 MiB of body. This document chooses the TLS implementation and specifies the rest closely enough to write tests from.

---

## Overview

**Recommendation: take the first external dependency.** Use `rustls` with its `ring` provider and the `webpki-roots` certificates, named by one file, `src/tls.rs`. The HTTP/1.1 client, URL parser, and address filter stay in the crate, on `std::net`.

```text
http_get(url)                                      src/eval    value in, Result out
  for each hop, at most 1 + 3 redirects            src/http/client.rs
    parse the URL, require https://                  no DNS yet
    resolve the host once                            std getaddrinfo, on a worker thread
    refuse unless every address is public            or [net] allow_non_public = true
    connect to one of those addresses                never resolves the name again
    TLS handshake, verify chain and host name      src/tls.rs  rustls
    GET, read the head, follow or read the body
```

- The compiler's own code keeps `unsafe_code = "forbid"`. The dependency brings C and assembly, in `ring`.
- Linux release binaries are built on musl, not glibc. A static glibc binary that resolves a name crashes on a stock Fedora host; see [Linux release target](#linux-release-target).
- Certificate verification has no off switch.
- Tests start a TLS server in the test process, on loopback. No test uses the internet.

---

## Goals & Non-Goals

### Goals

- `http_get` behaves as [lingua1.md](lingua1.md#prelude) says, with each unstated case decided here.
- A hostile URL, DNS answer, or redirect cannot make `lingua check` connect to a non-public address when `allow_non_public` is false.
- A hostile server cannot hang the check, exhaust its memory, or pass off a truncated body as a whole one.
- The compiler stays one file per platform: static on Linux, and runnable in the `FROM scratch` image, which has no certificate files.
- `cargo test` passes with no network.

### Non-Goals

- HTTP/2, HTTP/3, connection reuse, compression, cookies, request headers, and any method other than GET.
- Authentication, including client certificates. A credential would have to live in source or in `lingua.toml`.
- Proxies. See [Open Questions](#open-questions).
- TLS for `catalog.columns`. It can reuse `src/tls.rs`, but PostgreSQL's TLS negotiation belongs to that design.
- Networking in programs that `lingua build` emits. `http_get` is comptime only, so an emitted binary contains none of this.
- Networking in the wasm playground. It has no sockets.

---

## Key Decisions

**TLS: `rustls`, behind one file.** The comparison is in [TLS options](#tls-options). The in-crate client is ruled out by the cost of being wrong: its output would be cryptographic code and an X.509 verifier that nobody else has reviewed, in a tool that runs on untrusted source. The `curl` bridge is ruled out by lingua1's rule that checking never spawns a process, and by the scratch image, which has no `curl`. Zero dependencies was a means to a single auditable binary, and this keeps the single binary.

**Crypto provider: `ring`.** `rustls` needs a provider for its primitives. `ring` and `aws-lc-rs` are the two first-party ones, and both contain C and assembly. In a prototype `ring` added 1.4 MB and `aws-lc-rs` 2.8 MB, to a compiler that is 2.0 MB today. `aws-lc-rs` is the `rustls` default, has post-quantum key exchange, and has the more active release history; `ring` last published 0.17.14 in March 2025, though its repository is active. The size decides it, because the provider is one line of `src/tls.rs` and can change without touching anything else. Since 0.23.48 `rustls` marks its `ring` provider deprecated, with the note "no support for post-quantum algorithms". That is the cost accepted under [Open Questions](#open-questions), so `src/tls.rs` expects the warning. Switch when `ring` has an unfixed advisory, or when `rustls` removes the provider. Rejected: `rustls-rustcrypto`, the pure-Rust provider, whose README says "DO NOT USE THIS IN PRODUCTION".

**Trust: Mozilla's roots, compiled in, with `SSL_CERT_FILE` as the override.** `webpki-roots` makes verification the same on every host and works in the scratch image. When the environment variable `SSL_CERT_FILE` is set, its PEM certificates replace the compiled-in roots, as they do for OpenSSL. That is how a private CA works, and `allow_non_public` is of little use without one. The variable belongs to the person running the compiler, so untrusted source cannot set it. The `rustls` project recommends `rustls-platform-verifier` for client applications, because the OS updates its roots and can check revocation. It is rejected here: it calls OS frameworks on macOS and Windows, needs a CA bundle on Linux, and makes the same source pass on one machine and fail on another. The cost is that an old compiler has old roots, and that revocation is not checked.

**Versions: TLS 1.3 and TLS 1.2.** `rustls` supports only ECDHE key exchange with AEAD ciphers in 1.2, so the weak parts of 1.2 are absent. 1.3 alone would refuse servers that offer only 1.2. `rustls` implements nothing older.

**The address check and the connection use the same address.** The host is resolved once per hop. Every address in the answer is checked, and the socket connects to one of those `SocketAddr` values. Nothing resolves the name a second time, so an answer that changes between check and use (DNS rebinding) has no effect. One non-public address in the answer refuses the whole hop. Rejected: dropping the non-public addresses and using the rest. A name that mixes the two is misconfigured or hostile, and the outcome should not depend on answer order.

**Every wait has a deadline.** One instant, 30 seconds after the call starts, bounds the whole call. Each read and write sets its socket timeout to the time left, so a server that sends one byte per second cannot extend it.

**Errors: a closed list of reasons.** `NetUnavailable` carries `Text`, which a program can compare. The [reasons](#results) are therefore a fixed list and never include text from the library, the OS, or the server. The library's own message goes to the person instead, in the `L058` help.

---

## Proposed Design

### TLS options

| | 1. `rustls` + `ring` | 2. In-crate TLS 1.3 | 3. `curl` or OS TLS |
|---|---|---|---|
| Security | Widely used. Cure53 reviewed `rustls`, `ring`, and `webpki` in 2020 and reported two low and two informational issues. Later bugs arrive as RustSec advisories | No outside review. The mistakes that matter (a skipped chain check, a timing leak, a parser slip) pass ordinary tests | Mature, and patched by the OS. The version is whatever the host has |
| New code here | About 100 lines | X25519, two AEADs, SHA-256 and SHA-384, HKDF, P-256, P-384 and RSA verification, DER, X.509 path validation, the TLS state machine. Thousands of lines, maintained forever | About 100 lines of arguments and exit codes, or one FFI layer per OS |
| `unsafe` | None here. `rustls` also forbids it. `ring` has C, assembly, and `unsafe` | None, but constant-time code is hard to guarantee in safe Rust | A process needs none. Native TLS needs FFI, which `forbid` rejects here, so it means a wrapper crate |
| Compatible servers | Nearly all | TLS 1.3 only | Nearly all |
| Determinism | Same code and roots everywhere | Same code, but OS trust stores differ | Varies with the version, `.curlrc`, proxy variables, and OS store |
| Portability | Any target with a C compiler | Any target | Fails in `FROM scratch`. Needs `curl` on `PATH`, which is also a way to substitute it |
| Build | A C compiler for the target. No Perl, NASM, or CMake from the published crate | Nothing new | Nothing new |
| Size | +1.4 MB | Unmeasured, probably the smallest | None |
| Address pinning | Natural: we own the socket | Natural | `--resolve`, with redirects followed by hand |
| Conflict with lingua1 | None. It names no dependency rule | None | "Spawn a process" is on the list of what a check cannot do |

Option 2 is the closest call, because this crate already has its own SHA-256, assembler, linker, and JSON parser. Those fail visibly: a wrong encoding is a program that does not run. A TLS client that accepts a forged certificate looks exactly like one that works. Its own work also grows after it is finished, since reading the public web's certificates requires RSA and two NIST curves in addition to the algorithms the issue lists. An OS trust store does not help the scratch image, so option 2 needs embedded roots as well.

Option 3 has a sound version: `curl -q --proto =https --max-redirs 0 --resolve host:443:ADDR --noproxy '*' --max-filesize 1048576`, run once per hop. It still needs a process, and `--max-filesize` ignored a body of undeclared length until curl 8.4.0. macOS 26 ships 8.7.1, and other hosts ship whatever they ship.

**Measurements.** A throwaway client with a release profile like this crate's (`lto`, `strip`), Rust 1.100.1, `rustls` 0.23.49, `webpki-roots` 1.0.12, compared with a hello-world of the same profile:

| Target | Baseline | `ring` 0.17.14 | `aws-lc-rs` 1.20.0 |
|---|---|---|---|
| `aarch64-apple-darwin` | 302,736 | 1,662,320 | 3,104,592 |
| `aarch64-unknown-linux-musl` | 397,480 | 1,839,464 | 3,019,344 |

The compiler itself is 1,992,144 bytes on `aarch64-apple-darwin`, so `ring` makes it about 70% larger.

### Dependencies

```toml
[target.'cfg(not(target_family = "wasm"))'.dependencies]
rustls = { version = "0.23.49", default-features = false, features = ["ring", "std", "tls12"] }
webpki-roots = "1.0.12"
```

On a Unix host this adds `rustls`, `rustls-webpki`, `rustls-pki-types`, `ring`, `webpki-roots`, `untrusted`, `subtle`, `zeroize`, `once_cell`, `cfg-if`, `getrandom`, and `libc`, plus `cc`, `find-msvc-tools`, and `shlex` at build time. The wasm build gets none of them and keeps needing no C compiler.

- **Versions.** 0.23.46 or newer is required: it fixes four advisories from October 2026. `rustls` 0.24 moves each provider to its own crate, so that upgrade edits `src/tls.rs` and this table.
- **Advisories.** `rustls` and `rustls-webpki` had ten between them in 2026. Renovate proposes the updates, and a CI job fails when one applies to `Cargo.lock` (`cargo deny check`, configured by `deny.toml`).
- **Licenses.** The crates are under Apache-2.0, ISC, MIT, BSD-3-Clause, and CDLA-Permissive-2.0 terms. All are compatible with shipping a CC0 compiler, and most require their notice to be included. Releases and the Docker image carry a `THIRD_PARTY_LICENSES` file, which `make licenses` writes and CI compares.
- **`src/tls.rs` is the only file of the compiler that names `rustls`, `ring`, or `webpki_roots`.** It exposes a client configuration and one function that turns a connected stream and a host name into a `Read + Write` stream.

### Linux release target

Linux binaries were first built with static glibc, which has trouble with name lookup. A static glibc program still loads the host's NSS modules at runtime when `/etc/nsswitch.conf` lists any beyond `files` and `dns`. The arm64 prototype, built on Debian 12, gave:

| Host | Static glibc | musl |
|---|---|---|
| `FROM scratch` container | resolves | resolves |
| `fedora:latest` (glibc 2.44, stock `nsswitch.conf`) | crashes with a segmentation fault | resolves |

So Linux release binaries are built for `x86_64-unknown-linux-musl` and `aarch64-unknown-linux-musl`. Since Rust 1.93 those targets ship musl 1.2.5, whose resolver handles large answers over TCP. musl reads `/etc/hosts` and `/etc/resolv.conf` and no NSS modules, so a host name that only an NSS module knows (mDNS, LDAP) does not resolve, which is acceptable for public URLs. `ring` needs a C compiler that targets musl, which is `musl-tools` on Debian.

musl's allocator is slower. Checking every file in `euler/`, as `make euler` does, takes a median of 10.7 ms with musl and 8.8 ms with static glibc (arm64, Docker, 514 rounds each).

Tests may keep running on the host's default target. They pass address literals or use an injected resolver, and neither loads an NSS module.

### URLs

One parser serves the argument and every `Location`. It accepts less than a browser does, and anything else is `"bad url"`.

1. The text must start with `https://`, otherwise `"not https"`. This comes first and needs no DNS. In a `Location` the scheme is compared without case.
2. Every byte is printable ASCII other than space, `"`, `<`, `>`, `\`, `^`, `` ` ``, `{`, `|`, and `}`. This keeps CR and LF out of the request. An internationalized name must be written in its `xn--` form.
3. The authority ends at the first `/`, `?`, or `#`. An `@` in it is `"bad url"`: there is no use for user information here, and it disguises the host.
4. The host is a DNS name of letters, digits, `-`, `_`, and `.`, at most 253 bytes, or an IPv6 address in brackets with no zone. A name is lowercased.
5. The port is 1 through 65535 in decimal, 443 when absent. Other ports are legal, since the address filter is what protects internal services.
6. A fragment is dropped. An empty path is `/`. The rest is sent as written.

Hosts such as `127.1`, `2130706433`, and `0x7f000001` need no rule. The resolver turns each into `127.0.0.1` and the address filter refuses it. The parser must not try to classify numeric hosts itself, because parsers disagree about them.

A `Location` may be relative and is resolved against the current URL by RFC 3986, which also removes `.` and `..` segments from an absolute one. A `:` before the first `/`, `?`, or `#` always ends a scheme, so `host:443/x` is `"not https"`.

### Addresses

`std` has no stable test for a public address, so the filter is ours. For IPv6 it allows only global unicast space and then subtracts, so a range assigned later is refused by default.

```rust
fn is_public(ip: IpAddr) -> bool {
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

fn is_public_v6(ip: Ipv6Addr) -> bool {
    match ip.segments() {
        // NAT64: what matters is the IPv4 address the gateway will connect to
        [0x64, 0xff9b, 0, 0, 0, 0, hi, lo] => {
            is_public_v4(Ipv4Addr::from(u32::from(hi) << 16 | u32::from(lo)))
        }
        [0x2001, 0..=0x1ff | 0xdb8, ..] | [0x2002, ..] | [0x3fff, 0..=0xfff, ..] => false,
        [first, ..] => first & 0xe000 == 0x2000,
    }
}
```

| Refused | Why |
|---|---|
| `0.0.0.0/8`, `::` | Unspecified. Linux connects `0.0.0.0` to loopback |
| `127.0.0.0/8`, `::1` | Loopback |
| `10.0.0.0/8`, `172.16.0.0/12`, `192.168.0.0/16`, `fc00::/7` | Private: RFC 1918 and unique local |
| `100.64.0.0/10` | Carrier-grade NAT, also used inside clouds and overlay networks |
| `169.254.0.0/16`, `fe80::/10` | Link-local, including the metadata address `169.254.169.254` |
| `224.0.0.0/4`, `ff00::/8` | Multicast |
| `240.0.0.0/4` | Reserved, and broadcast |
| `192.0.0.0/24`, `192.0.2.0/24`, `198.18.0.0/15`, `198.51.100.0/24`, `203.0.113.0/24`, `2001:db8::/32`, `3fff::/20` | Protocol assignments, benchmarking, documentation |
| `::ffff:0:0/96` | IPv4-mapped, whatever the IPv4 address is. A resolver has no reason to return one |
| `192.88.99.0/24`, `2002::/16`, `2001::/23` | 6to4, Teredo, and other special assignments. The first two embed IPv4 addresses |
| `64:ff9b:1::/48`, `fec0::/10`, and all else outside `2000::/3` | Local NAT64, and space that is not global unicast |

`64:ff9b::/96` is judged by its embedded IPv4 address. Refusing it would break every IPv4-only site on an IPv6-only network that uses DNS64. A network that runs NAT64 on a prefix of its own cannot be recognized, so there a DNS answer that embeds a private IPv4 address passes the filter. Its gateway has to refuse to translate private addresses, which RFC 6052 already asks of it for the well-known prefix.

The IANA registries mark a few addresses inside `192.0.0.0/24` and `2001::/23` as globally reachable. They are anycast and infrastructure services, not web hosts, and stay refused.

`[net] allow_non_public = true` replaces the filter with one that accepts every address, on every hop. It changes nothing else: the scheme rule and certificate verification still apply.

### Name lookup and connection

`std` can only look up a name with a blocking call that has no timeout, so the lookup runs on a worker thread and the caller waits on a channel.

1. The lookup and the TCP connection of one hop share 5 seconds, or the time left in the call when that is less.
2. A failed lookup, or an empty answer, is `"name not found"`.
3. Every address is checked. Any refusal is `"non-public address"` and no socket is opened.
4. The addresses are tried in the resolver's order. Each attempt gets the time left divided by the number of addresses left, so one dead address does not consume the whole budget. If all fail, the result is `"timeout"` when the last failure was a timeout and `"connection failed"` otherwise.
5. The TLS handshake counts against the 30 seconds, not the 5.

A worker that times out is abandoned and ends when the OS resolver gives up. `ponytail:` under `lingua build --serve` such threads can overlap; a DNS client in the crate is the upgrade if that ever matters.

### TLS

- The host from the URL is the name sent in SNI and the name verified in the certificate. An IP address is verified against the certificate's IP addresses, and no SNI is sent. A host that no certificate can name, such as `127.1` or `a..b`, is `"bad url"` here, which is reached only when it resolved to an allowed address.
- The ALPN protocol is `http/1.1`.
- The roots are `webpki_roots::TLS_SERVER_ROOTS`, or the certificates in `SSL_CERT_FILE`. If that file is missing or holds no certificate, the result is `"bad SSL_CERT_FILE"`, after the URL is judged and before any lookup. Falling back to the compiled-in roots would hide the mistake.
- The configuration names its provider with `builder_with_provider`. `ClientConfig::builder`, which uses a process-wide default, is deprecated in 0.23.49.
- There is no way to accept an unverified certificate: no key in `lingua.toml`, no flag, no environment variable. `rustls` calls its override "dangerous", and no code here uses it.

### Request and response

```text
GET /openapi.json HTTP/1.1
Host: api.example.com
User-Agent: lingua
Accept: */*
Accept-Encoding: identity
Connection: close
```

`Host` includes the port when it is not 443. Nothing about the user, the host machine, or the source is sent.

**Head.** The status line and headers, including any `1xx` responses before the final one, are at most 64 KiB together, and more is `"bad response"`. Lines end in CRLF. A folded header, a space before the colon, a bare CR or LF, a NUL, an unknown HTTP version, or a status outside 100 through 599 is `"bad response"`.

**Status.**

| Status | Result |
|---|---|
| 200 through 299 | Read the body. `Ok` |
| 301, 302, 303, 307, 308 with one `Location` | Next hop. The body is not read |
| the same without `Location`, or with more than one | `BadStatus(code)` |
| anything else | `BadStatus(code)`. The body is not read |

**Redirects.** The first three are followed. A fourth is `"too many redirects"`, whatever its `Location` says. Each hop starts again from the scheme check and opens a new connection.

**Body.** The framing follows RFC 9112:

- `Transfer-Encoding: chunked` alone is decoded. Extensions and trailers are discarded, and trailers count toward the 64 KiB. Each chunk size line, with its extensions, has a 64 KiB limit of its own, since a body may be many small chunks. In an HTTP/1.0 response the header is `"bad response"`.
- `Content-Length` alone is that many bytes. A connection that ends early is `"connection lost"`.
- Neither means the body ends with the connection. It must end with a TLS `close_notify`; without one the body may have been cut short by an attacker, and the result is `"connection lost"`. `rustls` reports this as `UnexpectedEof`.
- Both headers, a repeated `Content-Length`, or another transfer coding is `"bad response"`.
- A `Content-Encoding` other than `identity` is `"bad response"`, since none was offered.
- 204 and 205 have an empty body.

**Cap.** 1 MiB is 1,048,576 bytes of decoded body. A larger `Content-Length` fails before the body is read, and otherwise reading stops at the first byte over. Either is `L047`, with the summary `` `http_get("URL")`: the body is over the 1 MiB limit ``, as `fs.read` reports. The body must be UTF-8, whatever `Content-Type` says.

### Results

`http_get` returns one of these. The reasons are the complete list, and tests compare them exactly.

| Value | When |
|---|---|
| `Ok(body)` | 200 through 299, whole body, UTF-8, at most 1 MiB |
| `Err(BadStatus(code))` | see the status table |
| `Err(NetUnavailable("not https"))` | the URL or a `Location` is not `https://` |
| `Err(NetUnavailable("bad url"))` | rules 2 through 5 of [URLs](#urls), or a host that no certificate can name |
| `Err(NetUnavailable("name not found"))` | lookup failed or was empty |
| `Err(NetUnavailable("non-public address"))` | the address filter refused |
| `Err(NetUnavailable("connection failed"))` | refused or unreachable |
| `Err(NetUnavailable("timeout"))` | either deadline passed, in any phase |
| `Err(NetUnavailable("bad certificate"))` | untrusted, expired, or for another name |
| `Err(NetUnavailable("bad SSL_CERT_FILE"))` | the variable is set and the file is unusable |
| `Err(NetUnavailable("tls failed"))` | any other TLS failure, including a connection that ends in the handshake |
| `Err(NetUnavailable("connection lost"))` | the connection ended inside a response |
| `Err(NetUnavailable("bad response"))` | malformed or unsupported HTTP |
| `Err(NetUnavailable("body is not UTF-8"))` | the body does not decode |
| `Err(NetUnavailable("too many redirects"))` | a fourth redirect |
| `L047` | body over 1 MiB, or more than 100 calls in one comptime root |
| `L072` | the compiler was built without sockets (wasm). The checker reports it at the call, before any policy such as `--offline`, and nothing runs |

`std` reports an expired socket timeout as `WouldBlock` on Unix and `TimedOut` on Windows. Both are `"timeout"`.

`http_get(...) or fail "schema unavailable"` discards the reason, so the person sees only their own message. The `L058` therefore gets a help line with the last failure in that root:

```text
L058: exception "schema unavailable" aborted the comptime evaluation of `body` at shop.lf:4:67
  --> shop.lf:4:18
   |
 4 |     const body = http_get("https://api.example.com/openapi.json") or fail "schema unavailable"
   |                  ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^
   |
   = help: http_get: bad certificate: api.example.com: expired 2026-12-01
```

The text after the reason comes from the library or the OS and is not stable. No Lingua value contains it. Anything in it that came from the server is escaped before printing, so a server cannot write terminal control codes.

### Module boundary

```rust
// src/http.rs, with everything that needs a socket in src/http/client.rs
pub const CALL_LIMIT: u32 = 100;

pub struct Net<'a> {
    pub resolve: &'a dyn Fn(&str, u16, Duration) -> io::Result<Vec<SocketAddr>>,
    pub allow: &'a dyn Fn(IpAddr) -> bool,
    pub connect: Duration,
    pub total: Duration,
    pub tls: tls::Client,
    pub calls: Cell<u32>,
}

impl Net<'_> {
    pub fn system(allow_non_public: bool, ca_file: Option<&OsStr>) -> Net<'static>;
}

pub enum HttpFail {
    Unavailable { reason: &'static str, detail: String },
    Status(u16),
    TooBig,
    TooManyCalls,
}

pub fn get(url: &str, net: &Net) -> Result<String, HttpFail>;
```

The fields of `Net` exist for the tests. The compiler makes one with `Net::system` for each comptime root, which gives it `is_public` or an accept-all filter, 5 seconds, and 30 seconds. `ca_file` is the value of `SSL_CERT_FILE`.

`calls` counts the calls made with a `Net`, whatever their result. After 100, `get` returns `TooManyCalls` and does nothing else. Fuel charges one step per call, so without this a hostile loop could make thousands of 30 second calls before `L042`. The cap bounds a root at 50 minutes.

The checker evaluates a root from its start again each time the root reaches a function that is not checked yet. `http::Calls` holds the `Net` of one root and the result of each call, so a second evaluation repeats the results: it sends no request and counts no call.

`src/tls.rs` and `src/http/client.rs` are not compiled for wasm.

`Loaded` in `src/check/package.rs` gets `http_get` beside `fs_read`. It takes the root's `http::Calls` and calls `set_live`, so the check result is not kept in the build cache, and reads `[net] allow_non_public` from the `lingua.toml` text that `check_toml` has already validated. The interpreter turns the outcome into a prelude value as it does for `fs.read`. `http_get` is an ordinary prelude call in the `.tir` dump, so no stage dump gets a new form.

The provider cache does not change. A generated type is fetched once and then read from `provided/`. A file-level `const` with `reads net` has no cache entry, so it fetches on every check.

### Test harness

`tests/support/server.rs` is a TLS server on `rustls`, which is already a dependency. It binds `127.0.0.1:0`, runs on a thread, and plays a script: for each connection, the bytes to send and how to end.

- **Certificates are committed.** `tests/net/` holds a test CA, a certificate for `localhost` and `127.0.0.1`, an expired one, one for another name, their key, and the `openssl` script that made them. They are valid for 100 years, apart from the expired one. Rejected: generating them with `rcgen`, which adds a dependency tree to avoid four small files.
- **Unit-level tests call `http::get` with their own `Net`.** The resolver is a table and panics on an unlisted name, so a test cannot reach real DNS by accident. The filter is `|ip| ip == LOCALHOST || is_public(ip)`. That lets the first hop reach the test server while every other private address is still refused, so a redirect to `169.254.169.254` is tested with the production filter. A test that waits for a timeout sets it to 200 ms. The others have 20 seconds, so a slow host does not fail them.
- **End-to-end tests run the `lingua` binary** on a package with `allow_non_public = true` and `SSL_CERT_FILE` set to the test CA, against `https://127.0.0.1:PORT/`. They cover the wiring from `lingua.toml` through the cache file.
- **CI contacts no outside host** for these tests. A manual check against the public internet belongs in the pull request that adds the client, and is not automated.

The prototype confirmed the parts most likely to fail. A `rustls` server in the same process accepted a loopback client that trusted the `openssl` CA, for both the name and the IP address. The client refused an unknown root, an expired certificate, a wrong host name, and an end without `close_notify`. It stopped a server that sent one byte every 100 ms after 1.002 seconds of a 1 second limit.

### Security notes

- **What a hostile package can still do.** `lingua.toml` sits beside the source, so an untrusted package can set `allow_non_public = true` itself. The filter protects against a hostile server, DNS answer, or redirect, and against a hostile `.lf` file added to a trusted package. It does not protect against a hostile package. For that, use `--offline`, which runs no provider effect.
- **Outbound data.** One const can read a file under the source root with `reads fs`, and another can put its text in a URL. lingua1 accepts this: both effects are written in the source. `--offline` stops it.
- **Response text is data.** It becomes a `Text` value. It never becomes a path, a command, or source, except through `types_from_openapi` and `type_from_text`, which validate it.
- **Requests carry no credentials,** so a redirect to another host has none to leak.

---

## Alternatives Considered

The TLS choice is in [TLS options](#tls-options), and each decision above names what it rejected. These cut across them.

**An HTTP crate (`ureq`, `reqwest`, `hyper`).** The request here is one method with fixed headers and no reuse. The strict parts (one lookup per hop, a filter on every address, a deadline across redirects, a body cap) would each have to be fitted into a general client's hooks, and the crate would add more dependencies than TLS does. The in-crate client is a few hundred lines and fails visibly.

**A cargo feature for networking.** Two compilers would accept different programs under one version string. The only build without a client is wasm, where sockets do not exist.

**Leaving `http_get` out.** A user can run `curl` and commit the document for `fs.read`. That works today and is better for reproducible builds. It leaves a documented prelude function that never works.

---

## Amendments to lingua1.md

These are in force there.

1. **Prelude, `http_get`.** List the [reasons](#results) as the complete set. State that the 5 seconds cover the name lookup and the TCP connection of one hop, and that a body that is not UTF-8 is `Err(NetUnavailable("body is not UTF-8"))`.
2. **Prelude and Security & Privacy, refused addresses.** Replace the list with "any address that is not globally reachable unicast" and a link to [Addresses](#addresses). This adds carrier-grade NAT, multicast, reserved, documentation, and IPv4-mapped addresses. State that the rule applies to every address in the answer, on every hop.
3. **Security & Privacy.** Certificates are always verified, against roots compiled into the compiler or the file named by `SSL_CERT_FILE`. Add the `lingua.toml` caveat from [Security notes](#security-notes).
4. **Diagnostics, `L058`.** When a provider operation failed in the same root, `help:` names the operation and the reason.
5. **Diagnostics, `L072`.** A compiler built without sockets reports `L072` for `http_get`, as the `catalog.columns` paragraph already says for a missing database client.
6. **Prelude, `http_get`.** One comptime root makes at most 100 calls. The next is `L047`.

---

## Open Questions

**A second switch for `allow_non_public`.** Requiring a command-line flag as well as the `lingua.toml` key would close the gap for hostile packages. It would also make every check of an internal package need the flag. The lean is to leave it as it is and document `--offline`.

**Proxies.** A company network may allow HTTPS only through `HTTPS_PROXY`. The proxy looks up the name, so the address filter would no longer see the address that is used. The lean is to ignore the variable and say so in the help when a connection fails and it is set.

**Post-quantum key exchange.** `ring` has none. The documents fetched here are schemas, sent without credentials, so recording them for later decryption gains little. It becomes a reason to move to `aws-lc-rs` if servers start to require it.

---

## Implementation Plan

Each step is one child issue and one PR, test first. Steps 1 and 2 can be done in either order.

1. **Pure HTTP pieces, no sockets.** `src/http.rs` with the URL parser, `Location` resolution, `is_public`, and the response reader over any `Read`. Tests first: each URL rule accepting and rejecting, the first and last address of each refused range and the neighbors outside it, and each framing rule, including both length headers, a truncated chunk, and a body of exactly 1 MiB and one byte more. Still no dependency.
2. **musl release build.** The `Makefile`, `Dockerfile`, and CI build Linux binaries for the musl targets, and `.cargo/config.toml` loses its glibc flag and comment. The existing static-executable and Docker checks must pass. Compare the time of `make euler` before and after, since musl's allocator is slower.
3. **TLS and the client.** `rustls` and `webpki-roots` in `Cargo.toml`, `src/tls.rs`, `http::get`, `THIRD_PARTY_LICENSES`, and the `cargo deny` job. The harness and certificates come first, with failing tests for: a good fetch by name and by address, unknown root, expired, wrong name, each redirect rule, a redirect to `169.254.169.254` with no connection attempted, an answer that mixes public and private addresses, a resolver whose second answer would be private and that is called once per hop, a stalled lookup, a stalled handshake, a slow body, and an end without `close_notify`. The wasm job must still build without a C compiler.
4. **Spec.** Apply the [amendments](#amendments-to-lingua1md), including the call cap.
5. **`http_get` in the checker and interpreter.** Prelude symbols for `http_get`, `NetError`, `NetUnavailable`, and `BadStatus`; `Loaded::http_get`; the values, `L047`, `L072`, and the `L058` help. Remove the "not supported yet" branch and the two tests that expect it. End-to-end tests: the `Customer` fixture from [Type providers](lingua1.md#type-providers) served by the harness and compared as exact expanded text, a second check that uses the cache with the server stopped, `--refresh`, `--offline` with `L071`, and `allow_non_public` absent with `"non-public address"`.

---

## References

- RFC 9846, *The Transport Layer Security (TLS) Protocol Version 1.3*, July 2026, which replaces RFC 8446. RFC 9112, *HTTP/1.1*. RFC 9525, *Service Identity in TLS*. RFC 3986, *URI Generic Syntax*. RFC 6052, *IPv6 Addressing of IPv4/IPv6 Translators*.
- IANA special-purpose address registries: [IPv4](https://www.iana.org/assignments/iana-ipv4-special-registry/iana-ipv4-special-registry.xhtml), [IPv6](https://www.iana.org/assignments/iana-ipv6-special-registry/iana-ipv6-special-registry.xhtml).
- `rustls` [manual](https://docs.rs/rustls/latest/rustls/), [providers](https://github.com/rustls/rustls/blob/main/PROVIDERS.md), and the [2020 Cure53 report](https://github.com/rustls/rustls/blob/main/audit/TLS-01-report.pdf).
- `ring` [build requirements](https://github.com/briansmith/ring/blob/main/BUILDING.md). `rustls-platform-verifier` [deployment considerations](https://github.com/rustls/rustls-platform-verifier#deployment-considerations). [RustSec advisory database](https://rustsec.org/).
- Rust blog, [*Updating Rust's Linux musl targets to 1.2.5*](https://blog.rust-lang.org/2025/12/05/Updating-musl-1.2.5/).
- curl [manual page](https://curl.se/docs/manpage.html).

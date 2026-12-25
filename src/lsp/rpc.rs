//! JSON-RPC 2.0 messages in `Content-Length` frames, the Language Server Protocol's base
//! protocol.

use std::io::{self, BufRead, Read, Write};

use crate::json::{Json, stringify};

/// The body of the next frame, or `None` at the end of the input.
///
/// # Errors
/// An I/O error, or a header that is not one: the input cannot be framed past it.
pub fn read(input: &mut impl BufRead) -> io::Result<Option<String>> {
    let bad = |what: String| io::Error::new(io::ErrorKind::InvalidData, what);
    let mut length: Option<u64> = None;
    let mut first = true;
    loop {
        let mut line = String::new();
        if input.read_line(&mut line)? == 0 {
            return if first {
                Ok(None)
            } else {
                Err(io::ErrorKind::UnexpectedEof.into())
            };
        }
        first = false;
        let line = line.trim_end();
        if line.is_empty() {
            break;
        }
        let Some((name, value)) = line.split_once(':') else {
            return Err(bad(format!("`{line}` is not a header")));
        };
        if name.eq_ignore_ascii_case("content-length") {
            let value = value.trim().parse();
            length = Some(value.map_err(|_| bad(format!("`{line}` is not a length")))?);
        }
    }
    let length = length.ok_or_else(|| bad("a message has no `Content-Length`".to_owned()))?;
    let mut body = Vec::new();
    input.take(length).read_to_end(&mut body)?;
    if (body.len() as u64) < length {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    // A bad byte becomes U+FFFD, so the message still parses or fails as JSON
    Ok(Some(String::from_utf8_lossy(&body).into_owned()))
}

/// Writes `message` as one frame.
///
/// # Errors
/// An I/O error.
pub fn write(output: &mut impl Write, message: &Json) -> io::Result<()> {
    let body = stringify(message);
    write!(output, "Content-Length: {}\r\n\r\n{body}", body.len())?;
    output.flush()
}

/// Why a request failed: a JSON-RPC error code and message.
#[derive(Debug, PartialEq)]
pub struct Failure(pub i32, pub String);

pub const PARSE_ERROR: i32 = -32700;
pub const INVALID_REQUEST: i32 = -32600;
pub const METHOD_NOT_FOUND: i32 = -32601;
pub const INVALID_PARAMS: i32 = -32602;
pub const NOT_INITIALIZED: i32 = -32002;

/// The response to the request `id`.
pub fn response(id: Json, result: Result<Json, Failure>) -> Json {
    let (key, value) = match result {
        Ok(result) => ("result", result),
        Err(Failure(code, message)) => (
            "error",
            object([
                ("code", Json::Number(code.to_string())),
                ("message", string(message)),
            ]),
        ),
    };
    object([("jsonrpc", string("2.0")), ("id", id), (key, value)])
}

pub fn notification(method: &str, params: Json) -> Json {
    object([
        ("jsonrpc", string("2.0")),
        ("method", string(method)),
        ("params", params),
    ])
}

pub fn object<const N: usize>(members: [(&str, Json); N]) -> Json {
    Json::Object(members.map(|(k, v)| (k.to_owned(), v)).into())
}

pub fn string(text: impl Into<String>) -> Json {
    Json::String(text.into())
}

pub fn number(n: usize) -> Json {
    Json::Number(n.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_round_trip_and_count_bytes() {
        let message = notification("é", Json::Null);
        let mut wire = Vec::new();
        write(&mut wire, &message).unwrap();
        write(&mut wire, &Json::Null).unwrap();
        let mut input = wire.as_slice();
        assert_eq!(read(&mut input).unwrap(), Some(stringify(&message)));
        assert_eq!(read(&mut input).unwrap(), Some("null".to_owned()));
        assert_eq!(read(&mut input).unwrap(), None);
    }

    #[test]
    fn headers_are_case_insensitive_and_checked() {
        let read = |text: &str| read(&mut text.as_bytes()).map_err(|e| e.kind());
        let typed = "content-length:2\r\nContent-Type: x; charset=utf-8\r\n\r\n{}";
        assert_eq!(read(typed), Ok(Some("{}".to_owned())));
        for bad in [
            "hello\r\n\r\n",
            "Content-Length: -1\r\n\r\n",
            "Content-Type: x\r\n\r\n{}",
        ] {
            assert_eq!(read(bad), Err(io::ErrorKind::InvalidData), "{bad:?}");
        }
        for cut in ["Content-Length: 3\r\n\r\n{}", "Content-Length: 3\r\n"] {
            assert_eq!(read(cut), Err(io::ErrorKind::UnexpectedEof), "{cut:?}");
        }
    }
}

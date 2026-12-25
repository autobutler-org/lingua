//! JSON (RFC 8259) with no dependencies: `parse` to a tree that keeps key order and each
//! number's spelling, and `stringify` back to compact text.

use std::fmt::{self, Write};

/// How deep arrays and objects may nest: the parser recurses once per level.
pub const MAX_DEPTH: usize = 128;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Json {
    Null,
    Bool(bool),
    /// The number as the document spells it, so no digit is lost to an `f64`.
    Number(String),
    String(String),
    Array(Vec<Json>),
    /// Members in document order, a repeated key included.
    Object(Vec<(String, Json)>),
}

impl Json {
    /// The value of `key` when this is an object that has it. The last of a repeated key
    /// wins, as in most JSON readers.
    #[must_use]
    pub fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Object(members) => members.iter().rfind(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    /// The text of a string.
    #[must_use]
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Json::String(text) => Some(text),
            _ => None,
        }
    }
}

/// Why a text is not JSON, and where: a 1-based line and column, counted in characters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JsonError {
    pub line: usize,
    pub column: usize,
    pub reason: &'static str,
}

impl fmt::Display for JsonError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}: {}", self.line, self.column, self.reason)
    }
}

impl std::error::Error for JsonError {}

/// Parses exactly one JSON value, with whitespace around it.
///
/// # Errors
/// The first place `input` stops being JSON, nests deeper than [`MAX_DEPTH`], or escapes a
/// lone surrogate, which no `String` can hold.
pub fn parse(input: &str) -> Result<Json, JsonError> {
    let mut parser = Parser { input, at: 0 };
    parser.document().map_err(|reason| {
        let before = &input[..parser.at];
        let line_start = before.rfind('\n').map_or(0, |i| i + 1);
        JsonError {
            line: before.matches('\n').count() + 1,
            column: before[line_start..].chars().count() + 1,
            reason,
        }
    })
}

/// `json` as compact JSON text, which parses back to an equal tree.
#[must_use]
pub fn stringify(json: &Json) -> String {
    let mut out = String::new();
    write_value(json, &mut out);
    out
}

fn write_value(json: &Json, out: &mut String) {
    match json {
        Json::Null => out.push_str("null"),
        Json::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Json::Number(n) => out.push_str(n),
        Json::String(text) => write_string(text, out),
        Json::Array(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_value(item, out);
            }
            out.push(']');
        }
        Json::Object(members) => {
            out.push('{');
            for (i, (key, value)) in members.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_string(key, out);
                out.push(':');
                write_value(value, out);
            }
            out.push('}');
        }
    }
}

fn write_string(text: &str, out: &mut String) {
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c < ' ' => {
                // Writing to a `String` cannot fail
                let _ = write!(out, "\\u{:04x}", u32::from(c));
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

type Parsed<T> = Result<T, &'static str>;

// `at` is a byte offset, always on a character boundary; on an error it is where
struct Parser<'a> {
    input: &'a str,
    at: usize,
}

impl Parser<'_> {
    fn peek(&self) -> Option<u8> {
        self.input.as_bytes().get(self.at).copied()
    }

    fn eat(&mut self, byte: u8) -> bool {
        let found = self.peek() == Some(byte);
        self.at += usize::from(found);
        found
    }

    fn space(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.at += 1;
        }
    }

    fn document(&mut self) -> Parsed<Json> {
        let value = self.value(0)?;
        self.space();
        if self.at < self.input.len() {
            return Err("expected the end of the document");
        }
        Ok(value)
    }

    // One value, inside `depth` arrays and objects
    fn value(&mut self, depth: usize) -> Parsed<Json> {
        self.space();
        match self.peek() {
            Some(b'{' | b'[') if depth == MAX_DEPTH => Err("nesting is deeper than 128"),
            Some(b'{') => self.object(depth + 1),
            Some(b'[') => self.array(depth + 1),
            Some(b'"') => Ok(Json::String(self.string()?)),
            Some(b'-' | b'0'..=b'9') => self.number(),
            _ => {
                for (word, value) in [
                    ("null", Json::Null),
                    ("true", Json::Bool(true)),
                    ("false", Json::Bool(false)),
                ] {
                    if self.input[self.at..].starts_with(word) {
                        self.at += word.len();
                        return Ok(value);
                    }
                }
                Err("expected a value")
            }
        }
    }

    fn array(&mut self, depth: usize) -> Parsed<Json> {
        self.at += 1;
        let mut items = Vec::new();
        self.space();
        if self.eat(b']') {
            return Ok(Json::Array(items));
        }
        loop {
            items.push(self.value(depth)?);
            self.space();
            if self.eat(b']') {
                return Ok(Json::Array(items));
            }
            if !self.eat(b',') {
                return Err("expected `,` or `]`");
            }
        }
    }

    fn object(&mut self, depth: usize) -> Parsed<Json> {
        self.at += 1;
        let mut members = Vec::new();
        self.space();
        if self.eat(b'}') {
            return Ok(Json::Object(members));
        }
        loop {
            self.space();
            if self.peek() != Some(b'"') {
                return Err("expected a string key");
            }
            let key = self.string()?;
            self.space();
            if !self.eat(b':') {
                return Err("expected `:`");
            }
            members.push((key, self.value(depth)?));
            self.space();
            if self.eat(b'}') {
                return Ok(Json::Object(members));
            }
            if !self.eat(b',') {
                return Err("expected `,` or `}`");
            }
        }
    }

    fn digits(&mut self) -> Parsed<()> {
        let start = self.at;
        while matches!(self.peek(), Some(b'0'..=b'9')) {
            self.at += 1;
        }
        if self.at == start {
            return Err("expected a digit");
        }
        Ok(())
    }

    fn number(&mut self) -> Parsed<Json> {
        let start = self.at;
        self.eat(b'-');
        if self.eat(b'0') {
            if matches!(self.peek(), Some(b'0'..=b'9')) {
                return Err("a number cannot start with `0`");
            }
        } else {
            self.digits()?;
        }
        if self.eat(b'.') {
            self.digits()?;
        }
        if self.eat(b'e') || self.eat(b'E') {
            let _ = self.eat(b'+') || self.eat(b'-');
            self.digits()?;
        }
        Ok(Json::Number(self.input[start..self.at].to_owned()))
    }

    fn string(&mut self) -> Parsed<String> {
        self.at += 1;
        let mut out = String::new();
        loop {
            // A run of ordinary characters, which ends at an ASCII byte
            let rest = &self.input[self.at..];
            let run = rest
                .bytes()
                .position(|b| matches!(b, b'"' | b'\\' | 0..=0x1f))
                .unwrap_or(rest.len());
            out.push_str(&rest[..run]);
            self.at += run;
            match self.peek() {
                None => return Err("the string is not closed"),
                Some(b'"') => {
                    self.at += 1;
                    return Ok(out);
                }
                Some(b'\\') => out.push(self.escape()?),
                Some(_) => return Err("a control character in a string must be escaped"),
            }
        }
    }

    // One escape, from its `\`
    fn escape(&mut self) -> Parsed<char> {
        let start = self.at;
        self.at += 1;
        let c = match self.peek() {
            Some(b'"') => '"',
            Some(b'\\') => '\\',
            Some(b'/') => '/',
            Some(b'b') => '\u{8}',
            Some(b'f') => '\u{c}',
            Some(b'n') => '\n',
            Some(b'r') => '\r',
            Some(b't') => '\t',
            Some(b'u') => {
                self.at += 1;
                let mut code = self.hex4()?;
                if (0xd800..0xdc00).contains(&code) && self.input[self.at..].starts_with("\\u") {
                    self.at += 2;
                    let low = self.hex4()?;
                    if (0xdc00..0xe000).contains(&low) {
                        code = 0x1_0000 + ((code - 0xd800) << 10) + (low - 0xdc00);
                    }
                }
                // A surrogate without its pair is no `char`
                return char::from_u32(code).ok_or_else(|| {
                    self.at = start;
                    "`\\u` escapes a lone surrogate"
                });
            }
            _ => return Err("unknown escape"),
        };
        self.at += 1;
        Ok(c)
    }

    fn hex4(&mut self) -> Parsed<u32> {
        let mut code = 0;
        for _ in 0..4 {
            let digit = self
                .peek()
                .and_then(|b| char::from(b).to_digit(16))
                .ok_or("`\\u` needs four hex digits")?;
            code = code * 16 + digit;
            self.at += 1;
        }
        Ok(code)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(text: &str) -> Json {
        Json::String(text.to_owned())
    }

    fn n(text: &str) -> Json {
        Json::Number(text.to_owned())
    }

    #[test]
    fn values_parse() {
        for (text, json) in [
            ("null", Json::Null),
            (" \t\r\n true \n", Json::Bool(true)),
            ("false", Json::Bool(false)),
            ("\"\"", s("")),
            ("\"héllo 😀 \u{7f}\"", s("héllo 😀 \u{7f}")),
            ("[]", Json::Array(vec![])),
            ("[ ]", Json::Array(vec![])),
            ("{ }", Json::Object(vec![])),
            (
                "[1, [null] ,\"a\"]",
                Json::Array(vec![n("1"), Json::Array(vec![Json::Null]), s("a")]),
            ),
        ] {
            assert_eq!(parse(text), Ok(json), "{text}");
        }
    }

    #[test]
    fn numbers_keep_their_spelling() {
        for text in [
            "0",
            "-0",
            "10",
            "-12.50",
            "1e9",
            "1E+9",
            "0.1e-7",
            "9223372036854775808",
        ] {
            assert_eq!(parse(text), Ok(n(text)));
        }
        for text in [
            "01", "-", "+1", ".5", "1.", "1.e1", "1e", "1e+", "-a", "0x1", "NaN", "Infinity", "--1",
        ] {
            assert!(parse(text).is_err(), "{text}");
        }
    }

    #[test]
    fn escapes_and_surrogate_pairs() {
        assert_eq!(
            parse(r#""\"\\\/\b\f\n\r\t\u0041\u00e9\uD83D\uDE00\u0000""#),
            Ok(s("\"\\/\u{8}\u{c}\n\r\tAé😀\0"))
        );
        for bad in [
            r#""\x""#,
            r#""\u12""#,
            r#""\u12G4""#,
            r#""\u+123""#,
            r#""\uD83D""#,
            r#""\uD83Dx""#,
            r#""\uD83D\n""#,
            r#""\uD83D\u0041""#,
            r#""\uD83D\uD83D""#,
            r#""\uDE00""#,
            "\"\\é\"",
            "\"\\",
            "\"a",
            "\"a\nb\"",
            "\"\t\"",
            "\"\0\"",
        ] {
            assert!(parse(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn objects_keep_key_order_and_repeats() {
        let json = parse(r#"{"z": 1, "a": {"b": []}, "z": 2}"#).unwrap();
        let Json::Object(members) = &json else {
            panic!("expected an object")
        };
        let keys: Vec<&str> = members.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(keys, ["z", "a", "z"]);
        assert_eq!(json.get("z"), Some(&n("2")));
        assert_eq!(
            json.get("a").and_then(|a| a.get("b")),
            Some(&Json::Array(vec![]))
        );
        assert_eq!(json.get("nope"), None);
        assert_eq!(Json::Null.get("z"), None);
    }

    #[test]
    fn what_is_not_json_is_an_error() {
        for bad in [
            "",
            " ",
            "nul",
            "True",
            "nullx",
            "1 2",
            "[1,]",
            "[,1]",
            "[1 2]",
            "[1",
            "[",
            "]",
            "{",
            "{\"a\"}",
            "{\"a\":}",
            "{\"a\":1,}",
            "{a:1}",
            "{1:1}",
            "{\"a\":1 \"b\":2}",
            "{\"a\":1",
            "'a'",
            "// c\n1",
            "\u{feff}1",
            "\u{a0}1",
        ] {
            assert!(parse(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn errors_name_the_line_and_column() {
        let shown = |text: &str| parse(text).unwrap_err().to_string();
        assert_eq!(shown("[1,\n  é]"), "2:3: expected a value");
        assert_eq!(shown("[\"é\" 1]"), "1:6: expected `,` or `]`");
        assert_eq!(shown("{} {}"), "1:4: expected the end of the document");
        assert_eq!(shown(r#""a\ud800""#), "1:3: `\\u` escapes a lone surrogate");
    }

    #[test]
    fn nesting_stops_at_the_limit() {
        let arrays = |n: usize| format!("{}{}", "[".repeat(n), "]".repeat(n));
        assert!(parse(&arrays(MAX_DEPTH)).is_ok());
        assert_eq!(
            parse(&arrays(MAX_DEPTH + 1)).unwrap_err().to_string(),
            format!("1:{}: nesting is deeper than {MAX_DEPTH}", MAX_DEPTH + 1)
        );
        assert!(parse(&"[".repeat(1_000_000)).is_err());
        assert!(parse(&"{\"a\":".repeat(1_000_000)).is_err());
        let objects = format!("{}1{}", "{\"a\":".repeat(MAX_DEPTH), "}".repeat(MAX_DEPTH));
        assert!(parse(&objects).is_ok());
        // Siblings do not nest
        assert!(parse(&format!("[{}[]]", "[],".repeat(1000))).is_ok());
    }

    #[test]
    fn stringify_round_trips() {
        let text = r#"{"b":[1,-2.50e3,true,false,null],"a":{},"é":"q\"\\/\n\r\t\u0001😀"}"#;
        let json = parse(text).unwrap();
        assert_eq!(stringify(&json), text);
        assert_eq!(parse(&stringify(&json)), Ok(json));
    }
}

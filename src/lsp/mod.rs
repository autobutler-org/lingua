//! `lingua lsp`: a Language Server Protocol 3.17 server over stdin and stdout. It keeps the
//! open buffers, checks them in place of their files (`check::analyze`), publishes the
//! diagnostics, and answers hover, definition, code action, and formatting requests.
//!
//! Only protocol frames go to stdout; logs go to stderr.

mod rpc;

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Write as _;
use std::io::{self, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::mpsc::{self, TryRecvError};

use crate::ast::Span;
use crate::check::{self, Analysis, Cache, Diagnostic, Options};
use crate::json::{self, Json};
use crate::lex::Location;
use rpc::{Failure, number, object, string};

const CATALOG_URL: &str =
    "https://github.com/autobutler-org/lingua/blob/main/docs/lingua1.md#diagnostics";

/// Serves one client on stdin and stdout until `exit` or the end of stdin. `live` runs
/// provider effects and writes `provided/` as `lingua check` does.
///
/// Exit 0 for `exit` after `shutdown`, else 1.
pub fn run(live: bool) -> ExitCode {
    if io::stdin().is_terminal() {
        eprintln!(
            "lingua lsp speaks the Language Server Protocol on stdin and stdout; set it as the server command for `.lf` files in your editor"
        );
    }
    // Frames are read on their own thread, so a burst of edits is checked once
    let (sender, frames) = mpsc::channel();
    std::thread::spawn(move || {
        let mut input = io::stdin().lock();
        loop {
            match rpc::read(&mut input) {
                Ok(Some(body)) => {
                    if sender.send(body).is_err() {
                        break;
                    }
                }
                Ok(None) => break,
                Err(err) => {
                    eprintln!("error: cannot read a message: {err}");
                    break;
                }
            }
        }
    });
    let mut server = Server::new(io::stdout().lock(), live);
    loop {
        let body = if server.dirty {
            match frames.try_recv() {
                Err(TryRecvError::Empty) => {
                    if server.publish().is_err() {
                        return ExitCode::FAILURE;
                    }
                    continue;
                }
                received => received.ok(),
            }
        } else {
            frames.recv().ok()
        };
        let Some(body) = body else {
            return ExitCode::FAILURE;
        };
        match server.receive(&body) {
            Ok(None) => {}
            Ok(Some(code)) => return code,
            // The client is gone
            Err(_) => return ExitCode::FAILURE,
        }
    }
}

struct Document {
    /// Canonical; `None` for a buffer that is no file, which only formats.
    path: Option<PathBuf>,
    text: String,
    version: Json,
}

#[derive(PartialEq)]
enum State {
    New,
    Running,
    Down,
}

struct Server<W> {
    output: W,
    cache: Cache,
    state: State,
    /// By URI, as the client spells it.
    documents: BTreeMap<String, Document>,
    analyses: Vec<Analysis>,
    /// Whether anything changed since `analyses`.
    dirty: bool,
    /// URIs whose last published diagnostics were not empty.
    published: BTreeSet<String>,
}

impl<W: Write> Server<W> {
    fn new(output: W, live: bool) -> Self {
        Server {
            output,
            cache: if live { Cache::Default } else { Cache::Editor },
            state: State::New,
            documents: BTreeMap::new(),
            analyses: Vec::new(),
            dirty: false,
            published: BTreeSet::new(),
        }
    }

    // One message in; an exit code after `exit`
    fn receive(&mut self, body: &str) -> io::Result<Option<ExitCode>> {
        let message = match json::parse(body) {
            Ok(message) => message,
            Err(err) => {
                let failure = Failure(rpc::PARSE_ERROR, err.to_string());
                rpc::write(&mut self.output, &rpc::response(Json::Null, Err(failure)))?;
                return Ok(None);
            }
        };
        // Without a method it answers a request, and this server makes none
        let Some(method) = message.get("method").and_then(Json::as_str) else {
            return Ok(None);
        };
        let params = message.get("params").unwrap_or(&Json::Null);
        if let Some(id) = message.get("id") {
            let result = self.request(method, params)?;
            rpc::write(&mut self.output, &rpc::response(id.clone(), result))?;
        } else if method == "exit" {
            return Ok(Some(if self.state == State::Down {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }));
        } else if self.state == State::Running {
            self.notified(method, params);
        }
        Ok(None)
    }

    fn notified(&mut self, method: &str, params: &Json) {
        let document = params.get("textDocument");
        let uri = document.and_then(|d| d.get("uri")).and_then(Json::as_str);
        let version = document.and_then(|d| d.get("version")).cloned();
        match (method, uri) {
            ("textDocument/didOpen", Some(uri)) => {
                let text = document.and_then(|d| d.get("text")).and_then(Json::as_str);
                self.documents.insert(
                    uri.to_owned(),
                    Document {
                        path: path_of(uri),
                        text: text.unwrap_or_default().to_owned(),
                        version: version.unwrap_or(Json::Null),
                    },
                );
            }
            ("textDocument/didChange", Some(uri)) => {
                // Full sync: the last change is the whole text
                let text = match params.get("contentChanges") {
                    Some(Json::Array(changes)) => changes.last().and_then(|c| c.get("text")),
                    _ => None,
                };
                if let (Some(document), Some(text)) =
                    (self.documents.get_mut(uri), text.and_then(Json::as_str))
                {
                    text.clone_into(&mut document.text);
                    document.version = version.unwrap_or(Json::Null);
                }
            }
            ("textDocument/didClose", Some(uri)) => {
                self.documents.remove(uri);
            }
            // Files on disk may differ now
            ("textDocument/didSave" | "workspace/didChangeWatchedFiles", _) => {}
            _ => return,
        }
        self.dirty = true;
    }

    // The outer error is the client's pipe, the inner one its answer
    fn request(&mut self, method: &str, params: &Json) -> io::Result<Result<Json, Failure>> {
        let failure = |code, message: &str| Ok(Err(Failure(code, message.to_owned())));
        match (&self.state, method) {
            (State::New, "initialize") => {
                self.state = State::Running;
                return Ok(Ok(capabilities()));
            }
            (State::New, _) => return failure(rpc::NOT_INITIALIZED, "send `initialize` first"),
            (State::Running, "initialize") => {
                return failure(rpc::INVALID_REQUEST, "`initialize` was already sent");
            }
            (State::Down, _) => return failure(rpc::INVALID_REQUEST, "the server is shut down"),
            (State::Running, "shutdown") => {
                self.state = State::Down;
                self.dirty = false;
                return Ok(Ok(Json::Null));
            }
            (State::Running, _) => {}
        }
        let answer: fn(&Self, &str, &Json) -> Option<Json> = match method {
            "textDocument/hover" => Self::hover,
            "textDocument/definition" => Self::definition,
            "textDocument/codeAction" => Self::code_actions,
            "textDocument/formatting" => Self::formatting,
            _ => {
                let message = format!("`{method}` is not supported");
                return failure(rpc::METHOD_NOT_FOUND, &message);
            }
        };
        let uri = params.get("textDocument").and_then(|d| d.get("uri"));
        let Some(uri) = uri.and_then(Json::as_str) else {
            return failure(rpc::INVALID_PARAMS, "`textDocument.uri` is missing");
        };
        // Answer from the text the client has, not from before its last edit
        if self.dirty {
            self.publish()?;
        }
        Ok(Ok(answer(self, uri, params).unwrap_or(Json::Null)))
    }

    // ---- diagnostics

    // Checks the open buffers and publishes the diagnostics of every open document, and of
    // every other file that has one now or had one last time
    fn publish(&mut self) -> io::Result<()> {
        self.dirty = false;
        self.analyses = self.analyze();
        let mut files: BTreeMap<String, Vec<Json>> = self
            .documents
            .keys()
            .chain(&self.published)
            .map(|uri| (uri.clone(), Vec::new()))
            .collect();
        for analysis in &self.analyses {
            for d in &analysis.diagnostics {
                let uri = self.uri_of(&analysis.root().join(&d.path));
                let shown = files.entry(uri).or_default();
                let d = diagnostic(analysis, d);
                // A module may be in a compile program's closure too
                if !shown.contains(&d) {
                    shown.push(d);
                }
            }
        }
        self.published.clear();
        for (uri, diagnostics) in files {
            if !diagnostics.is_empty() {
                self.published.insert(uri.clone());
            }
            let mut params = vec![
                ("uri".to_owned(), string(uri.as_str())),
                ("diagnostics".to_owned(), Json::Array(diagnostics)),
            ];
            if let Some(document) = self.documents.get(&uri)
                && document.version != Json::Null
            {
                params.push(("version".to_owned(), document.version.clone()));
            }
            let params = Json::Object(params);
            let message = rpc::notification("textDocument/publishDiagnostics", params);
            rpc::write(&mut self.output, &message)?;
        }
        Ok(())
    }

    fn analyze(&self) -> Vec<Analysis> {
        let overlay: HashMap<PathBuf, String> = self
            .documents
            .values()
            .filter_map(|d| Some((d.path.clone()?, d.text.clone())))
            .collect();
        let mut files: Vec<PathBuf> = overlay
            .keys()
            .filter(|p| p.extension().is_some_and(|e| e == "lf"))
            .cloned()
            .collect();
        files.sort();
        let options = Options {
            cache: self.cache,
            overlay,
            ..Options::default()
        };
        // A bug that one half-written buffer hits must not end the session
        match std::panic::catch_unwind(|| check::analyze(&files, &options)) {
            Ok(Ok(analyses)) => analyses,
            Ok(Err(err)) => {
                eprintln!("error: cannot check the open files: {err:?}");
                Vec::new()
            }
            Err(_) => {
                eprintln!(
                    "error: the check stopped; this is a bug in lingua, please report it with the source that caused it"
                );
                Vec::new()
            }
        }
    }

    fn uri_of(&self, path: &Path) -> String {
        self.documents
            .iter()
            .find(|(_, d)| d.path.as_deref() == Some(path))
            .map_or_else(|| file_uri(path), |(uri, _)| uri.clone())
    }

    // ---- requests

    // The analysis that holds the document `uri`, its path in it, and its text
    fn analysis(&self, uri: &str) -> Option<(&Analysis, &str, &str)> {
        let path = self.documents.get(uri)?.path.as_deref()?;
        self.analyses.iter().find_map(|analysis| {
            let file = path.strip_prefix(analysis.root()).ok()?.to_str()?;
            Some((analysis, file, analysis.text(file)?))
        })
    }

    fn hover(&self, uri: &str, params: &Json) -> Option<Json> {
        let (analysis, file, text) = self.analysis(uri)?;
        let at = location(text, params.get("position")?)?;
        let (span, found) = analysis.hover(file, at)?;
        let contents = object([
            ("kind", string("markdown")),
            ("value", string(format!("```lingua\n{found}\n```"))),
        ]);
        Some(object([
            ("contents", contents),
            ("range", range(text, span)),
        ]))
    }

    fn definition(&self, uri: &str, params: &Json) -> Option<Json> {
        let (analysis, file, text) = self.analysis(uri)?;
        let at = location(text, params.get("position")?)?;
        let (file, span) = analysis.definition(file, at)?;
        Some(object([
            ("uri", string(self.uri_of(&analysis.root().join(file)))),
            ("range", range(analysis.text(file)?, span)),
        ]))
    }

    // Each mechanical edit of the diagnostics on the requested lines
    fn code_actions(&self, uri: &str, params: &Json) -> Option<Json> {
        let line = |end: &str| index(params.get("range")?.get(end)?, "line")?.checked_add(1);
        let (first, last) = (line("start")?, line("end")?);
        let wanted = match params.get("context").and_then(|c| c.get("only")) {
            Some(Json::Array(kinds)) => kinds.contains(&string("quickfix")),
            _ => true,
        };
        if !wanted {
            return Some(Json::Array(Vec::new()));
        }
        let (analysis, file, _) = self.analysis(uri)?;
        let on_lines = |s: Span| s.start.line <= last && first <= s.end.line;
        let actions = analysis
            .diagnostics
            .iter()
            .filter(|d| d.path == file && d.span.is_some_and(on_lines))
            .flat_map(|d| d.edits.iter().map(move |edit| (d, edit)))
            .filter_map(|(d, edit)| {
                let change = object([
                    ("range", range(analysis.text(&edit.path)?, edit.span)),
                    ("newText", string(edit.replacement.as_str())),
                ]);
                let target = self.uri_of(&analysis.root().join(&edit.path));
                let changes = object([(target.as_str(), Json::Array(vec![change]))]);
                Some(object([
                    ("title", string(edit.title.as_str())),
                    ("kind", string("quickfix")),
                    ("diagnostics", Json::Array(vec![diagnostic(analysis, d)])),
                    ("edit", object([("changes", changes)])),
                ]))
            })
            .collect();
        Some(Json::Array(actions))
    }

    // One edit of the whole text, none when it is canonical, `null` when it does not parse
    fn formatting(&self, uri: &str, _: &Json) -> Option<Json> {
        let text = &self.documents.get(uri)?.text;
        let formatted = crate::fmt::format_source(text.as_bytes()).ok()?;
        if formatted == *text {
            return Some(Json::Array(Vec::new()));
        }
        let whole = Span {
            start: Location { line: 1, column: 1 },
            end: Location {
                line: text.split('\n').count(),
                column: usize::MAX,
            },
        };
        Some(Json::Array(vec![object([
            ("range", range(text, whole)),
            ("newText", string(formatted)),
        ])]))
    }
}

fn capabilities() -> Json {
    let yes = || Json::Bool(true);
    // 1: the whole text on each change
    let sync = object([("openClose", yes()), ("change", number(1)), ("save", yes())]);
    let actions = object([("codeActionKinds", Json::Array(vec![string("quickfix")]))]);
    let server = object([
        ("name", string("lingua")),
        ("version", string(env!("CARGO_PKG_VERSION"))),
    ]);
    let capabilities = object([
        ("positionEncoding", string("utf-16")),
        ("textDocumentSync", sync),
        ("hoverProvider", yes()),
        ("definitionProvider", yes()),
        ("codeActionProvider", actions),
        ("documentFormattingProvider", yes()),
    ]);
    object([("capabilities", capabilities), ("serverInfo", server)])
}

fn diagnostic(analysis: &Analysis, d: &Diagnostic) -> Json {
    let top = Location { line: 1, column: 1 };
    let span = d.span.unwrap_or(Span {
        start: top,
        end: top,
    });
    let range = if let Some(text) = analysis.text(&d.path) {
        range(text, span)
    } else {
        // `lingua.toml` or a `provided/` file: the diagnostic has only its first line
        let end = if span.end.line == span.start.line {
            span.end.column
        } else {
            usize::MAX
        };
        let at = |column| position(&d.line, span.start.line, column);
        object([("start", at(span.start.column)), ("end", at(end))])
    };
    let fault = if d.fault { "fault: " } else { "" };
    let mut message = format!("{fault}{}", d.summary);
    if let Some(help) = &d.help {
        let _ = write!(message, "\nhelp: {help}");
    }
    let mut members = vec![
        ("range".to_owned(), range),
        // 1: an error
        ("severity".to_owned(), number(1)),
        ("source".to_owned(), string("lingua")),
    ];
    if let Some(text) = check::explain(d.code) {
        let _ = write!(message, "\n\n{}: {text}", d.code);
        let description = object([("href", string(CATALOG_URL))]);
        members.push(("code".to_owned(), string(d.code)));
        members.push(("codeDescription".to_owned(), description));
    }
    members.push(("message".to_owned(), string(message)));
    Json::Object(members)
}

// ---- positions: Lingua's are 1-based lines and Unicode scalar columns, the protocol's
// 0-based lines and UTF-16 code units

fn line_of(text: &str, line: usize) -> &str {
    let line = text.split('\n').nth(line).unwrap_or("");
    line.strip_suffix('\r').unwrap_or(line)
}

// `column` in `text`, which is line `line` of its file
fn position(text: &str, line: usize, column: usize) -> Json {
    let before = text.chars().take(column.saturating_sub(1));
    object([
        ("line", number(line.saturating_sub(1))),
        ("character", number(before.map(char::len_utf16).sum())),
    ])
}

fn range(text: &str, span: Span) -> Json {
    let at = |at: Location| {
        let line = line_of(text, at.line.saturating_sub(1));
        position(line, at.line, at.column)
    };
    object([("start", at(span.start)), ("end", at(span.end))])
}

fn index(json: &Json, key: &str) -> Option<usize> {
    match json.get(key)? {
        Json::Number(n) => n.parse().ok(),
        _ => None,
    }
}

// The scalar at or around the protocol's `position`; past the end of a line, its end
fn location(text: &str, position: &Json) -> Option<Location> {
    let (line, character) = (index(position, "line")?, index(position, "character")?);
    let mut units = 0;
    let before = line_of(text, line)
        .chars()
        .take_while(|c| {
            units += c.len_utf16();
            units <= character
        })
        .count();
    Some(Location {
        line: line.checked_add(1)?,
        column: before + 1,
    })
}

// ---- `file:` URIs

// The path a `file:` URI names, canonical when its directory exists
// ponytail: Unix paths only; strip the slash before a drive letter if lingua builds on Windows
fn path_of(uri: &str) -> Option<PathBuf> {
    let rest = uri.strip_prefix("file://")?;
    let mut encoded = rest[rest.find('/')?..].bytes();
    let mut bytes = Vec::with_capacity(encoded.len());
    while let Some(b) = encoded.next() {
        bytes.push(if b == b'%' {
            let mut digit = || char::from(encoded.next()?).to_digit(16);
            u8::try_from(digit()? * 16 + digit()?).ok()?
        } else {
            b
        });
    }
    let path = PathBuf::from(String::from_utf8(bytes).ok()?);
    Some(match std::fs::canonicalize(path.parent()?) {
        Ok(directory) => directory.join(path.file_name()?),
        Err(_) => path,
    })
}

fn file_uri(path: &Path) -> String {
    let mut out = String::from("file://");
    for b in path.to_string_lossy().bytes() {
        if b.is_ascii_alphanumeric() || b"/-._~".contains(&b) {
            out.push(char::from(b));
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn columns_convert_between_scalars_and_utf16_units() {
        let text = "é😀x\r\n";
        for (column, units) in [(1, 0), (2, 1), (3, 3), (4, 4), (9, 4)] {
            let at = Location { line: 1, column };
            let wire = range(text, Span { start: at, end: at });
            let found = index(wire.get("start").unwrap(), "character");
            assert_eq!(found, Some(units), "column {column}");
        }
        for (units, column) in [(0, 1), (1, 2), (2, 2), (3, 3), (4, 4), (99, 4)] {
            let wire = object([("line", number(0)), ("character", number(units))]);
            let found = location(text, &wire).unwrap();
            assert_eq!(found, Location { line: 1, column }, "unit {units}");
        }
    }

    #[test]
    fn file_uris_round_trip() {
        let path = Path::new("/no such/dir é/a%b.lf");
        let uri = file_uri(path);
        assert_eq!(uri, "file:///no%20such/dir%20%C3%A9/a%25b.lf");
        assert_eq!(path_of(&uri).as_deref(), Some(path));
        let hosted = path_of("file://localhost/no-such/a.lf");
        assert_eq!(hosted, Some(PathBuf::from("/no-such/a.lf")));
        for bad in ["untitled:a", "file:///%4", "file:///%zz", "file://host"] {
            assert_eq!(path_of(bad), None, "{bad}");
        }
    }
}

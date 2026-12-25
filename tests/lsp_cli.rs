//! `lingua lsp` through the real binary: JSON-RPC frames over piped stdio, as an editor
//! speaks them.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

use lingua::json::{self, Json};

const MONEY: &str = "\
type Cents = Int at least 0

type Percent = Int in 0 through 99

const limit: Int = 40 + 2

fn double(amount: Cents) -> Cents
  pure
  example \"two\"
    amount: 1
    -> 2
  end

  return amount + amount
end fn double
";

const SHOP: &str = "\
import Percent, double, limit from \"money\"

type Line
  price: Int
  share: Percent
end type Line

fn share(line: Line) -> Int
  pure
  example \"one\"
    line: Line(price: 1, share: 2)
    -> 44
  end

  let wide = line.share
  let note = \"😀 {wide}\"
  log(note)
  return wide + limit
end fn share
";

fn workdir(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("lsp_cli")
        .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("lingua.toml"), "version = \"lingua1\"\n").unwrap();
    dir
}

fn quoted(text: &str) -> String {
    json::stringify(&Json::String(text.to_owned()))
}

fn uri(dir: &Path, file: &str) -> String {
    format!("file://{}", dir.join(file).display())
}

fn at<'a>(json: &'a Json, path: &str) -> &'a Json {
    path.split('.')
        .fold(json, |json, key| match (json, key.parse::<usize>()) {
            (Json::Array(items), Ok(i)) => &items[i],
            _ => json
                .get(key)
                .unwrap_or_else(|| panic!("no `{path}` in {}", json::stringify(json))),
        })
}

fn text<'a>(json: &'a Json, path: &str) -> &'a str {
    at(json, path).as_str().unwrap()
}

fn items<'a>(json: &'a Json, path: &str) -> &'a [Json] {
    match at(json, path) {
        Json::Array(items) => items,
        other => panic!("`{path}` is {}", json::stringify(other)),
    }
}

// `l:c-l:c`, zero-based, as the wire has it
fn range(json: &Json) -> String {
    let n = |path| json::stringify(at(json, path));
    format!(
        "{}:{}-{}:{}",
        n("start.line"),
        n("start.character"),
        n("end.line"),
        n("end.character")
    )
}

struct Client {
    child: Child,
    input: Option<ChildStdin>,
    output: BufReader<ChildStdout>,
    next: usize,
    published: HashMap<String, Vec<Json>>,
}

impl Client {
    fn spawn(args: &[&str]) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_lingua"))
            .arg("lsp")
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        Client {
            input: child.stdin.take(),
            output: BufReader::new(child.stdout.take().unwrap()),
            child,
            next: 0,
            published: HashMap::new(),
        }
    }

    fn start(args: &[&str]) -> Self {
        let mut client = Client::spawn(args);
        let result = client.request("initialize", "{\"capabilities\":{}}");
        assert_eq!(
            at(&result, "capabilities.hoverProvider"),
            &Json::Bool(true),
            "{}",
            json::stringify(&result)
        );
        assert_eq!(text(&result, "capabilities.positionEncoding"), "utf-16");
        client.notify("initialized", "{}");
        client
    }

    fn send(&mut self, body: &str) {
        let input = self.input.as_mut().unwrap();
        write!(input, "Content-Length: {}\r\n\r\n{body}", body.len()).unwrap();
        input.flush().unwrap();
    }

    fn notify(&mut self, method: &str, params: &str) {
        self.send(&format!(
            "{{\"jsonrpc\":\"2.0\",\"method\":\"{method}\",\"params\":{params}}}"
        ));
    }

    fn read(&mut self) -> Json {
        let mut length = 0;
        loop {
            let mut line = String::new();
            assert_ne!(self.output.read_line(&mut line).unwrap(), 0, "closed");
            match line.trim_end().strip_prefix("Content-Length: ") {
                Some(n) => length = n.parse().unwrap(),
                None if line == "\r\n" => break,
                None => panic!("not a header: {line:?}"),
            }
        }
        let mut body = vec![0; length];
        self.output.read_exact(&mut body).unwrap();
        json::parse(&String::from_utf8(body).unwrap()).unwrap()
    }

    // Keeps a `publishDiagnostics`, and says for which URI
    fn published(&mut self, message: &Json) -> String {
        assert_eq!(text(message, "method"), "textDocument/publishDiagnostics");
        let uri = text(message, "params.uri").to_owned();
        let diagnostics = items(message, "params.diagnostics").to_vec();
        self.published.insert(uri.clone(), diagnostics);
        uri
    }

    // The whole response to one request, past any notification
    fn respond(&mut self, method: &str, params: &str) -> Json {
        self.next += 1;
        let id = self.next;
        self.send(&format!(
            "{{\"jsonrpc\":\"2.0\",\"id\":{id},\"method\":\"{method}\",\"params\":{params}}}"
        ));
        loop {
            let message = self.read();
            if message.get("id") == Some(&Json::Number(id.to_string())) {
                return message;
            }
            self.published(&message);
        }
    }

    fn request(&mut self, method: &str, params: &str) -> Json {
        at(&self.respond(method, params), "result").clone()
    }

    // The last `publishDiagnostics` for `uri` before the answer to a request, which waits
    // for the check of every edit sent before it
    fn diagnostics(&mut self, uri: &str) -> Vec<Json> {
        self.on("textDocument/hover", uri, 0, 0);
        self.published[uri].clone()
    }

    fn open(&mut self, uri: &str, source: &str) -> Vec<Json> {
        self.notify(
            "textDocument/didOpen",
            &format!(
                "{{\"textDocument\":{{\"uri\":{},\"languageId\":\"lingua\",\"version\":1,\"text\":{}}}}}",
                quoted(uri),
                quoted(source)
            ),
        );
        // It publishes without being asked
        loop {
            let message = self.read();
            if self.published(&message) == uri {
                return self.published[uri].clone();
            }
        }
    }

    fn change(&mut self, uri: &str, source: &str) {
        self.notify(
            "textDocument/didChange",
            &format!(
                "{{\"textDocument\":{{\"uri\":{},\"version\":2}},\"contentChanges\":[{{\"text\":{}}}]}}",
                quoted(uri),
                quoted(source)
            ),
        );
    }

    fn on(&mut self, method: &str, uri: &str, line: usize, character: usize) -> Json {
        self.request(
            method,
            &format!(
                "{{\"textDocument\":{{\"uri\":{}}},\"position\":{{\"line\":{line},\"character\":{character}}}}}",
                quoted(uri)
            ),
        )
    }

    fn hover(&mut self, uri: &str, line: usize, character: usize) -> String {
        let hover = self.on("textDocument/hover", uri, line, character);
        text(&hover, "contents.value").to_owned()
    }

    fn definition(&mut self, uri: &str, line: usize, character: usize) -> (String, String) {
        let found = self.on("textDocument/definition", uri, line, character);
        (text(&found, "uri").to_owned(), range(at(&found, "range")))
    }

    fn actions(&mut self, uri: &str, line: usize) -> Vec<Json> {
        let result = self.request(
            "textDocument/codeAction",
            &format!(
                "{{\"textDocument\":{{\"uri\":{}}},\"range\":{{\"start\":{{\"line\":{line},\"character\":0}},\"end\":{{\"line\":{line},\"character\":99}}}},\"context\":{{\"diagnostics\":[]}}}}",
                quoted(uri)
            ),
        );
        match result {
            Json::Array(actions) => actions,
            other => panic!("{}", json::stringify(&other)),
        }
    }

    fn stop(mut self) {
        assert_eq!(self.request("shutdown", "null"), Json::Null);
        self.notify("exit", "null");
        assert_eq!(self.child.wait().unwrap().code(), Some(0));
        let mut rest = String::new();
        self.output.read_to_string(&mut rest).unwrap();
        assert_eq!(rest, "");
    }
}

fn codes(diagnostics: &[Json]) -> Vec<&str> {
    diagnostics.iter().map(|d| text(d, "code")).collect()
}

#[test]
fn hover_definition_and_formatting_across_modules() {
    let dir = workdir("navigate");
    std::fs::write(dir.join("money.lf"), MONEY).unwrap();
    std::fs::write(dir.join("shop.lf"), SHOP).unwrap();
    let (money, shop) = (uri(&dir, "money.lf"), uri(&dir, "shop.lf"));
    let mut client = Client::start(&["--stdio"]);
    assert_eq!(client.open(&shop, SHOP), []);

    // A local by its synthesized type, with the exact range behind the name
    assert_eq!(
        client.hover(&shop, 17, 10),
        "```lingua\nlet wide: Percent\ntype Percent = Int in 0 through 99\n```"
    );
    assert_eq!(
        client.definition(&shop, 17, 10),
        (shop.clone(), "14:6-14:10".to_owned())
    );
    // A folded const, a type, and a function from another module
    assert_eq!(
        client.hover(&shop, 17, 18),
        "```lingua\nconst limit: Int = 42\n```"
    );
    assert_eq!(
        client.definition(&shop, 17, 18),
        (money.clone(), "4:6-4:11".to_owned())
    );
    assert_eq!(
        client.hover(&shop, 4, 11),
        "```lingua\ntype Percent = Int in 0 through 99\n```"
    );
    assert_eq!(
        client.hover(&shop, 0, 18),
        "```lingua\nfn double(amount: Cents) -> Cents\n  pure\n```"
    );
    // A field, at its use
    assert_eq!(
        client.hover(&shop, 14, 20),
        "```lingua\nshare: Percent\ntype Percent = Int in 0 through 99\n```"
    );
    assert_eq!(
        client.definition(&shop, 14, 20),
        (shop.clone(), "4:2-4:7".to_owned())
    );
    // A parameter, and a name in a text hole after a character two UTF-16 units wide
    assert_eq!(
        client.definition(&shop, 14, 14),
        (shop.clone(), "7:9-7:13".to_owned())
    );
    assert_eq!(client.hover(&shop, 15, 18), client.hover(&shop, 17, 10));
    let hover = client.on("textDocument/hover", &shop, 15, 18);
    assert_eq!(range(at(&hover, "range")), "15:18-15:22");
    // Nothing under a blank line
    assert_eq!(client.on("textDocument/hover", &shop, 1, 0), Json::Null);
    assert_eq!(
        client.on("textDocument/definition", &shop, 1, 0),
        Json::Null
    );

    // Formatting reads the buffer, not the disk
    let format = |uri: &str| {
        format!(
            "{{\"textDocument\":{{\"uri\":{}}},\"options\":{{}}}}",
            quoted(uri)
        )
    };
    let clean = client.request("textDocument/formatting", &format(&shop));
    assert_eq!(clean, Json::Array(vec![]));
    client.change(&shop, &SHOP.replace("wide + limit", "wide   +limit"));
    let edits = client.request("textDocument/formatting", &format(&shop));
    assert_eq!(text(&edits, "0.newText"), SHOP);
    assert_eq!(range(at(&edits, "0.range")), "0:0-19:0");
    client.stop();
}

// Every definition in the acceptance corpus lands on the same name, and each name hovers
#[test]
fn corpus_names_resolve_to_themselves() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/corpus");
    let mut client = Client::start(&[]);
    let mut resolved = 0;
    for file in ["money.lf", "order.lf", "fulfillment.lf", "assert.lf"] {
        let source = std::fs::read_to_string(dir.join(file)).unwrap();
        let here = uri(&dir, file);
        assert_eq!(client.open(&here, &source), []);
        for token in lingua::lex::lex_source(source.as_bytes()).unwrap() {
            let lingua::lex::TokenKind::Identifier(name) = token.kind else {
                continue;
            };
            let (line, column) = (token.location.line - 1, token.location.column - 1);
            let found = client.on("textDocument/definition", &here, line, column);
            if found == Json::Null {
                continue;
            }
            resolved += 1;
            let target = text(&found, "uri").strip_prefix("file://").unwrap();
            let target = std::fs::read_to_string(target).unwrap();
            let shown = range(at(&found, "range"));
            let start = shown.split('-').next().unwrap();
            let (l, c) = start.split_once(':').unwrap();
            let at_target = target.lines().nth(l.parse().unwrap()).unwrap();
            assert!(
                at_target[c.parse().unwrap()..].starts_with(&name),
                "{file}:{line}:{column}: `{name}` -> {shown}"
            );
            client.hover(&here, line, column);
        }
    }
    assert!(resolved > 200, "{resolved}");

    let source = std::fs::read_to_string(dir.join("fulfillment.lf")).unwrap();
    let call = source
        .lines()
        .position(|l| l.contains("db.open_orders"))
        .unwrap();
    let column = source
        .lines()
        .nth(call)
        .unwrap()
        .find("db.open_orders")
        .unwrap();
    let here = uri(&dir, "fulfillment.lf");
    let resource = client.hover(&here, call, column);
    assert!(resource.contains("resource db\n  fn "), "{resource}");
    assert_eq!(client.hover(&here, call, column + 3), resource);
    client.stop();
}

#[test]
fn diagnostics_follow_the_unsaved_buffers() {
    let dir = workdir("overlay");
    std::fs::write(dir.join("money.lf"), MONEY).unwrap();
    let (money, shop) = (uri(&dir, "money.lf"), uri(&dir, "shop.lf"));
    let mut client = Client::start(&[]);
    // `shop.lf` is only a buffer
    assert_eq!(client.open(&shop, SHOP), []);

    // A live example failure, seen without saving, with its explanation
    let failing = MONEY.replace("    -> 2\n", "    -> 3\n");
    let found = client.open(&money, &failing);
    assert_eq!(codes(&found), ["L043"], "{}", json::stringify(&found[0]));
    assert!(text(&found[0], "codeDescription.href").contains("lingua1.md"));
    assert!(
        text(&found[0], "message").contains("L043: "),
        "{}",
        text(&found[0], "message")
    );
    client.change(&money, MONEY);
    assert_eq!(client.diagnostics(&money), []);

    // An importer is checked against its import's buffer
    client.change(&money, &MONEY.replace("const limit", "const cap"));
    assert_eq!(codes(&client.diagnostics(&shop)), ["L010"]);
    // Closing the buffer goes back to the disk
    client.notify(
        "textDocument/didClose",
        &format!("{{\"textDocument\":{{\"uri\":{}}}}}", quoted(&money)),
    );
    assert_eq!(client.diagnostics(&shop), []);

    // Columns count UTF-16 units: the emoji before the error is two
    let wide = "fn f() -> Text\n  pure\n  example \"e\"\n    -> \"\"\n  end\n\n  return \"😀{nope}\"\nend fn f\n";
    client.change(&shop, wide);
    let found = client.diagnostics(&shop);
    assert_eq!(codes(&found), ["L011"]);
    assert_eq!(range(at(&found[0], "range")), "6:13-6:17");

    // Broken source is a diagnostic, and has no formatting
    client.change(&shop, "fn\n");
    assert_eq!(codes(&client.diagnostics(&shop)), ["L001"]);
    let edits = client.request(
        "textDocument/formatting",
        &format!("{{\"textDocument\":{{\"uri\":{}}}}}", quoted(&shop)),
    );
    assert_eq!(edits, Json::Null);
    assert!(!dir.join("shop.lf").exists());
    client.stop();
}

#[test]
fn mechanical_edits_are_code_actions() {
    let dir = workdir("actions");
    for file in ["money.lf", "promos.lf"] {
        let from = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/providers")
            .join(file);
        std::fs::copy(from, dir.join(file)).unwrap();
    }
    let shop_source = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/providers/shop.lf"),
    )
    .unwrap();
    let shop = uri(&dir, "shop.lf");
    let mut client = Client::start(&[]);
    assert_eq!(codes(&client.open(&shop, &shop_source)), ["L079"]);
    let actions = client.actions(&shop, 2);
    assert_eq!(actions.len(), 1);
    assert_eq!(text(&actions[0], "title"), "import Cents from \"money\"");
    assert_eq!(text(&actions[0], "kind"), "quickfix");
    let changes = at(&actions[0], "edit.changes").get(&shop).unwrap();
    assert_eq!(text(changes, "0.newText"), "import Cents from \"money\"\n");
    assert_eq!(range(at(changes, "0.range")), "0:0-0:0");
    assert_eq!(client.actions(&shop, 0), []);

    // With the import, the expanded type shows, and the server writes no cache
    client.change(
        &shop,
        &format!("import Cents from \"money\"\n{shop_source}"),
    );
    assert_eq!(client.diagnostics(&shop), []);
    let hover = client.hover(&shop, 3, 6);
    assert!(hover.contains("  AmountOff(Cents)\n"), "{hover}");
    assert!(!dir.join("provided").exists());

    let missing = "\
type Side
  Left
  Right
end type Side

fn name(side: Side) -> Text
  pure
  example \"left\"
    side: Left
    -> \"left\"
  end

  return match side
    Left -> \"left\"
    ARM
  end
end fn name
";
    client.change(&shop, &missing.replace("    ARM\n", ""));
    assert_eq!(codes(&client.diagnostics(&shop)), ["L031"]);
    let actions = client.actions(&shop, 12);
    let changes = at(&actions[0], "edit.changes").get(&shop).unwrap();
    assert_eq!(text(changes, "0.newText"), "    Right -> ...\n");

    client.change(&shop, &missing.replace("ARM", "_ -> \"right\""));
    assert_eq!(codes(&client.diagnostics(&shop)), ["L032"]);
    let actions = client.actions(&shop, 14);
    let changes = at(&actions[0], "edit.changes").get(&shop).unwrap();
    assert_eq!(text(changes, "0.newText"), "Right -> \"right\"");
    client.stop();
}

#[test]
fn provider_effects_wait_for_live() {
    let source = "const greeting: Text\n  reads fs\n  = fs.read(\"hi.txt\") or fail \"no hi\"\n";
    let dir = workdir("effects");
    std::fs::write(dir.join("hi.txt"), "hi").unwrap();
    let file = uri(&dir, "a.lf");
    let mut client = Client::start(&[]);
    let found = client.open(&file, source);
    assert_eq!(codes(&found), ["L071"]);
    assert!(text(&found[0], "message").contains("--live"));
    client.stop();
    let mut client = Client::start(&["--live"]);
    assert_eq!(client.open(&file, source), []);
    assert_eq!(
        client.hover(&file, 0, 8),
        "```lingua\nconst greeting: Text\n  reads fs\n  = \"hi\"\n```"
    );
    client.stop();
}

#[test]
fn the_compile_program_is_checked_as_one() {
    let source = "\
fn main() -> Nothing
  writes build

  build.submit(Job(paths: [\"a.lf\"], profile: Debug, target: Default, output: \"a\"))
  return nothing
end fn main
";
    let dir = workdir("program");
    let file = uri(&dir, "build.lf");
    let mut client = Client::start(&[]);
    let broken = source.replace("submit", "send");
    assert_eq!(codes(&client.open(&file, &broken)), ["L011"]);
    client.change(&file, source);
    assert_eq!(client.diagnostics(&file), []);
    let hover = client.hover(&file, 3, 16);
    assert!(hover.contains("  profile: Profile\n"), "{hover}");
    // Its declaration is in no file
    assert_eq!(
        client.on("textDocument/definition", &file, 3, 16),
        Json::Null
    );
    client.stop();
}

#[test]
fn the_protocol_errors_are_json_rpc_errors() {
    let mut client = Client::spawn(&[]);
    let code = |message: &Json| json::stringify(at(message, "error.code"));
    let early = client.respond("textDocument/hover", "{}");
    assert_eq!(code(&early), "-32002");
    client.request("initialize", "{}");
    let unknown = client.respond("textDocument/rename", "{}");
    assert_eq!(code(&unknown), "-32601");
    let bad = client.respond("textDocument/hover", "{}");
    assert_eq!(code(&bad), "-32602");
    client.send("{");
    assert_eq!(code(&client.read()), "-32700");
    client.notify("$/cancelRequest", "{\"id\":1}");
    client.request("shutdown", "null");
    let late = client.respond("textDocument/hover", "{}");
    assert_eq!(code(&late), "-32600");
    client.notify("exit", "null");
    assert_eq!(client.child.wait().unwrap().code(), Some(0));

    // `exit`, or a closed pipe, without `shutdown` is a failure
    let mut client = Client::spawn(&[]);
    client.notify("exit", "null");
    assert_eq!(client.child.wait().unwrap().code(), Some(1));
    let mut client = Client::spawn(&[]);
    drop(client.input.take());
    assert_eq!(client.child.wait().unwrap().code(), Some(1));
    let mut client = Client::spawn(&["--port"]);
    assert_eq!(client.child.wait().unwrap().code(), Some(2));
}

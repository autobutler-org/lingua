# Runtime Resources and the Host ABI

| | |
|---|---|
| **Document** | Design of runtime resources for `lingua1`: `stdio`, runtime `fs`, exit codes, and the Host ABI for user resources (issue #146) |
| **Author** | placeholder |
| **Date** | 2026-12-25 |
| **Status** | Accepted. The [amendments](#amendments-to-lingua1md) are in force. [lingua1.md](lingua1.md) is normative for the language and [build.md](build.md) for the backend. Where this page and they disagree, they win. This page is normative for the [Host ABI](#host-abi), and the programs, the header, and the fingerprint in [Worked examples](#worked-examples) are normative inputs and outputs. The code follows in the later steps of the [plan](#implementation-plan) |
| **Audience** | Engineers changing `src/check`, `src/eval`, and `src/build`, and anyone writing a host adapter |

Before this design, a built Lingua binary could write to stderr with `log`, read the clock, and read its arguments. It could not read stdin, write stdout, open a file, or choose its exit code. A program that called a `resource` operation, such as `db.open_orders` in `fulfillment.lf`, could not be built at all: it was `L072`, because `lingua1.md` left the Host ABI open. This design adds the four missing capabilities and specifies that ABI.

---

## Overview

```lingua
fn main() -> Int in 0 through 255
  writes stdio
  example "echoes one line"
    stdio: StdioScript(stdin: "hi\n", stdout: "hi\n")
    -> 0
  end

  match stdio.read_line()
    Ok(NextLine(line)) ->
      stdio.write_stdout("{line}\n") or return 1
      return 0
    Ok(EndOfInput) -> return 0
    Err(_) -> return 1
  end
end fn main
```

- `stdio` is a prelude resource: `read_line`, `read_all`, and `write_stdout`, under `reads stdio` and `writes stdio`.
- `fs.read_text` and `fs.write_text` are the runtime file operations, under `reads fs` and `writes fs` on a function. `fs.read` stays the comptime operation.
- `main` may return an integer in `0 through 255`, which is the exit code. There is no `exit` operation.
- `main`, and only `main`, may have several effect lines.
- Examples of these effects run against an in-memory stdin, stdout, and file set. No example touches the host.
- A user `resource` is implemented by a host adapter: a shared library with a C ABI, named on the command line by `lingua build --adapter fulfillment.db=PATH`.
- `lingua header FILE` prints the C header an adapter implements.
- The compiler generates the code that copies values across the boundary. It validates everything the adapter returns, and a malformed value is a fault, `L080`.
- `L072` stays, and means that a user resource in the link set has no adapter.

---

## Goals & Non-Goals

### Goals

- A Lingua program can be an ordinary Unix filter: read stdin, write stdout, report errors on stderr, and return an exit code.
- `fulfillment.lf`, with a `main`, builds to a native binary that calls a real database client.
- Every effect is written on the function that has it, and stays on the lattice.
- Examples stay deterministic and sandboxed. They gain the ability to check what a function wrote.
- `lingua run` and the built binary give the same stdout, the same `Result`s, and the same exit code for every program both can run.
- A value that crosses the Host ABI has its declared type afterward, or the program stops. Neither side frees memory the other allocated.
- No new crate dependency, no `unsafe` in the compiler, and no C toolchain needed by `lingua build`.

### Non-Goals

- Pointers, handles, `unsafe`, or foreign declarations in Lingua source. A source file cannot name a library.
- Callbacks from an adapter into Lingua, asynchronous operations, or streaming results.
- More than one operation on a user resource, or exporting one. Both stay as `lingua1.md` has them.
- Effect rows on ordinary functions.
- Binary data. `Text` is UTF-8, so a file that is not UTF-8 is an `Err`.
- Directory listing, deletion, permissions, file handles, appending, or environment variables.
- Static archives of foreign code. See [Alternatives Considered](#alternatives-considered).
- `http_get` at run time. It stays a provider operation.

---

## Key Decisions

**The exit code is `main`'s return value.** `main` returns `Nothing`, which is exit 0 as today, or an integer type whose range lies inside `0 through 255`. The bound is the POSIX exit status, so no value is truncated: `return 256` is `L024`, and a `main` that returns plain `Int` is `L075`. The nominal `type ExitCode = Int in 0 through 255` is legal. Rejected: an `exit(code)` operation. It would be a second way to leave a function, with no value for an example to compare, and `L012` and `L018` would each need a new diverging form. A helper that wants to end the program returns a value that `main` maps to a code. Touches: Entry, `L075`.

**`stdio` is a prelude resource with several operations.** The one-operation rule exists because a user resource's example script is a list of one return type. `stdio` has a [script of its own](#example-scripts), so the reason does not apply. The name is an ordinary identifier, and `stdio.read_line()` already parses as `db.open_orders()` does. Rejected: ambient `print`, like `log`. `log` is exempt from the lattice because nothing observes it. A program's stdout is its result, and an effect that a caller cannot see is the thing the lattice prevents. Rejected: separate `stdin` and `stdout` resources. A function has one effect, so a prompt-and-read helper would be impossible. Touches: Prelude, [Effects](lingua1.md#effects).

**Runtime `fs` has new operation names.** `fs.read` resolves against the source root, runs during `lingua check`, caps at 1 MiB, and returns `FsError`, whose `EscapesRoot` has no meaning at run time. The runtime operation resolves against the working directory, runs in the binary, and can be refused by the operating system. Two behaviors under one name would make a `const` and a `let` with the same call read different files. The names are therefore `fs.read` at comptime, and `fs.read_text` and `fs.write_text` at run time. `reads fs` keeps one spelling, and its position decides which operation it grants: on a `const`, a generative type, or a `comptime` block it grants `fs.read`, and on a function it grants `fs.read_text`. Rejected: adding variants to `FsError`. It is a closed sum, so every existing match on it would become `L031`. Touches: `fs-read` in the grammar, `L025`.

**One error type, `IoError`, for `stdio` and `fs`.** Bare `or return` needs equal error types. With one sum, a function that reads a file and a function that writes stdout compose without mapping. Touches: Prelude.

**Only `main` may list several effects.** A tool that reads a file and prints a report needs `reads fs` and `writes stdio`. `lingua1` gives a function exactly one effect, on purpose. `main` is where the parts are assembled, so it alone may have several effect lines, one effect per line. Each helper keeps one effect, and values flow between helpers through `main`. Rejected: effect rows on every function, which is the `lingua1` non-goal and removes the pressure to keep logic pure. Rejected: a single effect such as `writes host` that covers everything. It says nothing, and every program would use it. Touches: `fn-decl`, `L025`, the untyped AST.

**A user resource is a shared library, linked by the import table that exists.** build.md already fills GOT slots from `DT_NEEDED` and `LC_LOAD_DYLIB` libraries. An adapter adds one library and two symbols. On Linux it requires `--dynamic`, because a static binary has no loader. The adapter can be written in any language that exports C functions. Rejected: a static archive and an adapter compiled from source at build time, both in [Alternatives Considered](#alternatives-considered). Touches: [Link modes and imports](build.md#link-modes-and-imports).

**The boundary layout is separate from the internal layout.** The words in [Value representation](build.md#value-representation) are internal, and the open work on reference counting and register calling will change them. The Host ABI has its own versioned C layout, and the compiler generates a stub per operation that converts. Rejected: publishing the internal layout. It would save the copy and freeze the backend. Touches: lowering.

**Two pointers, whatever the signature.** Every operation is `void op(const in *, out *)`. The rules for passing structs by value and for arguments past the sixth differ between SysV amd64, AAPCS64, and Apple's variant. Two pointers are passed the same way on all three, so there is one call shim per architecture. Touches: C shims.

**Each side frees what it allocated.** Arguments belong to Lingua and are borrowed for the call. A result belongs to the adapter. Lingua copies it into its own heap and then calls the adapter's `release`, once. Rejected: an allocator callback handed to the adapter. It needs a C-callable entry into Lingua code, which nothing else in the design needs. Rejected: a caller-supplied buffer with a retry when it is too small. A retry repeats a write. Touches: the stub.

**The symbol name carries the signature.** The exported name ends in a fingerprint of the operation and every type it reaches. An adapter built against an older `Page` does not have the symbol the program imports, so the mismatch is `L081` at build time, or a loader error before `main`, and never a misread struct. Rejected: a version function the binary calls at startup. It is one more symbol and one more run-time failure for the same information. Touches: `lingua header`.

**The command line names the library.** `--adapter` is a flag, like `--dynamic`. [Security & Privacy](lingua1.md#security--privacy) states that a source file cannot request a library, and that stays true. Rejected: a `lingua.toml` key. The file travels with the source, so checking out a repository would choose the native code that `lingua build` links. Rejected: a field on `Job` in the compile prelude, for the same reason, and because it would break every positional `Job(...)`. Touches: CLI.

---

## Proposed Design

### Entry

`main`'s parameters are unchanged. Its return type is one of:

| Return type | Exit code when `main` returns |
|---|---|
| `Nothing` | 0 |
| an integer type, anonymous or nominal, whose range is inside `0 through 255` | the returned value |

Any other return type is `L075`, and its help is `use Nothing or Int in 0 through 255`. An exception or a fault still exits 1, so a program that wants its own failures told apart from a crash uses a code other than 1. The compile program's `main` still returns `Nothing`.

`lingua run` exits with the same code. Its own exit 1 (diagnostics) and 2 (usage) are then ambiguous with a program's, as `cargo run`'s are. A script that needs to tell them apart runs `lingua check` first.

**Effects of `main`.** `main` has one or more effect lines. Each is `pure`, `reads clock`, or `reads R` or `writes R`, where `R` is `stdio`, `fs`, or a resource declared in the same module. `pure` stands alone. A line that another line already covers, such as `reads stdio` beside `writes stdio`, is `L025`, and its help says which line to delete. `main` may call a function when at least one of its lines allows the call. A second effect line on any other function is `L001`, as now.

A resource is still private to its module, so a `main` that uses `db` is in the module that declares `db`.

### `stdio`

| Operation | Needs | Result |
|---|---|---|
| `stdio.read_line()` | `reads stdio` | `Result<StdinLine, IoError>` |
| `stdio.read_all()` | `reads stdio` | `Result<Text, IoError>` |
| `stdio.write_stdout(text)` | `writes stdio` | `Result<Nothing, IoError>` |

`read_line` returns `NextLine(text)` for the bytes up to the next U+000A, without it. A last line with no newline is returned if it is not empty. After that every call returns `EndOfInput`. A U+000D before the newline is kept, and `trim` removes it. `StdinLine` is a sum, not an empty `Text`, so a blank line and the end of input cannot be confused, and the loop is the `while` that `lingua1` already has:

```lingua
var next: StdinLine = stdio.read_line() or return Err(InputFailed)
while next is NextLine(line)
  set total = add_line(total, line) or return
  set next = stdio.read_line() or return Err(InputFailed)
end
```

`read_all` returns everything not yet read, which is `""` at the end of input. The two operations share one position in the stream. Input that is not UTF-8 is `Err(NotUtf8("stdin"))`, for that line or for the rest of the input, and those bytes are consumed. There is no size cap. Input larger than memory is `fault L047`, as any allocation is.

`write_stdout` writes the bytes and adds no newline. It returns after the operating system has accepted all of them, so there is no buffer to flush, and its output and `log`'s stay in call order. `ponytail:` one system call per `write_stdout`, so a program that prints a line at a time makes a call per line; a buffer flushed at exit, before a read, and before `log` is the upgrade.

A write to a closed pipe is `Err(IoFailed("stdout"))`, not a signal. The entry code ignores `SIGPIPE`, as the Rust runtime that hosts `lingua run` does, so both behave alike.

Writing to stderr stays `log`.

### Runtime `fs`

| Operation | Needs | Result |
|---|---|---|
| `fs.read_text(path)` | `reads fs` on a function | `Result<Text, IoError>` |
| `fs.write_text(path: p, text: t)` | `writes fs` on a function | `Result<Nothing, IoError>` |

`path` is a `Text`. Both parameters of `write_text` are `Text`, so both arguments are named (`L021`).

- A relative path resolves against the process's working directory. There is no root to escape. The binary has the permissions of the user who ran it, as any program does.
- A path that contains U+0000 is `Err(PathNotFound(path))`, and no system call is made. Truncating it would open a different file.
- `read_text` reads the whole file. There is no size cap.
- `write_text` creates the file with mode `0666` less the umask, or truncates it, then writes. It is not atomic: a failure can leave a partial file.
- Both close the file before they return.

`fs.read` on a function stays `L025`, and its help now names `fs.read_text`. `fs.read_text`, `fs.write_text`, or a `stdio` operation in a comptime context is `L060`. (`clock.now()` there stays `L025`.) `writes fs` on a `const`, a generative type, or a `comptime` block stays `L025`.

### Errors

```lingua
type IoError
  PathNotFound(Text)
  AccessDenied(Text)
  NotUtf8(Text)
  IoFailed(Text)
end type IoError
```

The payload is the subject: the path as the caller gave it, `"stdin"`, or `"stdout"`. `PathNotFound` is `ENOENT`, `AccessDenied` is `EACCES` or `EPERM`, and every other system error is `IoFailed`. The three named numbers are the same on Linux and darwin. The number behind an `IoFailed` is not in the value, because the rest differ by system and an example could not state one portably.

### Prelude additions

| Name | Definition | Notes |
|---|---|---|
| `stdio` | resource | operations above. In scope only under `reads stdio` or `writes stdio` |
| `StdinLine` | `NextLine(Text)`, `EndOfInput` | closed sum |
| `IoError` | `PathNotFound(Text)`, `AccessDenied(Text)`, `NotUtf8(Text)`, `IoFailed(Text)` | closed sum |
| `StdioScript` | `stdin: Text`, `stdout: Text` | product, for examples |
| `TextFile` | `path: Text`, `text: Text` | product, for examples |
| `FsScript` | `before: List<TextFile>`, `after: List<TextFile>` | product, for examples |

These are ordinary prelude names, so a module that declares one of them is `L017`. No `.lf` file in this repository does.

### Effects

```mermaid
flowchart BT
  pure[pure]
  rio[reads stdio]
  wio[writes stdio]
  rfs[reads fs]
  wfs[writes fs]
  rdb[reads db]
  wdb[writes db]
  rck[reads clock]
  pure --> rio --> wio
  pure --> rfs --> wfs
  pure --> rdb --> wdb
  pure --> rck
```

Each resource is its own chain, and the chains are incomparable. The rule for a call is the one in [Effects](lingua1.md#effects). Because `stdio` and `fs` are prelude resources, `reads stdio` is the same effect in every module. A function that has it can be imported and called from another module, which a user resource's functions cannot.

`build.lf` does not change. Its `main` is `writes build` and nothing else, so the compile program cannot read a file or print.

### Example scripts

A function example binds the resource name, as it does for `db`. A user resource keeps its list of returns, popped in order. The prelude resources use a model of the host instead, because their operations have different return types and because output is worth checking.

| Effect | Binding | Type |
|---|---|---|
| `reads stdio` | `stdio:` | `Text`, the whole of stdin |
| `writes stdio` | `stdio:` | `StdioScript` |
| `reads fs` | `fs:` | `List<TextFile>`, the files that exist |
| `writes fs` | `fs:` | `FsScript` |

```lingua
fn trim_file(path: Text) -> Result<Nothing, IoError>
  writes fs
  example "trims in place"
    fs: FsScript(
      before: [TextFile(path: "a.txt", text: " hi \n")],
      after: [TextFile(path: "a.txt", text: "hi")],
    )
    path: "a.txt"
    -> Ok(nothing)
  end
  example "a missing file"
    fs: FsScript(before: [], after: [])
    path: "a.txt"
    -> Err(PathNotFound("a.txt"))
  end

  let text = fs.read_text(path) or return
  return fs.write_text(path: path, text: trim(text))
end fn trim_file
```

- `read_line` and `read_all` consume the `stdin` text by the rules above.
- `write_stdout` appends to an output text and returns `Ok(nothing)`.
- `read_text` of a path that is not in the set is `Err(PathNotFound(path))`. `write_text` adds the file or replaces its text. Paths compare as text, with no normalization.
- A list of `TextFile`s is applied as writes in list order, so a repeated path takes the last text. The order of `after` does not matter.
- When the body ends, by a return or by an expected exception, the runner compares the arrow first, then the output text with `stdout`, or the file set with `after`. A difference is `L043`, and its `help:` path starts at `stdio.stdout`, or at `fs.after["a.txt"]` for the first path whose file differs.
- One operation costs one step of fuel. The texts count toward the 64 MiB heap.

A `main` with several effect lines binds each resource it names. `main` may still have zero examples.

The model cannot produce `AccessDenied`, `NotUtf8`, or `IoFailed`. A function that maps those errors is tested by giving the mapping its own `pure` function. See [Open Questions](#open-questions).

### `lingua run` and the playground

`run` performs `stdio` and `fs` on the host with the Rust standard library, under the rules above. The interpreter's heap is 64 MiB, so there `fault L047` comes at that size, for input as for any other value. It rejects a user resource with `L072`, always. Loading a library needs `unsafe`, which the crate forbids. The help is `lingua run cannot load a host adapter; use lingua build --adapter`.

The playground has no host. Its stdin is empty, `write_stdout` appends to the output it shows, and both `fs` operations return `Err(AccessDenied(path))`.

### Grammar

Three productions change in [Normative Grammar](lingua1.md#normative-grammar), and two are added.

```text
fn-decl =
    "fn" ident "(" [ param { "," param } [ "," ] ] ")" "->" type-expr newline
    fn-effects
    { newline }
    fn-examples
    { newline }
    fn-tail
    "end" "fn" ident newline .

fn-effects =
    ? predicate: the fn-decl ident is main ? effect { effect }
  | effect .

effect   = ( "pure"
           | "reads" "clock" | "reads" "net" | "reads" "fs" | "reads" "catalog"
           | "writes" "fs"
           | "reads" ident | "writes" ident ) newline .

example-bind = ( ident | "clock" | "fs" ) ":" { newline } expr newline .

host-fs = "fs" "." ( "read_text" | "write_text" ) call-suffix .
(* An alternative of primary, beside fs-read. The word after "." decides. *)
```

`pure`, `reads`, and `writes` start neither an example nor a statement, so the repeated `effect` is chosen on one token. The predicate guards an alternative, as it does in `fn-examples`, so a function that is not `main` takes the second one.

### Host ABI

The boundary is one C function per operation, plus its `release`. This section is version 1 of the ABI.

**Layout.** Every field is 8 bytes wide and 8-byte aligned, on every target, so no struct has padding.

| Lingua type | C type |
|---|---|
| `Int`, an integer bound | `int64_t` |
| `Bool` | `int64_t`, `0` or `1` |
| `Nothing` | `int64_t`, `0` |
| `Text` | `lf_text`: `const char *ptr; int64_t len`. UTF-8, `len` in bytes, no terminating NUL |
| `List<T>` | `const T *ptr; int64_t len`. The elements are contiguous `T` structs |
| nominal newtype (`CustomerId`, `Cents`) | a struct with one field, `value`, of the base's C type |
| product | a struct of its fields, inline, in declaration order |
| sum, `Result` | `int64_t tag`, then a union of pointers, one per variant with a payload |

The tag is the variant's index in declaration order, and `Ok` is 0 and `Err` is 1, as in build.md. The union is one pointer to the payload struct. It is ignored for a zero-payload variant. An integer payload is behind a pointer too, so every sum is 16 bytes. A recursive type is finite in this layout, because a value can only recurse through a sum or a list, and both hold pointers. A product that contains itself directly has no values and no finite layout, so an operation whose signature reaches one is `L081`.

Wrapping each newtype in its own struct keeps nominal types apart on the C side: assigning a `Cursor` where a `CustomerId` belongs does not compile. The struct has the layout of its base.

**Functions.** An operation `o` of resource `r` in module `m` is two exported symbols:

```c
void lingua_<m>_<r>_<o>_<fingerprint>(const in *in, out *out);
void lingua_<m>_<r>_<o>_<fingerprint>_release(out *out);
```

`in` is a struct of the parameters in signature order, or a null `const void *` when there are none. `out` is the C type of the return type. The generated header gives both functions short names with `#define`, so an adapter's source never spells the fingerprint.

**Fingerprint.** It is the 64-bit FNV-1a hash, as 16 lowercase hex digits, of this text, in which every line ends in U+000A:

1. `lingua host-abi 1`
2. `<module>.<resource>.<operation>`
3. The operation's signature line, as `lingua expand` prints it: on one line, and with a `const` in a bound replaced by its value, so a new value changes the fingerprint.
4. For each user type the signature reaches, breadth first and once each: `from "<module>"`, then the declaration as `lingua expand` prints it.

Prelude types are fixed by the ABI version and are not included. The fingerprint detects a stale adapter. It is not a security check. Renaming a field changes it, which forces a rebuild that the layout alone would not need. That is the safe direction.

**A call.** The stub for `db.open_orders(customer, after: cursor)`:

1. Builds `in`. A `Text` points into the Lingua value. Lists, products, and sums are laid out as C structs in the Lingua heap.
2. Sets `out` to zero bytes.
3. Calls the operation.
4. Validates `out` and copies it into Lingua values.
5. Calls `release(out)`.
6. Returns the Lingua value.

**Ownership.**

| Memory | Owner | Valid |
|---|---|---|
| `in` and everything it points to | Lingua | until the operation returns. Read only. An adapter that needs it later copies it |
| the `out` struct itself | Lingua | until `release` returns |
| everything `out` points to | the adapter | until `release` returns |
| connections, pools, caches | the adapter | as long as the adapter likes |

`release` is called exactly once for every return of the operation, for `Ok` and for `Err` alike. It is not called when the program stops in step 4, because the process is exiting. An adapter that returns static data has an empty `release`. The operation leaves `out` as it wants `release` to see it, and Lingua does not write to `out` between the two calls.

Lingua has no open or close step. An adapter opens its connection on the first call and keeps it in a static variable. Configuration such as a database URL is the adapter's business, normally an environment variable, so no secret passes through Lingua source or `lingua.toml`.

**Validation.** Lingua trusts an adapter not to corrupt memory. It does not trust the values. Step 4 checks:

| Type | Check |
|---|---|
| integer bound, integer newtype | the value is in the declared range |
| `Bool` | `0` or `1` |
| `Nothing` | `0` |
| `Text`, text newtype | `len >= 0`, `ptr` is not null unless `len` is 0, and the bytes are UTF-8 |
| `List<T>` | `len >= 0`, `ptr` is not null unless `len` is 0, then each element |
| sum, `Result` | the tag names a variant, the pointer is not null when that variant has a payload, then the payload |
| product | each field |

A failed check is a fault at the call, exit 1:

```text
fault L080: host adapter returned a value that is not a `Result<Page, DbError>`
  --> fulfillment.lf:42:16
   |
42 |     let page = db.open_orders(customer, after: cursor) or return
   |                ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^
```

It is a fault and not an `Err`, because `DbError` has no variant that means "the adapter is broken" and Lingua cannot invent one. Because `out` starts as zero bytes, an adapter that returns without writing it gives `Ok` with a null payload, which is `L080` too. The report is rendered at build time like any other [fault site](build.md#fault-sites), so it does not say which check failed.

**`Err` values.** An `Err` is an ordinary value and takes the same path as an `Ok`: it is validated, copied, and released. A failure the adapter expects, such as a refused connection, is a variant of the resource's own error type. The C function has no second error channel, no `errno`, and no status code. A C++ exception or a Rust panic must not leave the adapter. One that does has undefined behavior in those languages, and the adapter catches it and returns an `Err`.

**What an adapter may do.** It runs on Lingua's one thread, on Lingua's stack, with at least 1 MiB available. The stub checks that and faults with `L077` otherwise. It may start threads, block, and use its own C library state. It must not call back into the binary, unwind through it, or change the disposition of `SIGPIPE`. It is called again only after `release` has returned. When `main` returns, a binary with an adapter ends through the C library's `exit`, which flushes C stdio. A fault or an exception ends through `_exit` and does not. Library destructors are not promised in either case.

### `lingua header`

```text
lingua header [--source-root PATH] [--refresh | --offline] FILE
```

It runs `check` on `FILE`, prints one C header for the resources declared in it to stdout, and exits 1 with the diagnostics if the check fails, or with `L081` if a signature has no finite layout. A file with no resource is exit 2, and the message says so. The output is a function of the sources alone, so it can be checked in and compared. C names are `<module>_<Type>`, and a type that has no name is `<module>_List_<T>` or `<module>_Result_<T>_<E>`. `<module>` is always the resource's module, also for an imported type, so the headers of two modules can be included together. A name that is already taken gets a numeric suffix, as in `orders_Id_2`, and a name spelled like a C or C++ keyword gets a trailing underscore. A recursive type is declared before the types that point to it. These names exist only for the adapter's source. The link depends on the fingerprinted symbols alone.

The header is C and not Lingua text because its reader is a C compiler. `lingua lir FILE` prints the stub that matches it, under the name `host.<module>.<resource>.<operation>`, with or without an adapter.

### Linking an adapter

```text
lingua build [--dynamic] [--adapter MODULE.RESOURCE=PATH]... [PATH ...]
```

`--adapter` may be repeated, once per resource. It applies to every job of a compile program, as `--dynamic` does. A job links an adapter only when its link set calls that resource.

| Condition | Result |
|---|---|
| a user resource is called and has no adapter | `L072` at each call. Help: `add --adapter fulfillment.db=PATH; lingua header fulfillment.lf prints the interface` |
| Linux without `--dynamic` | exit 2: `an adapter is a shared library; add --dynamic` |
| `MODULE.RESOURCE` is called by no job | exit 2, and the message lists the resources that are called |
| `MODULE.RESOURCE` is given twice | exit 2 |
| `PATH` does not exist | exit 2 |
| two different `PATH`s have the same file name | exit 2, because the executable finds an adapter by its file name. One library may implement several resources |
| `--target wasm32` | exit 2 |
| `PATH` is not a shared library for the target, or does not export both symbols | `L081` at the resource declaration. Help: the missing symbol, and `rebuild the adapter with the header from lingua header` |

`L072` stays a scan of the whole link set, so building a directory that contains `fulfillment.lf` still needs an adapter when `main` never calls `open_orders`. `stdio` and `fs` are never `L072`.

The linker reads what the library exports to give `L081` before anything runs: `.dynsym` in ELF64, the exports trie (`LC_DYLD_EXPORTS_TRIE` or `LC_DYLD_INFO_ONLY`) in Mach-O. The trie is what `dyld` binds from, and `strip` can empty `LC_SYMTAB` of a library that still loads. Of a universal Mach-O file the linker reads the arm64 slice. The reader only reads. It copies no code.

| Container | Added by an adapter |
|---|---|
| ELF | `DT_NEEDED <basename>` after `libc.so.6`, and `DT_RUNPATH $ORIGIN` |
| Mach-O | `LC_LOAD_DYLIB @executable_path/<basename>`, with the next library ordinal |
| both | two import slots per operation, bound at load like every other |

The binary holds the library's file name and not its path, and on darwin the library's own install name does not matter, so output stays reproducible and has no host path in it. The adapter ships in the same directory as the executable. On Linux, `LD_LIBRARY_PATH` overrides that. `libc.so.6` is first so that an adapter that exports a symbol called `write` does not replace the runtime's. An adapter's own dependencies are its own `DT_NEEDED` entries.

### Runtime and LIR

TIR gains one node, `HostCall(HostOp, List<TirExpr>)`, where `HostOp` is `StdioReadLine`, `StdioReadAll`, `StdioWriteStdout`, `FsReadText`, or `FsWriteText`. A user operation stays `ResourceCall`, which may now appear in the runtime residue. LIR's instruction set does not change.

| TIR | LIR |
|---|---|
| `HostCall(StdioReadLine)` | `Call rt.stdin_line()` |
| `HostCall(StdioReadAll)` | `Call rt.stdin_all()` |
| `HostCall(StdioWriteStdout, [t])` | `Call rt.stdout_write(t)` |
| `HostCall(FsReadText, [p])` | `Call rt.fs_read(p)` |
| `HostCall(FsWriteText, [p, t])` | `Call rt.fs_write(p, t)` |
| `ResourceCall(op, args)` | `Call host.<module>.<resource>.<op>(args, report)` |

New runtime routines beside those five: `rt.utf8_valid(ptr, len) -> 0/1`, `rt.io_error(errno, subject) -> Err`, `rt.host_init()`, `rt.host_text(from, report)`, which validates and copies one `lf_text`, `rt.host_scratch(bytes)` and `rt.host_scratch_free()`, and a 64 KiB stdin buffer allocated on first use. `rt.entry` exits with `main`'s result word when `main` returns an integer.

| Shim | Raw Linux | amd64 / arm64 number | C |
|---|---|---|---|
| `rt.sys_read(fd, ptr, len)` | `read` | 0 / 63 | `read` |
| `rt.sys_open(path, flags, mode)` | `openat(AT_FDCWD, ...)` | 257 / 56 | `open` |
| `rt.sys_close(fd)` | `close` | 3 / 57 | `close` |
| `rt.sys_ignore_sigpipe()` | `rt_sigaction` | 13 / 134 | `signal` |
| `rt.host_call(slot, a, b, report)` | none | | faults with `report`, an `L077`, unless 1 MiB of stack is left, then loads the slot and calls it with two pointers |
| `rt.host_exit(code)` | none | | `exit`, where a program with no adapter calls `rt.sys_exit` |

- `O_WRONLY` is `1` on both systems. `O_CREAT`, `O_TRUNC`, and `O_CLOEXEC` are `0x40`, `0x200`, and `0x80000` on Linux, and `0x200`, `0x400`, and `0x1000000` on darwin.
- C `open` is variadic. On `darwin/arm64` a variadic argument goes on the stack, so that shim stores `mode` at `0(SP)` and not in `X2`.
- `rt.sys_read` and `rt.sys_open` return a negative error number on failure on every target, and so does `rt.sys_write` in a program that uses any of this. The raw calls already do. The C shims read it through `__errno_location` on glibc and `___error` on darwin. `read` and `write` retry `EINTR`.
- A program that uses `stdio`, `fs`, or an adapter runs two more steps before `main`. They are one LIR routine, `rt.host_init`, which `rt.entry` calls first, so rt0 itself does not change. It ignores `SIGPIPE`. It also opens `/dev/null` until the descriptor is above 2, and closes that last one. A process started with stdout closed would otherwise give descriptor 1 to the first file it opened, and `write_stdout` would write into that file. The Rust runtime does the same for `lingua run`.
- `rt.host_call` passes a second pointer that `release` does not take. Both C ABIs ignore an extra integer register.
- The stub checks its own frame like any other function. `rt.host_call` checks the 1 MiB, because it is the last code before the adapter. Both raise `L077` at the resource declaration.
- The structs of `in` and `out` come from `rt.host_scratch`, and the stub frees them together, after `release`.

A program that uses none of this keeps its present code and imports.

### Diagnostics

`L080` and `L081` are the first free codes on `main` today. The child PR that adds one takes the first code still free. `L077` is taken by [build.md](build.md#amendments-to-lingua1md).

| Code | Meaning |
|---|---|
| `L080` | A host adapter returned a value that is not of the operation's return type: a bad tag, a value out of range, a null pointer, a negative length, or text that is not UTF-8. Fault header, not an exception, exit 1. Native only. The span is the call |
| `L081` | A host adapter cannot be linked: it is not a shared library for the target, it does not export the operation's symbols, or the signature has no finite layout. No binary is written. The span is the resource declaration. `help:` is the missing symbol, or how to make the layout finite |

These catalog rows change:

| Code | New meaning |
|---|---|
| `L025` | Unchanged, and also a redundant effect line on `main` |
| `L072` | A declared provider effect cannot be performed by the host at all, `lingua build` sees a call of a user resource that has no `--adapter`, or `lingua run` sees a call of a user resource. The runtime `stdio` and `fs` operations are never this code. `help:` is the flag to add |
| `L075` | The return type rule becomes: not `Nothing` and not an integer type inside `0 through 255`. The compile program's `main` still returns `Nothing` |

### Worked examples

#### A filter

`sum.lf` adds the integers on stdin, one per line. It exits 0 with the sum on stdout, 2 when a line is not a number, and 1 when input or output fails.

```lingua
type SumError
  BadNumber(Text)
  InputFailed
end type SumError

fn add_line(total: Int, line: Text) -> Result<Int, SumError>
  pure
  example "adds a number"
    total: 3
    line: " 4"
    -> Ok(7)
  end
  example "names a line that is not a number"
    total: 3
    line: "four"
    -> Err(BadNumber("four"))
  end

  let text = trim(line)
  let n = int_in(text, -1000000 through 1000000) or return Err(BadNumber(text))
  return Ok(total + n)
end fn add_line

fn sum_stdin() -> Result<Int, SumError>
  reads stdio
  example "the last line needs no newline"
    stdio: "3\n4"
    -> Ok(7)
  end
  example "no input"
    stdio: ""
    -> Ok(0)
  end

  var total: Int = 0
  var next: StdinLine = stdio.read_line() or return Err(InputFailed)
  while next is NextLine(line)
    set total = add_line(total, line) or return
    set next = stdio.read_line() or return Err(InputFailed)
  end
  return Ok(total)
end fn sum_stdin

fn main() -> Int in 0 through 255
  writes stdio
  example "prints the sum"
    stdio: StdioScript(stdin: "3\n4\n", stdout: "7\n")
    -> 0
  end
  example "a bad line prints nothing"
    stdio: StdioScript(stdin: "3\nfour\n", stdout: "")
    -> 2
  end

  match sum_stdin()
    Ok(total) ->
      stdio.write_stdout("{total}\n") or return 1
      return 0
    Err(BadNumber(line)) ->
      log("not a number: {line}")
      return 2
    Err(InputFailed) ->
      log("cannot read stdin")
      return 1
  end
end fn main
```

```text
$ lingua build sum.lf
$ printf '3\n4\n' | ./lingua-out; echo "exit $?"
7
exit 0
$ printf '3\nfour\n' | ./lingua-out; echo "exit $?"
not a number: four
exit 2
```

`main` calls `sum_stdin` because `writes stdio` covers `reads stdio`. If `main` wrote `Ok(total) -> return total`, that would be `L023`, because an `Int` is not in `0 through 255`. If it dropped `or return 1`, the statement would have type `Result<Nothing, IoError>`, which is `L029`: a failed write cannot be ignored by accident. An `example` that expected `stdout: "8\n"` would report:

```text
L043: example "prints the sum" expected "8\n" got "7\n"
  --> sum.lf:48:5
   |
48 |     -> 0
   |     ^^^^
   |
   = help: at stdio.stdout: expected "8\n", got "7\n"
```

#### `fulfillment.lf` with a host adapter

The declarations and `all_open_orders` are the [corpus file](lingua1.md#fulfillmentlf), unchanged. This `main` follows them in the same file:

```lingua
fn main(process: Process) -> Int in 0 through 255
  reads db
  writes stdio

  match process.args
    [customer] ->
      match all_open_orders(CustomerId(customer))
        Ok(orders) ->
          for order in orders
            stdio.write_stdout("{order.id}\n") or return 1
          end
          return 0
        Err(Unavailable) ->
          log("order database unavailable")
          return 1
      end
    _ ->
      log("usage: fulfillment CUSTOMER")
      return 2
  end
end fn main
```

`lingua header fulfillment.lf` prints:

```c
/* lingua header fulfillment.lf (host ABI 1). Generated; do not edit. */
#include <stdint.h>

#ifndef LINGUA_HOST_ABI
#define LINGUA_HOST_ABI 1
typedef struct { const char *ptr; int64_t len; } lf_text; /* UTF-8, no NUL */
#endif

typedef struct { lf_text value; } fulfillment_CustomerId;
typedef struct { lf_text value; } fulfillment_Cursor;
typedef struct { lf_text id; } fulfillment_Order;
typedef struct { const fulfillment_Order *ptr; int64_t len; } fulfillment_List_Order;

enum { fulfillment_PageEnd_More = 0, fulfillment_PageEnd_Done = 1 };
typedef struct {
  int64_t tag;
  union { const void *none; const fulfillment_Cursor *More; } as;
} fulfillment_PageEnd;

typedef struct {
  fulfillment_List_Order orders;
  fulfillment_PageEnd next;
} fulfillment_Page;

enum { fulfillment_DbError_Unavailable = 0 };
typedef struct { int64_t tag; union { const void *none; } as; } fulfillment_DbError;

/* resource db: fn open_orders(customer: CustomerId, after: Cursor) -> Result<Page, DbError> */
typedef struct {
  fulfillment_CustomerId customer;
  fulfillment_Cursor after;
} fulfillment_db_open_orders_in;
typedef struct {
  int64_t tag; /* 0 Ok, 1 Err */
  union { const fulfillment_Page *Ok; const fulfillment_DbError *Err; } as;
} fulfillment_db_open_orders_out;

#define fulfillment_db_open_orders lingua_fulfillment_db_open_orders_274f5b65fc424ba5
#define fulfillment_db_open_orders_release lingua_fulfillment_db_open_orders_274f5b65fc424ba5_release
void fulfillment_db_open_orders(const fulfillment_db_open_orders_in *in,
                                fulfillment_db_open_orders_out *out);
void fulfillment_db_open_orders_release(fulfillment_db_open_orders_out *out);
```

The text under the fingerprint `274f5b65fc424ba5` is the following, and `Order` and `PageEnd` come last because `Page` reaches them:

```text
lingua host-abi 1
fulfillment.db.open_orders
fn open_orders(customer: CustomerId, after: Cursor) -> Result<Page, DbError>
from "fulfillment"
type CustomerId = Text
from "fulfillment"
type Cursor = Text
from "fulfillment"
type Page
  orders: List<Order>
  next: PageEnd
end type Page
from "fulfillment"
type DbError
  Unavailable
end type DbError
from "fulfillment"
type Order
  id: Text
end type Order
from "fulfillment"
type PageEnd
  More(Cursor)
  Done
end type PageEnd
```

An adapter, `shop_db.c`. It returns the two pages of the example in `all_open_orders`, in place of a database client, and is unavailable when `SHOP_DB` is not set:

```c
#include "fulfillment.h"
#include <stdlib.h>
#include <string.h>

/* One block per call, so release is one free. */
struct reply {
  fulfillment_Page page;
  fulfillment_Order order;
  fulfillment_Cursor cursor;
};

static const fulfillment_DbError unavailable = {fulfillment_DbError_Unavailable, {0}};

void fulfillment_db_open_orders(const fulfillment_db_open_orders_in *in,
                                fulfillment_db_open_orders_out *out) {
  struct reply *r = getenv("SHOP_DB") ? calloc(1, sizeof *r) : NULL;
  if (!r) {
    out->tag = 1;
    out->as.Err = &unavailable;
    return;
  }
  int first = in->after.value.len == 5 && memcmp(in->after.value.ptr, "start", 5) == 0;
  r->order.id = first ? (lf_text){"a", 1} : (lf_text){"b", 1};
  r->cursor.value = (lf_text){"p2", 2};
  r->page.orders = (fulfillment_List_Order){&r->order, 1};
  r->page.next.tag = first ? fulfillment_PageEnd_More : fulfillment_PageEnd_Done;
  if (first)
    r->page.next.as.More = &r->cursor;
  out->tag = 0;
  out->as.Ok = &r->page;
}

void fulfillment_db_open_orders_release(fulfillment_db_open_orders_out *out) {
  if (out->tag == 0)
    free((void *)out->as.Ok); /* page is the first field of struct reply */
}
```

Build and run on Linux:

```text
$ lingua build --dynamic fulfillment.lf
L072: `db.open_orders` has no host adapter
  ...
   = help: add --adapter fulfillment.db=PATH; lingua header fulfillment.lf prints the interface
$ lingua header fulfillment.lf > fulfillment.h
$ cc -shared -fPIC -o libshop_db.so shop_db.c
$ lingua build --dynamic --adapter fulfillment.db=./libshop_db.so fulfillment.lf
$ SHOP_DB=1 ./lingua-out c1; echo "exit $?"
a
b
exit 0
$ ./lingua-out c1; echo "exit $?"
order database unavailable
exit 1
```

On darwin the library is `cc -dynamiclib -o libshop_db.dylib shop_db.c`, and `--dynamic` is not needed. An operation's symbol there has the leading underscore that every C name has.

If `Order` later gains a field `total: Cents`, the fingerprint changes. The next `lingua build` with the old library is `L081`, and an old binary beside a new library stops in the loader with an undefined symbol. In neither case does `main` run.

---

## Compatibility

[Rollout Plan](lingua1.md#rollout-plan) calls a change breaking, and so `lingua2`, when it rejects a program `lingua1` accepts, or accepts one `lingua1` rejects. It also states that `lingua1` has not shipped. Read strictly, every new language form is breaking once it has. The changes sort as follows.

| Change | Rejects a program accepted today | Accepts a program rejected today | Class |
|---|---|---|---|
| `main` returns an integer in `0 through 255` | no | yes, was `L075` | language |
| several effect lines on `main` | no | yes, was `L001` | language |
| `stdio`, and the prelude names beside it | only one that declares or binds one of those names | yes | language |
| `reads fs` and `writes fs` on a function, `fs.read_text`, `fs.write_text` | no | yes, was `L025` or `L001` | language |
| `--adapter`, `lingua header`, the Host ABI | no | no. `lingua check` already accepts the resource call | toolchain |
| `L072` narrowed, `L080` and `L081` added | no | no | toolchain |

- The toolchain rows are compatible with `lingua1` whenever they land.
- The language rows go into `lingua1`, by decision of the maintainers, on the condition that they land before the first release that calls itself `lingua1`. This is the basis on which `TypeExpr` and the other prelude names joined it.
- If that release comes first, all four language rows move to `lingua2` together. The reserved names are the only part that can break a program that works today.
- A user resource can be built only from a `main` that may write `reads db`, so the Host ABI has no use without the second row.

---

## Security

- `lingua check`, `expand`, and `pack` perform no new effect. An example of a `stdio` or `fs` function runs on the in-memory model.
- `fs.read_text` and `fs.write_text` are not confined to a directory. They run only in a built binary or under `lingua run`, both of which run the program on purpose. `lingua run` of untrusted source is therefore no longer limited to CPU, memory, and stderr, and its documentation has to say so.
- An adapter is native code with the user's permissions. The person who runs `lingua build` chooses it. Source and `lingua.toml` cannot.
- `$ORIGIN` and `@executable_path` load the adapter from the executable's directory, so that directory needs the same protection as the executable.
- Validation protects type safety from an adapter's mistakes. It does not contain a hostile adapter, which can write to any address.

---

## Risks

| Risk | Severity | Mitigation |
|---|---|---|
| The C library misbehaves in a process that skipped `__libc_start_main` | Medium | Checked on glibc 2.36, amd64, with a hand-written entry, an `mmap`'d stack, and the adapter above: `malloc`, `getenv`, `pthread_create`, and buffered `printf` flushed by `exit` all worked. The same on arm64. `tests/build_adapter.rs` runs it in CI on amd64. On macOS 26, arm64, the same test passes: there `dyld` calls the entry as it would call `main`, and an adapter's 960 KiB stack frame passes the compiler's stack probe on the `mmap`'d stack. Not checked on older glibc |
| A library asks for the main thread's stack bounds and gets the system stack | Medium | Affects conservative garbage collectors, such as a Go or a Boehm runtime inside the adapter. Documented as unsupported in version 1 |
| Models call `fs.read` in a function | Low | `L025` with help that names `fs.read_text` |
| A result is copied, so a large one is in memory twice until `release` | Low | Resources return pages. A debug heap is never freed, so there the copy itself is the larger cost |
| A user resource's example script drifts from the real adapter | Medium | Already true of `lingua1`. Version 1 does not test an adapter against the examples |

---

## Alternatives Considered

Each decision above names what it rejected. These are the larger ones.

**A static archive, linked by `lingua build`.** It keeps the static Linux binary, and `lingua1.md` names it as an option. It turns the in-crate linker, which reads no object files, into a general one: ELF and Mach-O relocatable objects, every relocation a C compiler emits, COMDAT groups, constructors, and thread-local storage. A database client also needs a libc, so it means linking glibc or musl statically as well. The C interface in this design does not depend on how the adapter is linked, so an adapter's source would move to an archive unchanged if that linker is ever written.

**An adapter compiled at build time.** `lingua build` could run `cc` or `cargo` on an adapter's source. That puts a second toolchain on the build path, breaks building any target from any host, and runs a project's code during the build. A user can run that compiler themselves, and the result is the shared library this design takes.

**An adapter as a separate process.** The binary would start the adapter and exchange messages over pipes. This works for static binaries, contains crashes, and works under `lingua run` with no `unsafe`. It needs a wire format, process creation in the runtime on every target, a lifetime rule for the child, and a serializer on the adapter's side, where a C struct needs none. It is the strongest alternative, and the way back if `lingua run` must support user resources.

**Compiling clients into the runtime.** A PostgreSQL client in LIR would serve one resource, and `open_orders` is a query a user wrote, not a fixed operation.

**A list of returns for `stdio` in examples.** `stdio: [Ok(NextLine("3")), Ok(EndOfInput)]` is the existing rule, and it can script an `Err`. It has no single element type across three operations, it ties an example to the exact sequence of calls, and it says nothing about output. Two texts state what a filter does.

**`print` that cannot fail.** It reads better, and it makes `prog > /dev/full` exit 0. A CLI that loses output silently is the failure that `Result` exists to prevent.

---

## Amendments to lingua1.md

These are in force there.

1. **Key Decisions, Effects, and Goals & Non-Goals.** `main` alone may have several effect lines. "Effect rows" stays a non-goal for every other function. "FFI" stays a non-goal in source. A user resource is implemented by a host adapter.
2. **Effects.** Add the `stdio` and `fs` chains to the table and the diagram. `reads fs` on a function grants `fs.read_text`. One operation per resource applies to user resources.
3. **Prelude.** Add the names in [Prelude additions](#prelude-additions), `fs.read_text`, and `fs.write_text`.
4. **Examples.** Add the [script types](#example-scripts), the output comparison, and the sandbox rows.
5. **Normative Grammar.** The changes in [Grammar](#grammar). In the untyped AST, `Function.effect` becomes `effects: List<Effect>`. The `.ast` dump keeps the present form for one effect and prints `(effects ...)` for more. `writes fs` is an effect of its own, and `fs.read_text` and `fs.write_text` are a `HostFs` node, because `fs` is a keyword.
6. **API, Entry.** The return types and exit codes in [Entry](#entry), and `--adapter` and `lingua header`. `lingua run` performs `stdio` and `fs` and rejects user resources. Remove "stdin is ignored in v1" here and in [Value errors and exceptions](lingua1.md#value-errors-and-exceptions).
7. **Diagnostics.** Add `L080` and `L081`. Change `L025`, `L072`, and `L075`. Add `L072` and `L081` to the `help:` lists in Goals, Key Decisions, and Diagnostics.
8. **Typed IR.** Add `HostCall`. A function has a list of effects, and an example a list of scripts, because `main` may have several.
9. **Security & Privacy and Risks.** The points in [Security](#security). A dynamic binary loads the system C library and the adapters named on the command line.
10. **Open Questions.** Replace "Host ABI for a runtime resource call" with a pointer to this page.

## Amendments to build.md

These are in force there.

1. **Goals & Non-Goals.** Dynamic linking means the system C library and host adapters.
2. **Lowering TIR to LIR.** The rows in [Runtime and LIR](#runtime-and-lir). `ResourceCall` may appear in the residue when its resource has an adapter.
3. **Runtime and per-target layer.** The new routines, shims, constants, and rt0 steps. `rt.entry` exits with `main`'s result. The C `write` shim returns the error number.
4. **Fault sites.** `L080` is a fault code, with a site per call of a user resource.
5. **Link modes and imports, ELF64, and Mach-O.** More than one library, `DT_RUNPATH`, and `@executable_path`.
6. **CLI.** `--adapter` and `lingua header`. A standing runner reads the adapter's symbol table for each job and does not cache it.
7. **Open Questions.** Remove "Foreign libraries" and "Host ABI for resource calls".

---

## Open Questions

**Scripting failures.** The in-memory model never fails a write or refuses a path. A `denied: List<Text>` field on `FsScript`, or a `StdioScript` whose stdin ends in an error, would cover it at the cost of a field that most examples leave empty. The recommendation is to wait for a program that needs it.

**Resources across modules.** A user resource and every function that uses it live in one module, together with `main`. A program with two databases therefore has one large module. Exporting resources is the fix, and it is a change to `lingua1`'s module rules, not to this ABI.

**`L080` detail.** One pre-rendered report per call cannot name the field that was wrong. One report per call and per field would, at a few hundred bytes each. An adapter author needs that detail most, so it may belong in the debug profile.

**wasm32.** The playground's behavior is above, but the module's imports for stdout and the exit code are not specified. See [build.md](build.md#open-questions).

**Binary data.** A `Bytes` type would give `fs` and the Host ABI a payload that is not UTF-8. It is a new primitive type with its own operations, and it deserves its own design.

---

## Implementation Plan

Each step is one child issue and one PR, test first. Steps 1 to 6 do not depend on the Host ABI, and steps 7 to 9 need only steps 1 and 3.

1. **Spec.** Apply both lists of amendments, with the fixtures above as normative inputs and outputs. The changes go into `lingua1`; see [Compatibility](#compatibility).
2. **Exit codes.** `main` returns an integer. Tests: `L075` for `Int`, `Text`, and `Int in 0 through 256`; a nominal `ExitCode`; `lingua run` and an e2e fixture that exit 0, 7, and 255; an exception that still exits 1.
3. **Effect lines on `main`.** Parser, AST, `.ast` form, formatter round trip, and the call rule. Tests: `L001` on another function, `L025` for a redundant line and for `pure` beside another, and a `main` that calls helpers of two effects.
4. **`stdio` in the checker and the interpreter.** Prelude names, scope, `HostCall`, the example model with output comparison, and `lingua run`. Tests: `sum.lf`, a blank line against the end of input, a last line with no newline, input that is not UTF-8, and `L060` in a `const`.
5. **`stdio` in the native backend.** Runtime routines through the LIR evaluator, the shims, and the rt0 steps, for both Linux targets, static and dynamic. The e2e harness gains `.stdin` and `.stdout` files. Tests compare `lingua run` with the binary, and cover a closed pipe and a closed stdout.
6. **Runtime `fs`.** The grammar, the checker, the example model, `run`, and the native shims. Tests: `trim_file`, a missing file, a refused file, a directory, a path with U+0000, and `fs.read` on a function with its new help.
7. **`lingua header`.** Layout, fingerprint, and names. Tests: a golden header for `fulfillment.lf` with the fingerprint above, a recursive type, and a self-containing product. CI compiles the header with `cc -std=c11 -Wall -Wextra -Werror -pedantic`.
8. **`--adapter` on Linux.** The stub, validation, `L080`, the ELF symbol reader, `L081`, and `DT_RUNPATH`. The adapter above and one deliberately broken adapter per row of the validation table run in CI, where `cc` is available. A counter in the test adapter checks that each call is released once.
9. **darwin.** The Mach-O reader, `LC_LOAD_DYLIB`, and the variadic `open` shim, after the `darwin/arm64` target exists. Steps 5, 6, and 8 rerun there, on a developer's machine, because CI has no macOS host.

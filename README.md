# Lingua

A programming language for code that a language model writes and a checker accepts or rejects.

The normative design, grammar, and sample programs are in [docs/lingua1.md](docs/lingua1.md). The compiler is this Rust crate. It is not implemented yet. The binary is still the placeholder greeting.

## Usage

```sh
make setup   # Install rustup and the toolchain
make build   # Build the binary
make run     # Build and run the binary (PROFILE=debug for a debug build)
make test    # Run tests
make check   # Lint (clippy, warnings denied)
make format  # Format code
```

Run `make` to see every target. On Linux a release build is a static musl binary, in `target/<arch>-unknown-linux-musl/release/`, and needs `musl-gcc` (`musl-tools` on Debian and Ubuntu). After a change of dependencies, run `make licenses`.

## Editors

`lingua lsp` is a language server on stdin and stdout, with no dependencies. It reports diagnostics and example failures as you type, and answers hover, go to definition, quick fixes, and formatting. Set `lingua lsp` as the server command for `.lf` files. In Neovim:

```lua
vim.filetype.add({ extension = { lf = "lingua" } })
vim.lsp.config("lingua", { cmd = { "lingua", "lsp" }, filetypes = { "lingua" }, root_markers = { "lingua.toml" } })
vim.lsp.enable("lingua")
```

It never runs a provider effect (`reads net`, `reads catalog`, `reads fs`) or writes `provided/`. Run `lingua check` once to fill the cache, or start `lingua lsp --live` to run effects on each edit.

## Automation Included

* [Check](./.github/workflows/check.yml)
  * Format check
  * Lint
* [CI](./.github/workflows/ci.yml)
  * Build
  * Run tests

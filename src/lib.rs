//! Lingua compiler library.

// Lets test helpers shared with tests/ (tests/support) name this crate `lingua`
#[cfg(test)]
extern crate self as lingua;

pub mod ast;
pub mod build;
pub mod check;
pub mod eval;
pub mod fmt;
pub mod http;
pub mod json;
pub mod lex;
pub mod lsp;
pub mod mutate;
pub mod parse;
pub mod pg;
pub mod playground;
pub mod probe;
pub mod provider;
pub mod report;
pub mod sha256;
pub mod tir;
#[cfg(not(target_family = "wasm"))]
pub mod tls;

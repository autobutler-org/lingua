//! Whole-program linkers, one per container format.

pub mod elf;

/// The import slot that holds `symbol`'s address once the system dynamic linker has bound it.
#[must_use]
pub fn slot(symbol: &str) -> String {
    format!("got.{symbol}")
}

//! Per-architecture encoding tables and their shared output.

pub mod amd64;
pub mod arm64;

use super::Profile;
use super::lir::Abi;
use super::prog::{Loc, SymName};

/// A field in a function's bytes that the linker patches once every symbol has an address.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reloc {
    /// amd64: the 32-bit displacement at byte `at`, measured from the end of that field
    /// (which is the end of the instruction), to `sym + off`.
    Pcrel32 { at: usize, sym: SymName, off: i32 },
    /// arm64: the imm26 word offset of the `B` or `BL` at byte `at`, to `sym`.
    Call26 { at: usize, sym: SymName },
    /// arm64: the 21-bit page delta of the `ADRP` at byte `at`, from its page to the page
    /// of `sym + off`.
    AdrpPage21 { at: usize, sym: SymName, off: i32 },
    /// arm64: the imm12 of the `ADD` at byte `at`: the low 12 bits of `sym + off`.
    AddLo12 { at: usize, sym: SymName, off: i32 },
    /// arm64: the scaled imm12 of the 64-bit `LDR` at byte `at`: the low 12 bits of
    /// `sym + off`, divided by 8.
    LdrLo12 { at: usize, sym: SymName, off: i32 },
}

impl Reloc {
    /// The symbol the field refers to.
    #[must_use]
    pub fn sym(&self) -> &str {
        match self {
            Reloc::Pcrel32 { sym, .. }
            | Reloc::Call26 { sym, .. }
            | Reloc::AdrpPage21 { sym, .. }
            | Reloc::AddLo12 { sym, .. }
            | Reloc::LdrLo12 { sym, .. } => sym,
        }
    }
}

/// The architecture an image is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Arch {
    Amd64,
    Arm64,
    /// Written straight from LIR by `link::wasm`: it has no `Prog` or [`Encoded`] form.
    Wasm32,
}

impl Arch {
    /// The convention every function of a `profile` build follows.
    #[must_use]
    pub fn abi(self, profile: Profile) -> Abi {
        match (self, profile) {
            (Arch::Amd64, Profile::Release) => Abi::Register,
            _ => Abi::Stack,
        }
    }
}

/// One function after encoding: its bytes and the relocations into them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Encoded {
    pub name: SymName,
    pub bytes: Vec<u8>,
    pub relocs: Vec<Reloc>,
    /// `(code offset, file index, line)`, one entry where the [`Loc`] changes. Empty when the
    /// `Prog`s have none.
    pub line_map: Vec<(u32, u32, u32)>,
}

// Records that the code from `at` on came from `loc`
fn map_line(line_map: &mut Vec<(u32, u32, u32)>, at: usize, loc: Option<Loc>) {
    if let Some((file, line)) = loc
        && line_map
            .last()
            .is_none_or(|&(_, f, l)| (f, l) != (file, line))
    {
        line_map.push((u32::try_from(at).unwrap_or(u32::MAX), file, line));
    }
}

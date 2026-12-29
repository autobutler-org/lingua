//! Whole-program linkers, one per container format, and the layout and relocation code the
//! native ones share.

mod dwarf;
pub mod elf;
pub mod macho;
pub mod wasm;

use std::collections::{HashMap, HashSet};

use super::arch::{Encoded, Reloc};
use super::lir::RoData;

const FUNCTION_ALIGN: u64 = 16;
const RODATA_ALIGN: u64 = 8;
const BSS_WORD: u64 = 8;

/// The import slot that holds `symbol`'s address once the system dynamic linker has bound it.
#[must_use]
pub fn slot(symbol: &str) -> String {
    format!("got.{symbol}")
}

/// What a container writer lays out, each list in layout order.
#[derive(Debug, PartialEq)]
pub struct Objects {
    /// The first is rt0, the entry.
    pub functions: Vec<Encoded>,
    pub rodata: Vec<RoData>,
    /// Zeroed 8-byte words.
    pub bss: Vec<String>,
    /// Functions of the system library and of the host adapters, each with an import slot named by
    /// [`slot`].
    pub imports: Vec<String>,
}

/// The shared library of a host adapter.
pub struct Library {
    /// Its file name, which is how an executable finds it.
    pub name: String,
    /// The C names of the functions a program calls in it.
    pub symbols: Vec<String>,
}

impl Objects {
    /// Drops everything rt0 does not reach through relocations, and keeps the order of the
    /// rest. Read-only data holds no pointers, so only functions refer to symbols.
    pub fn trim(&mut self) {
        let by_name: HashMap<&str, &Encoded> = self
            .functions
            .iter()
            .map(|function| (function.name.as_str(), function))
            .collect();
        let mut reached = HashSet::new();
        let mut pending: Vec<&str> = self.functions.iter().take(1).map(|f| &*f.name).collect();
        while let Some(name) = pending.pop() {
            if reached.insert(name.to_owned())
                && let Some(function) = by_name.get(name)
            {
                pending.extend(function.relocs.iter().map(Reloc::sym));
            }
        }
        self.functions.retain(|f| reached.contains(&f.name));
        self.rodata.retain(|block| reached.contains(&block.name));
        self.bss.retain(|word| reached.contains(word));
        self.imports.retain(|name| reached.contains(&slot(name)));
    }
}

fn align(value: u64, to: u64) -> u64 {
    value.next_multiple_of(to)
}

fn len(bytes: &[u8]) -> u64 {
    bytes.len() as u64
}

fn pad(image: &mut Vec<u8>, to: u64, fill: u8) {
    image.resize(usize::try_from(to).unwrap_or(usize::MAX), fill);
}

fn words(out: &mut Vec<u8>, words: &[u64]) {
    for word in words {
        out.extend(word.to_le_bytes());
    }
}

fn define<'a>(
    symbols: &mut HashMap<&'a str, u64>,
    name: &'a str,
    offset: u64,
) -> Result<(), String> {
    match symbols.insert(name, offset) {
        None => Ok(()),
        Some(_) => Err(format!("internal error: symbol `{name}` is defined twice")),
    }
}

// Patches each relocation in a copy of `function`'s bytes placed at `at`. `at` and the
// symbols are offsets from the image base, which is page-aligned in every container, and each
// relocation is a difference or a low-12-bits field, so the base itself never matters.
fn relocate(function: &Encoded, at: u64, symbols: &HashMap<&str, u64>) -> Result<Vec<u8>, String> {
    let mut bytes = function.bytes.clone();
    let name = &function.name;
    for reloc in &function.relocs {
        let (field, sym, off) = match reloc {
            Reloc::Pcrel32 { at, sym, off }
            | Reloc::AdrpPage21 { at, sym, off }
            | Reloc::AddLo12 { at, sym, off }
            | Reloc::LdrLo12 { at, sym, off } => (*at, sym, *off),
            Reloc::Call26 { at, sym } => (*at, sym, 0),
        };
        let target = symbols.get(sym.as_str()).ok_or_else(|| {
            format!("internal error: `{name}` refers to undefined symbol `{sym}`")
        })?;
        let target = i128::from(*target) + i128::from(off);
        let place = i128::from(at) + i128::from(u32::try_from(field).unwrap_or(u32::MAX));
        let range = || format!("internal error: `{name}` is out of range of `{sym}`");
        if let Reloc::Pcrel32 { .. } = reloc {
            let disp = i32::try_from(target - (place + 4)).map_err(|_| range())?;
            bytes[field..field + 4].copy_from_slice(&disp.to_le_bytes());
            continue;
        }
        let word = u32::from_le_bytes(bytes[field..field + 4].try_into().map_err(|_| range())?);
        let patched = match reloc {
            Reloc::Call26 { .. } => {
                let delta = target - place;
                let words = delta >> 2;
                if delta & 3 != 0 || !(-(1 << 25)..1 << 25).contains(&words) {
                    return Err(range());
                }
                word | (u32::try_from(words & 0x3ff_ffff).unwrap_or(0))
            }
            Reloc::AdrpPage21 { .. } => {
                let pages = (target >> 12) - (place >> 12);
                if !(-(1 << 20)..1 << 20).contains(&pages) {
                    return Err(range());
                }
                let pages = u32::try_from(pages & 0x1f_ffff).unwrap_or(0);
                word | ((pages & 3) << 29) | ((pages >> 2) << 5)
            }
            Reloc::AddLo12 { .. } => word | (u32::try_from(target & 0xfff).unwrap_or(0) << 10),
            _ => {
                let lo12 = u32::try_from(target & 0xfff).unwrap_or(0);
                if lo12 % 8 != 0 {
                    return Err(format!(
                        "internal error: `{name}` loads `{sym}`, which is not 8-byte aligned"
                    ));
                }
                word | ((lo12 / 8) << 10)
            }
        };
        bytes[field..field + 4].copy_from_slice(&patched.to_le_bytes());
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn function(name: &str, syms: &[&str]) -> Encoded {
        let relocs = syms.iter().map(|sym| Reloc::Call26 {
            at: 0,
            sym: (*sym).to_owned(),
        });
        Encoded {
            name: name.to_owned(),
            bytes: vec![0; 4],
            relocs: relocs.collect(),
            line_map: vec![],
        }
    }

    #[test]
    fn trim_keeps_what_the_first_function_reaches_in_order() {
        let block = |name: &str| RoData {
            name: name.to_owned(),
            bytes: vec![1],
        };
        let mut objects = Objects {
            functions: vec![
                function("rt0", &["b", "w1"]),
                function("a", &["dead"]),
                // a cycle, and a diamond into `c`
                function("c", &["b", "r2", "got.y"]),
                function("dead", &["c", "r1", "w0", "got.x"]),
                function("b", &["c", "r0", "missing"]),
            ],
            rodata: ["r0", "r1", "r2"].map(block).to_vec(),
            bss: vec!["w0".to_owned(), "w1".to_owned()],
            imports: vec!["x".to_owned(), "y".to_owned()],
        };
        objects.trim();
        let names: Vec<&str> = objects.functions.iter().map(|f| f.name.as_str()).collect();
        // An undefined symbol is still the writer's error to report
        assert_eq!(names, ["rt0", "c", "b"]);
        assert_eq!(objects.rodata, ["r0", "r2"].map(block));
        assert_eq!(objects.bss, ["w1"]);
        assert_eq!(objects.imports, ["y"]);
    }
}

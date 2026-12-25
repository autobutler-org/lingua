//! The DWARF v4 `.debug_line` section: one line program with a sequence per function that has
//! a line map. There is no `.debug_info`.

use super::{len, pad};
use crate::build::arch::Encoded;

const DW_LNS_COPY: u8 = 1;
const DW_LNS_ADVANCE_PC: u8 = 2;
const DW_LNS_ADVANCE_LINE: u8 = 3;
const DW_LNS_SET_FILE: u8 = 4;
const DW_LNE_END_SEQUENCE: u8 = 1;
const DW_LNE_SET_ADDRESS: u8 = 2;

// The operand count of each standard opcode, 1 through 12
const OPCODE_LENGTHS: [u8; 12] = [0, 1, 1, 1, 1, 0, 0, 0, 1, 0, 0, 1];

fn uleb(out: &mut Vec<u8>, mut value: u64) {
    loop {
        let byte = value.to_le_bytes()[0] & 0x7f;
        value >>= 7;
        if value == 0 {
            return out.push(byte);
        }
        out.push(byte | 0x80);
    }
}

fn sleb(out: &mut Vec<u8>, mut value: i64) {
    loop {
        let byte = value.to_le_bytes()[0] & 0x7f;
        value >>= 7;
        // Done once the rest is only copies of this byte's sign bit
        if value == if byte & 0x40 == 0 { 0 } else { -1 } {
            return out.push(byte);
        }
        out.push(byte | 0x80);
    }
}

// Overwrites the 4 bytes before `from` with the count of bytes after it
fn patch_length(out: &mut [u8], from: usize) -> Result<(), String> {
    let length = u32::try_from(out.len() - from)
        .map_err(|_| "internal error: the line table is too large".to_owned())?;
    out[from - 4..from].copy_from_slice(&length.to_le_bytes());
    Ok(())
}

/// The section for `functions`, each with its address. `files` are the paths that the file
/// indexes in [`Encoded::line_map`] refer to.
///
/// # Errors
/// An internal error for a table of 4 GiB or more.
pub fn debug_line<'a>(
    files: &[&str],
    functions: impl Iterator<Item = (u64, &'a Encoded)>,
) -> Result<Vec<u8>, String> {
    let mut out = vec![0; 4]; // unit_length
    out.extend(4u16.to_le_bytes()); // version
    pad(&mut out, 10, 0); // header_length
    // minimum_instruction_length, maximum_operations_per_instruction, default_is_stmt,
    // line_base (-5), line_range, opcode_base. No row uses a special opcode.
    out.extend([1, 1, 1, 0xfb, 14, 13]);
    out.extend(OPCODE_LENGTHS);
    out.push(0); // no include_directories
    for file in files {
        out.extend(file.as_bytes());
        out.extend([0; 4]); // the terminator, then directory, mtime, and length
    }
    out.push(0);
    patch_length(&mut out, 10)?;
    for (address, function) in functions.filter(|(_, f)| !f.line_map.is_empty()) {
        out.extend([0, 9, DW_LNE_SET_ADDRESS]);
        out.extend(address.to_le_bytes());
        // Every sequence starts at file 1, line 1
        let (mut at, mut file, mut line) = (0, 0, 1);
        for &(code_off, row_file, row_line) in &function.line_map {
            if row_file != file {
                out.push(DW_LNS_SET_FILE);
                uleb(&mut out, u64::from(row_file) + 1);
            }
            if row_line != line {
                out.push(DW_LNS_ADVANCE_LINE);
                sleb(&mut out, i64::from(row_line) - i64::from(line));
            }
            if code_off != at {
                out.push(DW_LNS_ADVANCE_PC);
                uleb(&mut out, u64::from(code_off - at));
            }
            out.push(DW_LNS_COPY);
            (at, file, line) = (code_off, row_file, row_line);
        }
        out.push(DW_LNS_ADVANCE_PC);
        uleb(&mut out, len(&function.bytes) - u64::from(at));
        out.extend([0, 1, DW_LNE_END_SEQUENCE]);
    }
    patch_length(&mut out, 4)?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn leb128_matches_the_dwarf_examples() {
        // DWARF v4, Tables 7.6 and 7.7
        let unsigned: [(u64, &[u8]); 5] = [
            (2, &[2]),
            (127, &[127]),
            (128, &[0x80, 1]),
            (129, &[0x81, 1]),
            (12857, &[0xb9, 0x64]),
        ];
        for (value, bytes) in unsigned {
            let mut out = Vec::new();
            uleb(&mut out, value);
            assert_eq!(out, bytes, "{value}");
        }
        let signed: [(i64, &[u8]); 8] = [
            (2, &[2]),
            (-2, &[0x7e]),
            (127, &[0xff, 0]),
            (-127, &[0x81, 0x7f]),
            (128, &[0x80, 1]),
            (-128, &[0x80, 0x7f]),
            (-129, &[0xff, 0x7e]),
            (0, &[0]),
        ];
        for (value, bytes) in signed {
            let mut out = Vec::new();
            sleb(&mut out, value);
            assert_eq!(out, bytes, "{value}");
        }
    }

    #[test]
    fn a_function_with_a_line_map_is_one_sequence() {
        let function = |line_map| Encoded {
            name: "f".to_owned(),
            bytes: vec![0; 200],
            relocs: vec![],
            line_map,
        };
        let (with, without) = (
            function(vec![(0, 1, 7), (3, 1, 9), (150, 0, 2)]),
            function(vec![]),
        );
        let out = debug_line(
            &["a.lf", "b.lf"],
            [(0x40_0100, &without), (0x40_0200, &with)].into_iter(),
        )
        .unwrap();
        let files = b"\0a.lf\0\0\0\0b.lf\0\0\0\0\0";
        assert_eq!(&out[28..28 + files.len()], files);
        assert_eq!(
            out[28 + files.len()..],
            [
                0, 9, 2, 0, 2, 0x40, 0, 0, 0, 0, 0, // set_address
                4, 2, 3, 6, 1, // b.lf:7
                3, 2, 2, 3, 1, // b.lf:9 at 3
                4, 1, 3, 0x79, 2, 0x93, 1, 1, // a.lf:2 at 150
                2, 50, 0, 1, 1, // end_sequence at 200
            ]
        );
    }
}

//! Encoder vectors: one row per table entry, `Prog` text and the expected bytes in hex.
//! The bytes were produced with LLVM's assembler (`clang --target=aarch64-linux-gnu -c`,
//! clang 21) and checked in. Relocated fields (`ADRP`, `ADD`/`LDR` lo12, `B`/`BL` to a
//! symbol) are zero here; the linker fills them.

use super::*;
use crate::build::prog::{Addr, CALL, JMP, LABEL, Prog, RET, Shift, TEXT};

fn hex(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<Vec<_>>()
        .join(" ")
}

fn encode_one(prog: &Prog) -> Encoded {
    encode(&[Prog::new(TEXT, Addr::sym("f"), Addr::None), prog.clone()]).unwrap()
}

fn check_rows(rows: &[(Prog, &str, &str)]) {
    for (prog, text, bytes) in rows {
        assert_eq!(dump(std::slice::from_ref(prog)), format!("  {text}\n"));
        assert_eq!(hex(&encode_one(prog).bytes), *bytes, "{text}");
    }
}

fn three(as_: As, m: Reg, n: Reg, d: Reg) -> Prog {
    Prog {
        as_,
        from: Addr::Reg(m),
        reg: Some(n),
        to: Addr::Reg(d),
        loc: None,
    }
}

fn imm3(as_: As, value: i64, n: Reg, d: Reg) -> Prog {
    Prog {
        as_,
        from: Addr::Imm(value),
        reg: Some(n),
        to: Addr::Reg(d),
        loc: None,
    }
}

fn mem(base: Reg, off: i32) -> Addr {
    Addr::Mem { base, off }
}

#[test]
fn move_wide_rows_expand_to_movz_and_movk() {
    check_rows(&[
        (
            Prog::new(MOVD, Addr::Imm(2), Addr::Reg(X9)),
            "MOVD  $2, X9",
            "49 00 80 d2",
        ),
        (
            Prog::new(MOVD, Addr::Imm(0), Addr::Reg(X9)),
            "MOVD  $0, X9",
            "09 00 80 d2",
        ),
        (
            Prog::new(MOVD, Addr::Imm(0x1_2345_6789), Addr::Reg(X9)),
            "MOVD  $4886718345, X9",
            "29 f1 8c d2 a9 68 a4 f2 29 00 c0 f2",
        ),
        (
            Prog::new(MOVD, Addr::Imm(i64::MIN), Addr::Reg(X12)),
            "MOVD  $-9223372036854775808, X12",
            "0c 00 f0 d2",
        ),
        (
            Prog::new(MOVD, Addr::Imm(-1), Addr::Reg(X9)),
            "MOVD  $-1, X9",
            "e9 ff 9f d2 e9 ff bf f2 e9 ff df f2 e9 ff ff f2",
        ),
    ]);
}

#[test]
#[allow(clippy::too_many_lines)]
fn register_rows_match_reference_bytes() {
    check_rows(&[
        (
            Prog::new(MOVD, Addr::Reg(X9), Addr::Reg(X10)),
            "MOVD  X9, X10",
            "ea 03 09 aa",
        ),
        (
            Prog::new(MOVD, Addr::Reg(X30), Addr::Reg(X0)),
            "MOVD  X30, X0",
            "e0 03 1e aa",
        ),
        (
            Prog::new(MOVD, Addr::Reg(RSP), Addr::Reg(X29)),
            "MOVD  RSP, X29",
            "fd 03 00 91",
        ),
        (
            Prog::new(MOVD, Addr::Reg(X29), Addr::Reg(RSP)),
            "MOVD  X29, RSP",
            "bf 03 00 91",
        ),
        (
            Prog::new(MOVD, Addr::Reg(X9), Addr::Reg(RSP)),
            "MOVD  X9, RSP",
            "3f 01 00 91",
        ),
        (
            Prog::new(MOVWU, Addr::Reg(X0), Addr::Reg(X0)),
            "MOVWU X0, X0",
            "e0 03 00 2a",
        ),
        (
            three(ADD, X10, X9, X11),
            "ADD   X10, X9, X11",
            "2b 01 0a 8b",
        ),
        (
            three(SUB, X10, X9, X11),
            "SUB   X10, X9, X11",
            "2b 01 0a cb",
        ),
        (
            three(ADDS, X10, X9, X11),
            "ADDS  X10, X9, X11",
            "2b 01 0a ab",
        ),
        (
            three(SUBS, X10, X9, X11),
            "SUBS  X10, X9, X11",
            "2b 01 0a eb",
        ),
        (
            three(AND, X10, X9, X11),
            "AND   X10, X9, X11",
            "2b 01 0a 8a",
        ),
        (
            three(ORR, X10, X9, X11),
            "ORR   X10, X9, X11",
            "2b 01 0a aa",
        ),
        (
            three(LSL, X10, X9, X11),
            "LSL   X10, X9, X11",
            "2b 21 ca 9a",
        ),
        (
            three(LSR, X10, X9, X11),
            "LSR   X10, X9, X11",
            "2b 25 ca 9a",
        ),
        (
            three(ASR, X10, X9, X11),
            "ASR   X10, X9, X11",
            "2b 29 ca 9a",
        ),
        (
            three(MUL, X10, X9, X11),
            "MUL   X10, X9, X11",
            "2b 7d 0a 9b",
        ),
        (
            three(SMULH, X10, X9, X12),
            "SMULH X10, X9, X12",
            "2c 7d 4a 9b",
        ),
        (
            three(SDIV, X10, X9, X11),
            "SDIV  X10, X9, X11",
            "2b 0d ca 9a",
        ),
        (
            three(UDIV, X10, X9, X11),
            "UDIV  X10, X9, X11",
            "2b 09 ca 9a",
        ),
        // X9 = X9 - X11 * X10
        (
            three(MSUB, X10, X11, X9),
            "MSUB  X10, X11, X9",
            "69 a5 0a 9b",
        ),
        (
            Prog::new(NEGS, Addr::Reg(X9), Addr::Reg(X11)),
            "NEGS  X9, X11",
            "eb 03 09 eb",
        ),
        (
            Prog::new(CMP, Addr::Reg(X10), Addr::Reg(X9)),
            "CMP   X10, X9",
            "3f 01 0a eb",
        ),
        (
            Prog::new(
                CMP,
                Addr::Shifted {
                    reg: X11,
                    op: Shift::Asr,
                    amount: 63,
                },
                Addr::Reg(X12),
            ),
            "CMP   X11 ASR 63, X12",
            "9f fd 8b eb",
        ),
        (
            Prog::new(CMP, Addr::Imm(4), Addr::Reg(X9)),
            "CMP   $4, X9",
            "3f 11 00 f1",
        ),
        (
            Prog::new(CMN, Addr::Imm(1), Addr::Reg(X10)),
            "CMN   $1, X10",
            "5f 05 00 b1",
        ),
        (
            Prog::new(CMN, Addr::Imm(4095), Addr::Reg(X0)),
            "CMN   $4095, X0",
            "1f fc 3f b1",
        ),
    ]);
}

#[test]
fn immediate_add_and_sub_rows_match_reference_bytes() {
    check_rows(&[
        (
            imm3(SUB, 48, RSP, X10),
            "SUB   $48, RSP, X10",
            "ea c3 00 d1",
        ),
        (
            imm3(SUB, 32, RSP, RSP),
            "SUB   $32, RSP, RSP",
            "ff 83 00 d1",
        ),
        (
            imm3(ADD, 16, X10, X10),
            "ADD   $16, X10, X10",
            "4a 41 00 91",
        ),
        // A negative ADD is a SUB
        (
            imm3(ADD, -32, RSP, RSP),
            "ADD   $-32, RSP, RSP",
            "ff 83 00 d1",
        ),
        // imm12 shifted by 12 when the low bits are zero, else two instructions
        (
            imm3(SUB, 0x1000, RSP, RSP),
            "SUB   $4096, RSP, RSP",
            "ff 07 40 d1",
        ),
        (
            imm3(SUB, 0x1234, RSP, RSP),
            "SUB   $4660, RSP, RSP",
            "ff 07 40 d1 ff d3 08 d1",
        ),
    ]);
}

#[test]
fn condition_rows_match_reference_bytes() {
    check_rows(&[
        (
            Prog::new(CSETEQ, Addr::None, Addr::Reg(X11)),
            "CSETEQ X11",
            "eb 17 9f 9a",
        ),
        (
            Prog::new(CSETNE, Addr::None, Addr::Reg(X11)),
            "CSETNE X11",
            "eb 07 9f 9a",
        ),
        (
            Prog::new(CSETLT, Addr::None, Addr::Reg(X11)),
            "CSETLT X11",
            "eb a7 9f 9a",
        ),
        (
            Prog::new(CSETLE, Addr::None, Addr::Reg(X11)),
            "CSETLE X11",
            "eb c7 9f 9a",
        ),
        (
            Prog::new(CSETGT, Addr::None, Addr::Reg(X11)),
            "CSETGT X11",
            "eb d7 9f 9a",
        ),
        (
            Prog::new(CSETGE, Addr::None, Addr::Reg(X11)),
            "CSETGE X11",
            "eb b7 9f 9a",
        ),
        (
            Prog::new(CSETLO, Addr::None, Addr::Reg(X11)),
            "CSETLO X11",
            "eb 27 9f 9a",
        ),
    ]);
}

#[test]
fn memory_rows_pick_scaled_unscaled_or_a_computed_address() {
    check_rows(&[
        (
            Prog::new(MOVD, mem(X29, 16), Addr::Reg(X9)),
            "MOVD  16(X29), X9",
            "a9 0b 40 f9",
        ),
        (
            Prog::new(MOVD, mem(X9, 8), Addr::Reg(X9)),
            "MOVD  8(X9), X9",
            "29 05 40 f9",
        ),
        (
            Prog::new(MOVD, Addr::Reg(X9), mem(RSP, 0)),
            "MOVD  X9, 0(RSP)",
            "e9 03 00 f9",
        ),
        (
            Prog::new(MOVD, Addr::Reg(X9), mem(X29, 24)),
            "MOVD  X9, 24(X29)",
            "a9 0f 00 f9",
        ),
        (
            Prog::new(MOVD, mem(X9, 32760), Addr::Reg(X9)),
            "MOVD  32760(X9), X9",
            "29 fd 7f f9",
        ),
        // Negative or unaligned: LDUR/STUR
        (
            Prog::new(MOVD, mem(X29, -8), Addr::Reg(X9)),
            "MOVD  -8(X29), X9",
            "a9 83 5f f8",
        ),
        (
            Prog::new(MOVD, Addr::Reg(X9), mem(X29, -8)),
            "MOVD  X9, -8(X29)",
            "a9 83 1f f8",
        ),
        (
            Prog::new(MOVD, mem(X9, 9), Addr::Reg(X9)),
            "MOVD  9(X9), X9",
            "29 91 40 f8",
        ),
        (
            Prog::new(MOVD, Addr::Reg(X10), mem(X9, -256)),
            "MOVD  X10, -256(X9)",
            "2a 01 10 f8",
        ),
        (
            Prog::new(MOVD, mem(X9, 255), Addr::Reg(X9)),
            "MOVD  255(X9), X9",
            "29 f1 4f f8",
        ),
        // Out of both ranges: the address is computed in X17
        (
            Prog::new(MOVD, mem(X29, -264), Addr::Reg(X9)),
            "MOVD  -264(X29), X9",
            "b1 23 04 d1 29 02 40 f9",
        ),
        (
            Prog::new(MOVD, Addr::Reg(X10), mem(X9, 0x8000)),
            "MOVD  X10, 32768(X9)",
            "31 21 40 91 2a 02 00 f9",
        ),
        (
            Prog::new(MOVBU, mem(X9, 9), Addr::Reg(X9)),
            "MOVBU 9(X9), X9",
            "29 25 40 39",
        ),
        (
            Prog::new(MOVBU, Addr::Reg(X10), mem(X9, 4095)),
            "MOVBU X10, 4095(X9)",
            "2a fd 3f 39",
        ),
        (
            Prog::new(MOVBU, mem(X9, -1), Addr::Reg(X9)),
            "MOVBU -1(X9), X9",
            "29 f1 5f 38",
        ),
        (
            Prog::new(MOVBU, Addr::Reg(X10), mem(X9, -256)),
            "MOVBU X10, -256(X9)",
            "2a 01 10 38",
        ),
    ]);
}

#[test]
fn pair_rows_cover_pre_index_post_index_and_offset() {
    let stp = |to: Addr| Prog {
        as_: STP,
        from: Addr::Reg(X29),
        reg: Some(X30),
        to,
        loc: None,
    };
    let ldp = |from: Addr| Prog {
        as_: LDP,
        from,
        reg: Some(X29),
        to: Addr::Reg(X30),
        loc: None,
    };
    check_rows(&[
        (
            stp(Addr::MemPre {
                base: RSP,
                off: -16,
            }),
            "STP   X29, X30, -16(RSP)!",
            "fd 7b bf a9",
        ),
        (
            ldp(Addr::MemPost { base: RSP, off: 16 }),
            "LDP   (RSP)+16, X29, X30",
            "fd 7b c1 a8",
        ),
        (stp(mem(RSP, 16)), "STP   X29, X30, 16(RSP)", "fd 7b 01 a9"),
        (
            ldp(mem(RSP, -512)),
            "LDP   -512(RSP), X29, X30",
            "fd 7b 60 a9",
        ),
        (
            stp(Addr::MemPost {
                base: RSP,
                off: 504,
            }),
            "STP   X29, X30, (RSP)+504",
            "fd fb 9f a8",
        ),
        (
            ldp(Addr::MemPre {
                base: RSP,
                off: -16,
            }),
            "LDP   -16(RSP)!, X29, X30",
            "fd 7b ff a9",
        ),
    ]);
}

#[test]
fn control_and_symbol_rows_match_reference_bytes() {
    check_rows(&[
        (
            Prog::new(SVC, Addr::Imm(0), Addr::None),
            "SVC   $0",
            "01 00 00 d4",
        ),
        (Prog::new(RET, Addr::None, Addr::None), "RET", "c0 03 5f d6"),
        (
            Prog::new(CALL, Addr::None, Addr::Reg(X16)),
            "CALL  X16",
            "00 02 3f d6",
        ),
        (
            Prog::new(CALL, Addr::None, Addr::sym("rt.log")),
            "CALL  rt.log(SB)",
            "00 00 00 94",
        ),
        (
            Prog::new(JMP, Addr::None, Addr::sym("rt.fault")),
            "JMP   rt.fault(SB)",
            "00 00 00 14",
        ),
        (
            Prog::new(ADRP, Addr::sym("rt.stack_limit"), Addr::Reg(X9)),
            "ADRP  rt.stack_limit(SB), X9",
            "09 00 00 90",
        ),
        (
            Prog {
                as_: ADD,
                from: Addr::sym("site.0"),
                reg: Some(X9),
                to: Addr::Reg(X9),
                loc: None,
            },
            "ADD   site.0(SB), X9, X9",
            "29 01 00 91",
        ),
        (
            Prog::new(MOVD, Addr::sym("got.write"), Addr::Reg(X16)),
            "MOVD  got.write(SB), X16",
            "10 02 40 f9",
        ),
    ]);
}

#[test]
fn symbol_rows_record_their_relocations() {
    let encoded = encode(&[
        Prog::new(TEXT, Addr::sym("f"), Addr::None),
        Prog::new(
            ADRP,
            Addr::Sym {
                name: "msg".to_owned(),
                off: 8,
            },
            Addr::Reg(X9),
        ),
        Prog {
            as_: ADD,
            from: Addr::Sym {
                name: "msg".to_owned(),
                off: 8,
            },
            reg: Some(X9),
            to: Addr::Reg(X9),
            loc: None,
        },
        Prog::new(MOVD, Addr::sym("got.write"), Addr::Reg(X16)),
        Prog::new(CALL, Addr::None, Addr::sym("rt.log")),
        Prog::new(JMP, Addr::None, Addr::sym("rt.fault")),
    ])
    .unwrap();
    let sym = |name: &str| name.to_owned();
    assert_eq!(
        encoded.relocs,
        [
            Reloc::AdrpPage21 {
                at: 0,
                sym: sym("msg"),
                off: 8
            },
            Reloc::AddLo12 {
                at: 4,
                sym: sym("msg"),
                off: 8
            },
            Reloc::LdrLo12 {
                at: 8,
                sym: sym("got.write"),
                off: 0
            },
            Reloc::Call26 {
                at: 12,
                sym: sym("rt.log")
            },
            Reloc::Call26 {
                at: 16,
                sym: sym("rt.fault")
            },
        ]
    );
}

#[test]
fn label_branches_are_word_offsets_from_the_branch() {
    let encoded = encode(&[
        Prog::new(TEXT, Addr::sym("f"), Addr::None),
        Prog::new(LABEL, Addr::Label(0), Addr::None),
        Prog::new(BEQ, Addr::None, Addr::Label(1)),
        Prog::new(BNE, Addr::None, Addr::Label(1)),
        Prog::new(BLT, Addr::None, Addr::Label(1)),
        Prog::new(BVS, Addr::None, Addr::Label(1)),
        Prog::new(BLO, Addr::None, Addr::Label(1)),
        Prog::new(BHS, Addr::None, Addr::Label(1)),
        Prog::new(CBZ, Addr::Reg(X10), Addr::Label(1)),
        Prog::new(CBNZ, Addr::Reg(X9), Addr::Label(1)),
        Prog::new(JMP, Addr::None, Addr::Label(0)),
        Prog::new(LABEL, Addr::Label(1), Addr::None),
        Prog::new(RET, Addr::None, Addr::None),
    ])
    .unwrap();
    // b.eq +36, b.ne +32, b.lt +28, b.vs +24, b.lo +20, b.hs +16, cbz +12, cbnz +8, b -32
    assert_eq!(
        hex(&encoded.bytes),
        "20 01 00 54 01 01 00 54 eb 00 00 54 c6 00 00 54 a3 00 00 54 82 00 00 54 \
         6a 00 00 b4 49 00 00 b5 f8 ff ff 17 c0 03 5f d6"
    );
    assert_eq!(encoded.relocs, []);
}

#[test]
fn a_conditional_branch_beyond_one_mib_is_an_internal_error() {
    // 2^18 words between the branch and its target: one past the imm19 reach
    let filler = Prog::new(MOVD, Addr::Reg(X9), Addr::Reg(X10));
    let mut progs = vec![
        Prog::new(TEXT, Addr::sym("big"), Addr::None),
        Prog::new(BNE, Addr::None, Addr::Label(1)),
    ];
    progs.extend(std::iter::repeat_n(filler.clone(), (1 << 18) - 1));
    progs.push(Prog::new(LABEL, Addr::Label(1), Addr::None));
    assert_eq!(
        encode(&progs).unwrap_err(),
        "internal error: big is too large: a conditional branch spans more than 1 MiB"
    );
    // One word less reaches
    progs.remove(2);
    assert!(encode(&progs).is_ok());
}

#[test]
fn an_undefined_label_is_an_internal_error() {
    let err = encode(&[
        Prog::new(TEXT, Addr::sym("f"), Addr::None),
        Prog::new(JMP, Addr::None, Addr::Label(7)),
    ])
    .unwrap_err();
    assert_eq!(err, "internal error: undefined label L7 in f");
}

#[test]
fn an_operand_combination_with_no_row_names_the_prog() {
    for (prog, text) in [
        (Prog::new(ADRP, Addr::Imm(1), Addr::Reg(X9)), "ADRP  $1, X9"),
        // STP reaches -512..504 in multiples of 8
        (
            Prog {
                as_: STP,
                from: Addr::Reg(X29),
                reg: Some(X30),
                to: mem(RSP, 512),
                loc: None,
            },
            "STP   X29, X30, 512(RSP)",
        ),
        // CMP takes an imm12 only
        (
            Prog::new(CMP, Addr::Imm(4096), Addr::Reg(X9)),
            "CMP   $4096, X9",
        ),
    ] {
        let err = encode(&[Prog::new(TEXT, Addr::sym("f"), Addr::None), prog]).unwrap_err();
        assert_eq!(
            err,
            format!("internal error: arm64 has no encoding for `{text}` in f")
        );
    }
}

#[test]
fn selection_never_names_x18() {
    use crate::build::lir::{Block, ChkOp, Inst, LirFn, Term};
    let function = LirFn {
        name: "f".to_owned(),
        params: 2,
        vregs: 4,
        blocks: vec![Block {
            insts: vec![
                Inst::Chk(ChkOp::Rem, 2, 0, 1, 0),
                Inst::Call(Some(3), "g".to_owned(), vec![2]),
            ],
            term: Term::Ret(Some(3)),
        }],
        stack_site: Some(1),
        heap: std::collections::BTreeMap::new(),
        param_ranges: vec![],
        lines: crate::build::lir::Lines::default(),
    };
    let text = dump(&select(&function));
    assert!(!text.contains("X18"), "{text}");
}

#[test]
fn line_subtotal_selects_as_in_the_worked_example() {
    use crate::build::lir::{Block, ChkOp, Inst, LirFn, Term};
    let function = LirFn {
        name: "order.line_subtotal".to_owned(),
        params: 1,
        vregs: 4,
        blocks: vec![Block {
            insts: vec![
                Inst::Load(1, 0, 8),
                Inst::Load(2, 0, 16),
                Inst::Chk(ChkOp::Mul, 3, 1, 2, 1),
            ],
            term: Term::Ret(Some(3)),
        }],
        stack_site: Some(0),
        heap: std::collections::BTreeMap::new(),
        param_ranges: vec![],
        lines: crate::build::lir::Lines::default(),
    };
    let progs = select(&function);
    assert_eq!(
        dump(&progs),
        "TEXT order.line_subtotal(SB)
  ADRP  rt.stack_limit(SB), X9
  MOVD  rt.stack_limit(SB), X9
  SUB   $48, RSP, X10
  CMP   X9, X10
  BLO   L1
  STP   X29, X30, -16(RSP)!
  MOVD  RSP, X29
  SUB   $32, RSP, RSP
  MOVD  16(X29), X9
  MOVD  8(X9), X9
  MOVD  X9, -8(X29)
  MOVD  16(X29), X9
  MOVD  16(X9), X9
  MOVD  X9, -16(X29)
  MOVD  -8(X29), X9
  MOVD  -16(X29), X10
  MUL   X10, X9, X11
  SMULH X10, X9, X12
  CMP   X11 ASR 63, X12
  BNE   L2
  MOVD  X11, -24(X29)
  MOVD  -24(X29), X9
  MOVD  X9, 24(X29)
  MOVD  X29, RSP
  LDP   (RSP)+16, X29, X30
  RET
LABEL L1
  ADRP  site.0(SB), X9
  ADD   site.0(SB), X9, X9
  JMP   rt.fault(SB)
LABEL L2
  ADRP  site.1(SB), X9
  ADD   site.1(SB), X9, X9
  JMP   rt.fault(SB)
"
    );
    let encoded = encode(&progs).unwrap();
    // The worked example's byte column, from SUB through RET
    assert_eq!(
        hex(&encoded.bytes[8..16]),
        "ea c3 00 d1 5f 01 09 eb",
        "SUB, CMP"
    );
    assert_eq!(
        hex(&encoded.bytes[20..76]),
        "fd 7b bf a9 fd 03 00 91 ff 83 00 d1 a9 0b 40 f9 29 05 40 f9 a9 83 1f f8 \
         a9 0b 40 f9 29 09 40 f9 a9 03 1f f8 a9 83 5f f8 aa 03 5f f8 2b 7d 0a 9b \
         2c 7d 4a 9b 9f fd 8b eb",
        "prologue through the checked multiply"
    );
}

#[test]
fn checked_division_tests_zero_and_int_min_over_minus_one_before_sdiv() {
    use crate::build::lir::{Block, ChkOp, Inst, LirFn, Term};
    let function = |chk| LirFn {
        name: "f".to_owned(),
        params: 2,
        vregs: 3,
        blocks: vec![Block {
            insts: vec![Inst::Chk(chk, 2, 0, 1, 0)],
            term: Term::Ret(Some(2)),
        }],
        stack_site: None,
        heap: std::collections::BTreeMap::new(),
        param_ranges: vec![],
        lines: crate::build::lir::Lines::default(),
    };
    let div = dump(&select(&function(ChkOp::Div)));
    assert!(
        div.contains(
            "  MOVD  16(X29), X9
  MOVD  24(X29), X10
  CBZ   X10, L1
  CMN   $1, X10
  BNE   L3
  MOVD  $-9223372036854775808, X12
  CMP   X12, X9
  BEQ   L2
LABEL L3
  SDIV  X10, X9, X11
  MOVD  X11, -8(X29)
"
        ),
        "{div}"
    );
    assert!(div.contains("LABEL L1\n  ADRP  site.0(SB), X9\n"), "{div}");
    assert!(
        div.contains("LABEL L2\n  ADRP  site.0.1(SB), X9\n"),
        "{div}"
    );
    let rem = dump(&select(&function(ChkOp::Rem)));
    assert!(
        rem.contains("  SDIV  X10, X9, X11\n  MSUB  X10, X11, X9\n  MOVD  X9, -8(X29)\n"),
        "{rem}"
    );
}

#[test]
fn every_lir_form_selects_to_encodable_progs() {
    use crate::build::lir::{BinOp, Block, ChkOp, CmpOp, Inst, LirFn, Term};
    let mut insts = vec![Inst::Const(1, i64::MIN), Inst::Move(2, 1)];
    insts.extend(
        [
            BinOp::Add,
            BinOp::Sub,
            BinOp::Mul,
            BinOp::And,
            BinOp::Or,
            BinOp::Shl,
            BinOp::Shr,
            BinOp::UDiv,
            BinOp::URem,
            BinOp::SDiv,
            BinOp::SRem,
            BinOp::SMulH,
            BinOp::Sar,
        ]
        .map(|op| Inst::Bin(op, 3, 1, 2)),
    );
    insts.extend(
        [
            ChkOp::Add,
            ChkOp::Sub,
            ChkOp::Mul,
            ChkOp::Div,
            ChkOp::Rem,
            ChkOp::DivZero,
            ChkOp::RemZero,
            ChkOp::DivOver,
            ChkOp::RemOver,
        ]
        .map(|op| Inst::Chk(op, 3, 1, 2, 0)),
    );
    insts.extend(
        [
            CmpOp::Eq,
            CmpOp::Ne,
            CmpOp::Lt,
            CmpOp::Le,
            CmpOp::Gt,
            CmpOp::Ge,
            CmpOp::ULt,
        ]
        .map(|op| Inst::Cmp(op, 3, 1, 2)),
    );
    insts.extend([
        Inst::Neg(3, 1, 0),
        Inst::Addr(3, "str.0".to_owned()),
        Inst::Load(3, 0, 8),
        Inst::Load8(3, 0, 9),
        Inst::Store(0, 8, 3),
        Inst::Store8(0, 9, 3),
        Inst::Call(Some(3), "g".to_owned(), vec![1, 2]),
    ]);
    let function = LirFn {
        name: "f".to_owned(),
        params: 1,
        vregs: 4,
        blocks: vec![
            Block {
                insts,
                term: Term::Branch(3, 1, 2),
            },
            Block {
                insts: vec![],
                term: Term::Jump(2),
            },
            Block {
                insts: vec![],
                term: Term::Raise(0, 0),
            },
        ],
        stack_site: Some(1),
        heap: std::collections::BTreeMap::new(),
        param_ranges: vec![],
        lines: crate::build::lir::Lines::default(),
    };
    let progs = select(&function);
    let text = dump(&progs);
    for expected in [
        "  ADDS  X10, X9, X11\n  BVS   L",
        "  SUBS  X10, X9, X11\n  BVS   L",
        "  NEGS  X9, X11\n  BVS   L",
        "  UDIV  X10, X9, X11\n  MSUB  X10, X11, X9\n  MOVD  X9, -24(X29)\n",
        "  MOVD  -16(X29), X10\n  SDIV  X10, X9, X11\n  MOVD  X11, -24(X29)\n",
        "  MOVD  -16(X29), X10\n  SDIV  X10, X9, X11\n  MSUB  X10, X11, X9\n",
        "  SMULH X10, X9, X11\n  MOVD  X11, -24(X29)\n",
        "  ASR   X10, X9, X11\n",
        "  CMP   X10, X9\n  CSETLO X11\n",
        "  ADRP  str.0(SB), X9\n  ADD   str.0(SB), X9, X9\n",
        "  MOVD  -8(X29), X9\n  MOVD  X9, 0(RSP)\n  MOVD  -16(X29), X9\n  MOVD  X9, 8(RSP)\n  CALL  g(SB)\n  MOVD  16(RSP), X9\n",
        "  MOVD  -24(X29), X9\n  CBNZ  X9, L1\n  JMP   L2\nLABEL L1\n  JMP   L2\nLABEL L2\n  ADRP  site.0(SB), X9\n  ADD   site.0(SB), X9, X9\n  JMP   rt.fault(SB)\n",
        "  MOVD  -24(X29), X10\n  MOVBU X10, 9(X9)\n",
    ] {
        assert!(text.contains(expected), "{expected}\nnot in\n{text}");
    }
    assert!(encode(&progs).is_ok(), "{:?}", encode(&progs));
}

#[test]
fn a_tail_call_restores_the_frame_and_branches_to_the_callee() {
    use crate::build::lir::{Block, LirFn, Term};
    let function = LirFn {
        name: "m.f".to_owned(),
        params: 1,
        vregs: 1,
        blocks: vec![Block {
            insts: vec![],
            term: Term::TailCall("m.g".to_owned(), 1),
        }],
        stack_site: None,
        heap: std::collections::BTreeMap::new(),
        param_ranges: vec![],
        lines: crate::build::lir::Lines::default(),
    };
    let progs = select(&function);
    assert_eq!(
        dump(&progs),
        "TEXT m.f(SB)\n  STP   X29, X30, -16(RSP)!\n  MOVD  RSP, X29\n  SUB   $16, RSP, RSP\n  MOVD  X29, RSP\n  LDP   (RSP)+16, X29, X30\n  JMP   m.g(SB)\n"
    );
    assert!(encode(&progs).is_ok());
}

#[test]
fn a_frame_with_many_slots_reaches_them_through_x17() {
    use crate::build::lir::{Block, Inst, LirFn, Term};
    // vreg 40 is at -8*41 = -328(X29), past LDUR's -256
    let function = LirFn {
        name: "f".to_owned(),
        params: 0,
        vregs: 41,
        blocks: vec![Block {
            insts: vec![Inst::Const(40, 7)],
            term: Term::Ret(Some(40)),
        }],
        stack_site: None,
        heap: std::collections::BTreeMap::new(),
        param_ranges: vec![],
        lines: crate::build::lir::Lines::default(),
    };
    let progs = select(&function);
    assert!(dump(&progs).contains("  MOVD  X9, -328(X29)\n"));
    let encoded = encode(&progs).unwrap();
    // SUB X17, X29, #328; STR X9, [X17]
    assert!(
        hex(&encoded.bytes).contains("b1 23 05 d1 29 02 00 f9"),
        "{}",
        hex(&encoded.bytes)
    );
}

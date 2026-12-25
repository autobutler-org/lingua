TEXT arena.digits(SB)
  LEAQ  -352(SP), R11
  CMPQ  R11, rt.stack_limit(SB)
  JCS   L6
  PUSHQ BP
  MOVQ  SP, BP
  SUBQ  $336, SP
  MOVQ  16(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.int_to_text(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -8(BP)
  LEAQ  str.0(SB), AX
  MOVQ  AX, -16(BP)
  MOVQ  16(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.int_to_text(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -24(BP)
  MOVQ  $32, AX
  MOVQ  AX, -32(BP)
  MOVQ  -32(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.alloc(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -40(BP)
  MOVQ  $3, AX
  MOVQ  AX, -48(BP)
  MOVQ  -40(BP), AX
  MOVQ  -48(BP), CX
  MOVQ  CX, 0(AX)
  MOVQ  -40(BP), AX
  MOVQ  -8(BP), CX
  MOVQ  CX, 8(AX)
  MOVQ  -40(BP), AX
  MOVQ  -16(BP), CX
  MOVQ  CX, 16(AX)
  MOVQ  -40(BP), AX
  MOVQ  -24(BP), CX
  MOVQ  CX, 24(AX)
  MOVQ  -40(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.text_concat(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -56(BP)
  MOVQ  -56(BP), AX
  MOVQ  AX, -64(BP)
  LEAQ  str.0(SB), AX
  MOVQ  AX, -72(BP)
  LEAQ  site.1(SB), AX
  MOVQ  AX, -80(BP)
  MOVQ  -64(BP), AX
  MOVQ  AX, 0(SP)
  MOVQ  -72(BP), AX
  MOVQ  AX, 8(SP)
  MOVQ  -80(BP), AX
  MOVQ  AX, 16(SP)
  CALL  rt.split(SB)
  MOVQ  24(SP), AX
  MOVQ  AX, -88(BP)
  MOVQ  -88(BP), AX
  MOVQ  AX, -96(BP)
  MOVQ  16(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.int_to_text(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -104(BP)
  MOVQ  $16, AX
  MOVQ  AX, -112(BP)
  MOVQ  -112(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.alloc(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -120(BP)
  MOVQ  $1, AX
  MOVQ  AX, -128(BP)
  MOVQ  -120(BP), AX
  MOVQ  -128(BP), CX
  MOVQ  CX, 0(AX)
  MOVQ  -120(BP), AX
  MOVQ  -104(BP), CX
  MOVQ  CX, 8(AX)
  MOVQ  -120(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.text_concat(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -136(BP)
  MOVQ  $0, AX
  MOVQ  AX, -144(BP)
  MOVQ  $9, AX
  MOVQ  AX, -152(BP)
  MOVQ  -136(BP), AX
  MOVQ  AX, 0(SP)
  MOVQ  -144(BP), AX
  MOVQ  AX, 8(SP)
  MOVQ  -152(BP), AX
  MOVQ  AX, 16(SP)
  CALL  rt.int_in_text(SB)
  MOVQ  24(SP), AX
  MOVQ  AX, -160(BP)
  MOVQ  -160(BP), AX
  MOVQ  0(AX), AX
  MOVQ  AX, -168(BP)
  MOVQ  $0, AX
  MOVQ  AX, -176(BP)
  MOVQ  -168(BP), AX
  MOVQ  -176(BP), CX
  CMPQ  AX, CX
  SETEQ AX
  MOVBQZX AX, AX
  MOVQ  AX, -184(BP)
  MOVQ  -184(BP), AX
  TESTQ AX, AX
  JNE   L3
  JMP   L2
LABEL L1
  MOVQ  $0, AX
  MOVQ  AX, -296(BP)
  MOVQ  -296(BP), AX
  MOVQ  AX, 32(BP)
  MOVQ  BP, SP
  POPQ  BP
  RET
LABEL L2
  MOVQ  -160(BP), AX
  MOVQ  0(AX), AX
  MOVQ  AX, -208(BP)
  MOVQ  $1, AX
  MOVQ  AX, -216(BP)
  MOVQ  -208(BP), AX
  MOVQ  -216(BP), CX
  CMPQ  AX, CX
  SETEQ AX
  MOVBQZX AX, AX
  MOVQ  AX, -224(BP)
  MOVQ  -224(BP), AX
  TESTQ AX, AX
  JNE   L5
  JMP   L4
LABEL L3
  MOVQ  -160(BP), AX
  MOVQ  8(AX), AX
  MOVQ  AX, -192(BP)
  MOVQ  $1, AX
  MOVQ  AX, -200(BP)
  MOVQ  -200(BP), AX
  MOVQ  AX, 32(BP)
  MOVQ  BP, SP
  POPQ  BP
  RET
LABEL L4
  LEAQ  site.4(SB), AX
  JMP   rt.fault(SB)
LABEL L5
  MOVQ  -160(BP), AX
  MOVQ  8(AX), AX
  MOVQ  AX, -232(BP)
  MOVQ  $10, AX
  MOVQ  AX, -240(BP)
  MOVQ  16(BP), AX
  MOVQ  -240(BP), CX
  TESTQ CX, CX
  JEQ   L7
  CMPQ  CX, $-1
  JNE   L9
  MOVQ  $-9223372036854775808, DX
  CMPQ  AX, DX
  JEQ   L8
LABEL L9
  CQO
  IDIVQ CX
  MOVQ  AX, -248(BP)
  MOVQ  -96(BP), AX
  MOVQ  0(AX), AX
  MOVQ  AX, -256(BP)
  MOVQ  $1, AX
  MOVQ  AX, -264(BP)
  MOVQ  -256(BP), AX
  MOVQ  -264(BP), CX
  SUBQ  CX, AX
  JOS   L10
  MOVQ  AX, -272(BP)
  MOVQ  -248(BP), AX
  MOVQ  AX, -280(BP)
  MOVQ  -272(BP), AX
  MOVQ  AX, -288(BP)
  MOVQ  -280(BP), AX
  MOVQ  AX, 16(BP)
  MOVQ  -288(BP), AX
  MOVQ  AX, 24(BP)
  MOVQ  BP, SP
  POPQ  BP
  JMP   arena.digits_from(SB)
LABEL L6
  LEAQ  site.0(SB), AX
  JMP   rt.fault(SB)
LABEL L7
  LEAQ  site.2(SB), AX
  JMP   rt.fault(SB)
LABEL L8
  LEAQ  site.2.1(SB), AX
  JMP   rt.fault(SB)
LABEL L10
  LEAQ  site.3(SB), AX
  JMP   rt.fault(SB)

TEXT arena.digits_from(SB)
  LEAQ  -176(SP), R11
  CMPQ  R11, rt.stack_limit(SB)
  JCS   L4
  PUSHQ BP
  MOVQ  SP, BP
  SUBQ  $160, SP
LABEL L0
  MOVQ  16(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.int_to_text(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -8(BP)
  MOVQ  $16, AX
  MOVQ  AX, -16(BP)
  MOVQ  -16(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.alloc(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -24(BP)
  MOVQ  $1, AX
  MOVQ  AX, -32(BP)
  MOVQ  -24(BP), AX
  MOVQ  -32(BP), CX
  MOVQ  CX, 0(AX)
  MOVQ  -24(BP), AX
  MOVQ  -8(BP), CX
  MOVQ  CX, 8(AX)
  MOVQ  -24(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.text_concat(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -40(BP)
  MOVQ  -40(BP), AX
  MOVQ  AX, -48(BP)
  LEAQ  str.1(SB), AX
  MOVQ  AX, -56(BP)
  MOVQ  -48(BP), AX
  MOVQ  AX, 0(SP)
  MOVQ  -56(BP), AX
  MOVQ  AX, 8(SP)
  CALL  rt.text_eq(SB)
  MOVQ  16(SP), AX
  MOVQ  AX, -64(BP)
  MOVQ  $1, AX
  MOVQ  AX, -72(BP)
  MOVQ  -64(BP), AX
  MOVQ  -72(BP), CX
  CMPQ  AX, CX
  SETEQ AX
  MOVBQZX AX, AX
  MOVQ  AX, -80(BP)
  MOVQ  -80(BP), AX
  TESTQ AX, AX
  JNE   L1
  JMP   L2
LABEL L1
  MOVQ  24(BP), AX
  MOVQ  AX, 32(BP)
  MOVQ  BP, SP
  POPQ  BP
  RET
LABEL L2
  JMP   L3
LABEL L3
  MOVQ  $10, AX
  MOVQ  AX, -88(BP)
  MOVQ  16(BP), AX
  MOVQ  -88(BP), CX
  TESTQ CX, CX
  JEQ   L5
  CMPQ  CX, $-1
  JNE   L7
  MOVQ  $-9223372036854775808, DX
  CMPQ  AX, DX
  JEQ   L6
LABEL L7
  CQO
  IDIVQ CX
  MOVQ  AX, -96(BP)
  MOVQ  $1, AX
  MOVQ  AX, -104(BP)
  MOVQ  24(BP), AX
  MOVQ  -104(BP), CX
  ADDQ  CX, AX
  JOS   L8
  MOVQ  AX, -112(BP)
  MOVQ  -96(BP), AX
  MOVQ  AX, -120(BP)
  MOVQ  -112(BP), AX
  MOVQ  AX, -128(BP)
  MOVQ  -120(BP), AX
  MOVQ  AX, 16(BP)
  MOVQ  -128(BP), AX
  MOVQ  AX, 24(BP)
  JMP   L0
LABEL L4
  LEAQ  site.5(SB), AX
  JMP   rt.fault(SB)
LABEL L5
  LEAQ  site.6(SB), AX
  JMP   rt.fault(SB)
LABEL L6
  LEAQ  site.6.1(SB), AX
  JMP   rt.fault(SB)
LABEL L8
  LEAQ  site.7(SB), AX
  JMP   rt.fault(SB)

TEXT arena.same(SB)
  LEAQ  -80(SP), R11
  CMPQ  R11, rt.stack_limit(SB)
  JCS   L1
  PUSHQ BP
  MOVQ  SP, BP
  SUBQ  $64, SP
  MOVQ  16(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.lower(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -8(BP)
  MOVQ  24(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.lower(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -16(BP)
  MOVQ  -8(BP), AX
  MOVQ  AX, 0(SP)
  MOVQ  -16(BP), AX
  MOVQ  AX, 8(SP)
  CALL  rt.text_eq(SB)
  MOVQ  16(SP), AX
  MOVQ  AX, -24(BP)
  MOVQ  $1, AX
  MOVQ  AX, -32(BP)
  MOVQ  -24(BP), AX
  MOVQ  -32(BP), CX
  CMPQ  AX, CX
  SETEQ AX
  MOVBQZX AX, AX
  MOVQ  AX, -40(BP)
  MOVQ  -40(BP), AX
  MOVQ  AX, 32(BP)
  MOVQ  BP, SP
  POPQ  BP
  RET
LABEL L1
  LEAQ  site.8(SB), AX
  JMP   rt.fault(SB)

TEXT arena.price(SB)
  LEAQ  -192(SP), R11
  CMPQ  R11, rt.stack_limit(SB)
  JCS   L9
  PUSHQ BP
  MOVQ  SP, BP
  SUBQ  $176, SP
  MOVQ  $0, AX
  MOVQ  AX, -8(BP)
  MOVQ  $1000000, AX
  MOVQ  AX, -16(BP)
  MOVQ  16(BP), AX
  MOVQ  AX, 0(SP)
  MOVQ  -8(BP), AX
  MOVQ  AX, 8(SP)
  MOVQ  -16(BP), AX
  MOVQ  AX, 16(SP)
  CALL  rt.int_in_int(SB)
  MOVQ  24(SP), AX
  MOVQ  AX, -24(BP)
  MOVQ  -24(BP), AX
  MOVQ  0(AX), AX
  MOVQ  AX, -32(BP)
  MOVQ  $0, AX
  MOVQ  AX, -40(BP)
  MOVQ  -32(BP), AX
  MOVQ  -40(BP), CX
  CMPQ  AX, CX
  SETEQ AX
  MOVBQZX AX, AX
  MOVQ  AX, -48(BP)
  MOVQ  -48(BP), AX
  TESTQ AX, AX
  JNE   L3
  JMP   L2
LABEL L1
  MOVQ  $0, AX
  MOVQ  AX, -136(BP)
  MOVQ  -136(BP), AX
  MOVQ  AX, 24(BP)
  MOVQ  BP, SP
  POPQ  BP
  RET
LABEL L2
  MOVQ  -24(BP), AX
  MOVQ  0(AX), AX
  MOVQ  AX, -96(BP)
  MOVQ  $1, AX
  MOVQ  AX, -104(BP)
  MOVQ  -96(BP), AX
  MOVQ  -104(BP), CX
  CMPQ  AX, CX
  SETEQ AX
  MOVBQZX AX, AX
  MOVQ  AX, -112(BP)
  MOVQ  -112(BP), AX
  TESTQ AX, AX
  JNE   L8
  JMP   L7
LABEL L3
  MOVQ  -24(BP), AX
  MOVQ  8(AX), AX
  MOVQ  AX, -56(BP)
  MOVQ  -56(BP), AX
  MOVQ  AX, -64(BP)
  MOVQ  $0, AX
  MOVQ  AX, -72(BP)
  MOVQ  -64(BP), AX
  MOVQ  -72(BP), CX
  CMPQ  AX, CX
  SETGE AX
  MOVBQZX AX, AX
  MOVQ  AX, -88(BP)
  MOVQ  -88(BP), AX
  TESTQ AX, AX
  JNE   L4
  JMP   L5
LABEL L4
  MOVQ  -64(BP), AX
  MOVQ  AX, -80(BP)
  JMP   L6
LABEL L5
  MOVQ  -72(BP), AX
  MOVQ  AX, -80(BP)
  JMP   L6
LABEL L6
  MOVQ  -80(BP), AX
  MOVQ  AX, 24(BP)
  MOVQ  BP, SP
  POPQ  BP
  RET
LABEL L7
  LEAQ  site.10(SB), AX
  JMP   rt.fault(SB)
LABEL L8
  MOVQ  -24(BP), AX
  MOVQ  8(AX), AX
  MOVQ  AX, -120(BP)
  MOVQ  $0, AX
  MOVQ  AX, -128(BP)
  MOVQ  -128(BP), AX
  MOVQ  AX, 24(BP)
  MOVQ  BP, SP
  POPQ  BP
  RET
LABEL L9
  LEAQ  site.9(SB), AX
  JMP   rt.fault(SB)

TEXT arena.report(SB)
  LEAQ  -96(SP), R11
  CMPQ  R11, rt.stack_limit(SB)
  JCS   L1
  PUSHQ BP
  MOVQ  SP, BP
  SUBQ  $80, SP
  LEAQ  str.2(SB), AX
  MOVQ  AX, -8(BP)
  MOVQ  16(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.int_to_text(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -16(BP)
  MOVQ  $24, AX
  MOVQ  AX, -24(BP)
  MOVQ  -24(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.alloc(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -32(BP)
  MOVQ  $2, AX
  MOVQ  AX, -40(BP)
  MOVQ  -32(BP), AX
  MOVQ  -40(BP), CX
  MOVQ  CX, 0(AX)
  MOVQ  -32(BP), AX
  MOVQ  -8(BP), CX
  MOVQ  CX, 8(AX)
  MOVQ  -32(BP), AX
  MOVQ  -16(BP), CX
  MOVQ  CX, 16(AX)
  MOVQ  -32(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.text_concat(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -48(BP)
  MOVQ  -48(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.log(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -56(BP)
  MOVQ  $0, AX
  MOVQ  AX, -64(BP)
  MOVQ  -64(BP), AX
  MOVQ  AX, 24(BP)
  MOVQ  BP, SP
  POPQ  BP
  RET
LABEL L1
  LEAQ  site.11(SB), AX
  JMP   rt.fault(SB)

TEXT arena.label(SB)
  LEAQ  -96(SP), R11
  CMPQ  R11, rt.stack_limit(SB)
  JCS   L1
  PUSHQ BP
  MOVQ  SP, BP
  SUBQ  $80, SP
  LEAQ  str.3(SB), AX
  MOVQ  AX, -8(BP)
  MOVQ  16(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.int_to_text(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -16(BP)
  LEAQ  str.4(SB), AX
  MOVQ  AX, -24(BP)
  MOVQ  $32, AX
  MOVQ  AX, -32(BP)
  MOVQ  -32(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.alloc(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -40(BP)
  MOVQ  $3, AX
  MOVQ  AX, -48(BP)
  MOVQ  -40(BP), AX
  MOVQ  -48(BP), CX
  MOVQ  CX, 0(AX)
  MOVQ  -40(BP), AX
  MOVQ  -8(BP), CX
  MOVQ  CX, 8(AX)
  MOVQ  -40(BP), AX
  MOVQ  -16(BP), CX
  MOVQ  CX, 16(AX)
  MOVQ  -40(BP), AX
  MOVQ  -24(BP), CX
  MOVQ  CX, 24(AX)
  MOVQ  -40(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.text_concat(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -56(BP)
  MOVQ  -56(BP), AX
  MOVQ  AX, 24(BP)
  MOVQ  BP, SP
  POPQ  BP
  RET
LABEL L1
  LEAQ  site.12(SB), AX
  JMP   rt.fault(SB)

TEXT arena.pair(SB)
  LEAQ  -80(SP), R11
  CMPQ  R11, rt.stack_limit(SB)
  JCS   L1
  PUSHQ BP
  MOVQ  SP, BP
  SUBQ  $64, SP
  MOVQ  16(BP), AX
  MOVQ  AX, 0(SP)
  CALL  arena.label(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -8(BP)
  MOVQ  $1, AX
  MOVQ  AX, -16(BP)
  MOVQ  16(BP), AX
  MOVQ  -16(BP), CX
  ADDQ  CX, AX
  JOS   L2
  MOVQ  AX, -24(BP)
  MOVQ  -24(BP), AX
  MOVQ  AX, 0(SP)
  CALL  arena.label(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -32(BP)
  MOVQ  $16, AX
  MOVQ  AX, -40(BP)
  MOVQ  -40(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.alloc(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -48(BP)
  MOVQ  -48(BP), AX
  MOVQ  -8(BP), CX
  MOVQ  CX, 0(AX)
  MOVQ  -48(BP), AX
  MOVQ  -32(BP), CX
  MOVQ  CX, 8(AX)
  MOVQ  -48(BP), AX
  MOVQ  AX, 24(BP)
  MOVQ  BP, SP
  POPQ  BP
  RET
LABEL L1
  LEAQ  site.13(SB), AX
  JMP   rt.fault(SB)
LABEL L2
  LEAQ  site.14(SB), AX
  JMP   rt.fault(SB)

TEXT arena.priced(SB)
  LEAQ  -192(SP), R11
  CMPQ  R11, rt.stack_limit(SB)
  JCS   L7
  PUSHQ BP
  MOVQ  SP, BP
  SUBQ  $176, SP
  MOVQ  $0, AX
  MOVQ  AX, -8(BP)
  MOVQ  -8(BP), AX
  MOVQ  AX, -16(BP)
  MOVQ  $0, AX
  MOVQ  AX, -24(BP)
  MOVQ  16(BP), AX
  MOVQ  AX, -32(BP)
  MOVQ  -24(BP), AX
  MOVQ  AX, -40(BP)
  JMP   L1
LABEL L1
  MOVQ  -40(BP), AX
  MOVQ  -32(BP), CX
  CMPQ  AX, CX
  SETLT AX
  MOVBQZX AX, AX
  MOVQ  AX, -48(BP)
  MOVQ  -48(BP), AX
  TESTQ AX, AX
  JNE   L2
  JMP   L3
LABEL L2
  MOVQ  -40(BP), AX
  MOVQ  AX, -56(BP)
  LEAQ  str.5(SB), AX
  MOVQ  AX, -64(BP)
  LEAQ  str.6(SB), AX
  MOVQ  AX, -72(BP)
  MOVQ  -64(BP), AX
  MOVQ  AX, 0(SP)
  MOVQ  -72(BP), AX
  MOVQ  AX, 8(SP)
  CALL  arena.same(SB)
  MOVQ  16(SP), AX
  MOVQ  AX, -80(BP)
  MOVQ  -80(BP), AX
  TESTQ AX, AX
  JNE   L4
  JMP   L5
LABEL L3
  MOVQ  -16(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.int_to_text(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -112(BP)
  MOVQ  $16, AX
  MOVQ  AX, -120(BP)
  MOVQ  -120(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.alloc(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -128(BP)
  MOVQ  $1, AX
  MOVQ  AX, -136(BP)
  MOVQ  -128(BP), AX
  MOVQ  -136(BP), CX
  MOVQ  CX, 0(AX)
  MOVQ  -128(BP), AX
  MOVQ  -112(BP), CX
  MOVQ  CX, 8(AX)
  MOVQ  -128(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.text_concat(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -144(BP)
  MOVQ  -144(BP), AX
  MOVQ  AX, 24(BP)
  MOVQ  BP, SP
  POPQ  BP
  RET
LABEL L4
  MOVQ  -56(BP), AX
  MOVQ  AX, 0(SP)
  CALL  arena.price(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -88(BP)
  MOVQ  -16(BP), AX
  MOVQ  -88(BP), CX
  ADDQ  CX, AX
  JOS   L8
  MOVQ  AX, -96(BP)
  MOVQ  -96(BP), AX
  MOVQ  AX, -16(BP)
  JMP   L6
LABEL L5
  JMP   L6
LABEL L6
  MOVQ  $1, AX
  MOVQ  AX, -104(BP)
  MOVQ  -40(BP), AX
  MOVQ  -104(BP), CX
  ADDQ  CX, AX
  MOVQ  AX, -40(BP)
  JMP   L1
LABEL L7
  LEAQ  site.15(SB), AX
  JMP   rt.fault(SB)
LABEL L8
  LEAQ  site.16(SB), AX
  JMP   rt.fault(SB)

TEXT arena.main(SB)
  LEAQ  -496(SP), R11
  CMPQ  R11, rt.stack_limit(SB)
  JCS   L10
  PUSHQ BP
  MOVQ  SP, BP
  SUBQ  $480, SP
  MOVQ  $7, AX
  MOVQ  AX, -8(BP)
  MOVQ  -8(BP), AX
  MOVQ  AX, 0(SP)
  CALL  arena.pair(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -16(BP)
  MOVQ  -16(BP), AX
  MOVQ  AX, -24(BP)
  MOVQ  $1, AX
  MOVQ  AX, -32(BP)
  MOVQ  -32(BP), AX
  MOVQ  AX, 0(SP)
  CALL  arena.label(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -40(BP)
  MOVQ  $2, AX
  MOVQ  AX, -48(BP)
  MOVQ  -48(BP), AX
  MOVQ  AX, 0(SP)
  CALL  arena.label(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -56(BP)
  MOVQ  $24, AX
  MOVQ  AX, -64(BP)
  MOVQ  -64(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.alloc(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -72(BP)
  MOVQ  $2, AX
  MOVQ  AX, -80(BP)
  MOVQ  -72(BP), AX
  MOVQ  -80(BP), CX
  MOVQ  CX, 0(AX)
  MOVQ  -72(BP), AX
  MOVQ  -40(BP), CX
  MOVQ  CX, 8(AX)
  MOVQ  -72(BP), AX
  MOVQ  -56(BP), CX
  MOVQ  CX, 16(AX)
  MOVQ  -72(BP), AX
  MOVQ  AX, -88(BP)
  MOVQ  $0, AX
  MOVQ  AX, -96(BP)
  MOVQ  -96(BP), AX
  MOVQ  AX, -104(BP)
  MOVQ  $0, AX
  MOVQ  AX, -112(BP)
  MOVQ  $100, AX
  MOVQ  AX, -120(BP)
  MOVQ  -120(BP), AX
  MOVQ  AX, -128(BP)
  MOVQ  -112(BP), AX
  MOVQ  AX, -136(BP)
  JMP   L1
LABEL L1
  MOVQ  -136(BP), AX
  MOVQ  -128(BP), CX
  CMPQ  AX, CX
  SETLT AX
  MOVBQZX AX, AX
  MOVQ  AX, -144(BP)
  MOVQ  -144(BP), AX
  TESTQ AX, AX
  JNE   L2
  JMP   L3
LABEL L2
  MOVQ  -136(BP), AX
  MOVQ  AX, -152(BP)
  MOVQ  $0, AX
  MOVQ  AX, -160(BP)
  MOVQ  -152(BP), AX
  MOVQ  AX, 0(SP)
  MOVQ  -160(BP), AX
  MOVQ  AX, 8(SP)
  CALL  arena.digits(SB)
  MOVQ  16(SP), AX
  MOVQ  AX, -168(BP)
  MOVQ  -152(BP), AX
  MOVQ  AX, 0(SP)
  CALL  arena.price(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -176(BP)
  MOVQ  -168(BP), AX
  MOVQ  -176(BP), CX
  ADDQ  CX, AX
  JOS   L11
  MOVQ  AX, -184(BP)
  MOVQ  -104(BP), AX
  MOVQ  -184(BP), CX
  ADDQ  CX, AX
  JOS   L12
  MOVQ  AX, -192(BP)
  MOVQ  -192(BP), AX
  MOVQ  AX, -104(BP)
  MOVQ  $1, AX
  MOVQ  AX, -200(BP)
  MOVQ  -136(BP), AX
  MOVQ  -200(BP), CX
  ADDQ  CX, AX
  MOVQ  AX, -136(BP)
  JMP   L1
LABEL L3
  LEAQ  str.7(SB), AX
  MOVQ  AX, -208(BP)
  LEAQ  str.8(SB), AX
  MOVQ  AX, -216(BP)
  MOVQ  -208(BP), AX
  MOVQ  AX, 0(SP)
  MOVQ  -216(BP), AX
  MOVQ  AX, 8(SP)
  CALL  arena.same(SB)
  MOVQ  16(SP), AX
  MOVQ  AX, -224(BP)
  MOVQ  -224(BP), AX
  TESTQ AX, AX
  JNE   L4
  JMP   L5
LABEL L4
  MOVQ  -104(BP), AX
  MOVQ  AX, 0(SP)
  CALL  arena.report(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -232(BP)
  JMP   L6
LABEL L5
  JMP   L6
LABEL L6
  MOVQ  $99, AX
  MOVQ  AX, -240(BP)
  MOVQ  -240(BP), AX
  MOVQ  AX, 0(SP)
  CALL  arena.label(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -248(BP)
  MOVQ  -248(BP), AX
  MOVQ  AX, -256(BP)
  MOVQ  $100, AX
  MOVQ  AX, -264(BP)
  MOVQ  -264(BP), AX
  MOVQ  AX, 0(SP)
  CALL  arena.priced(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -272(BP)
  MOVQ  -272(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.log(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -280(BP)
  MOVQ  -24(BP), AX
  MOVQ  0(AX), AX
  MOVQ  AX, -288(BP)
  LEAQ  str.9(SB), AX
  MOVQ  AX, -296(BP)
  MOVQ  -24(BP), AX
  MOVQ  8(AX), AX
  MOVQ  AX, -304(BP)
  LEAQ  str.9(SB), AX
  MOVQ  AX, -312(BP)
  MOVQ  $48, AX
  MOVQ  AX, -320(BP)
  MOVQ  -320(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.alloc(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -328(BP)
  MOVQ  $5, AX
  MOVQ  AX, -336(BP)
  MOVQ  -328(BP), AX
  MOVQ  -336(BP), CX
  MOVQ  CX, 0(AX)
  MOVQ  -328(BP), AX
  MOVQ  -288(BP), CX
  MOVQ  CX, 8(AX)
  MOVQ  -328(BP), AX
  MOVQ  -296(BP), CX
  MOVQ  CX, 16(AX)
  MOVQ  -328(BP), AX
  MOVQ  -304(BP), CX
  MOVQ  CX, 24(AX)
  MOVQ  -328(BP), AX
  MOVQ  -312(BP), CX
  MOVQ  CX, 32(AX)
  MOVQ  -328(BP), AX
  MOVQ  -256(BP), CX
  MOVQ  CX, 40(AX)
  MOVQ  -328(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.text_concat(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -344(BP)
  MOVQ  -344(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.log(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -352(BP)
  MOVQ  -88(BP), AX
  MOVQ  AX, -360(BP)
  MOVQ  -360(BP), AX
  MOVQ  0(AX), AX
  MOVQ  AX, -368(BP)
  MOVQ  $0, AX
  MOVQ  AX, -376(BP)
  MOVQ  -376(BP), AX
  MOVQ  AX, -384(BP)
  JMP   L7
LABEL L7
  MOVQ  -384(BP), AX
  MOVQ  -368(BP), CX
  CMPQ  AX, CX
  SETLT AX
  MOVBQZX AX, AX
  MOVQ  AX, -392(BP)
  MOVQ  -392(BP), AX
  TESTQ AX, AX
  JNE   L8
  JMP   L9
LABEL L8
  MOVQ  $3, AX
  MOVQ  AX, -400(BP)
  MOVQ  -384(BP), AX
  MOVQ  -400(BP), CX
  SHLQ  CX, AX
  MOVQ  AX, -408(BP)
  MOVQ  -360(BP), AX
  MOVQ  -408(BP), CX
  ADDQ  CX, AX
  MOVQ  AX, -416(BP)
  MOVQ  -416(BP), AX
  MOVQ  8(AX), AX
  MOVQ  AX, -424(BP)
  MOVQ  -424(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.log(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -432(BP)
  MOVQ  $1, AX
  MOVQ  AX, -440(BP)
  MOVQ  -384(BP), AX
  MOVQ  -440(BP), CX
  ADDQ  CX, AX
  MOVQ  AX, -384(BP)
  JMP   L7
LABEL L9
  MOVQ  $0, AX
  MOVQ  AX, -448(BP)
  MOVQ  -448(BP), AX
  MOVQ  AX, 16(BP)
  MOVQ  BP, SP
  POPQ  BP
  RET
LABEL L10
  LEAQ  site.17(SB), AX
  JMP   rt.fault(SB)
LABEL L11
  LEAQ  site.18(SB), AX
  JMP   rt.fault(SB)
LABEL L12
  LEAQ  site.19(SB), AX
  JMP   rt.fault(SB)

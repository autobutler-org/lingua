TEXT rc_sharing.grow(SB)
  LEAQ  -224(SP), R11
  CMPQ  R11, rt.stack_limit(SB)
  JCS   L4
  PUSHQ BP
  MOVQ  SP, BP
  SUBQ  $208, SP
LABEL L0
  MOVQ  $0, AX
  MOVQ  AX, -8(BP)
  MOVQ  24(BP), AX
  MOVQ  -8(BP), CX
  CMPQ  AX, CX
  SETEQ AX
  MOVBQZX AX, AX
  MOVQ  AX, -16(BP)
  MOVQ  -16(BP), AX
  TESTQ AX, AX
  JNE   L1
  JMP   L2
LABEL L1
  MOVQ  16(BP), AX
  MOVQ  AX, 40(BP)
  MOVQ  BP, SP
  POPQ  BP
  RET
LABEL L2
  JMP   L3
LABEL L3
  MOVQ  24(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.int_to_text(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -24(BP)
  MOVQ  $16, AX
  MOVQ  AX, -32(BP)
  MOVQ  -32(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.alloc(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -40(BP)
  MOVQ  $1, AX
  MOVQ  AX, -48(BP)
  MOVQ  -40(BP), AX
  MOVQ  -48(BP), CX
  MOVQ  CX, 0(AX)
  MOVQ  -40(BP), AX
  MOVQ  -24(BP), CX
  MOVQ  CX, 8(AX)
  MOVQ  -40(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.text_concat(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -56(BP)
  MOVQ  $16, AX
  MOVQ  AX, -64(BP)
  MOVQ  -64(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.alloc(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -72(BP)
  MOVQ  $1, AX
  MOVQ  AX, -80(BP)
  MOVQ  -72(BP), AX
  MOVQ  -80(BP), CX
  MOVQ  CX, 0(AX)
  MOVQ  -72(BP), AX
  MOVQ  -56(BP), CX
  MOVQ  CX, 8(AX)
  MOVQ  16(BP), AX
  MOVQ  AX, 0(SP)
  MOVQ  -72(BP), AX
  MOVQ  AX, 8(SP)
  CALL  rt.join(SB)
  MOVQ  16(SP), AX
  MOVQ  AX, -88(BP)
  MOVQ  $1, AX
  MOVQ  AX, -96(BP)
  MOVQ  24(BP), AX
  MOVQ  -96(BP), CX
  SUBQ  CX, AX
  JOS   L5
  MOVQ  AX, -104(BP)
  LEAQ  str.0(SB), AX
  MOVQ  AX, -112(BP)
  MOVQ  24(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.int_to_text(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -120(BP)
  MOVQ  $24, AX
  MOVQ  AX, -128(BP)
  MOVQ  -128(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.alloc(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -136(BP)
  MOVQ  $2, AX
  MOVQ  AX, -144(BP)
  MOVQ  -136(BP), AX
  MOVQ  -144(BP), CX
  MOVQ  CX, 0(AX)
  MOVQ  -136(BP), AX
  MOVQ  -112(BP), CX
  MOVQ  CX, 8(AX)
  MOVQ  -136(BP), AX
  MOVQ  -120(BP), CX
  MOVQ  CX, 16(AX)
  MOVQ  -136(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.text_concat(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -152(BP)
  MOVQ  -88(BP), AX
  MOVQ  AX, -160(BP)
  MOVQ  -104(BP), AX
  MOVQ  AX, -168(BP)
  MOVQ  -152(BP), AX
  MOVQ  AX, -176(BP)
  MOVQ  -160(BP), AX
  MOVQ  AX, 16(BP)
  MOVQ  -168(BP), AX
  MOVQ  AX, 24(BP)
  MOVQ  -176(BP), AX
  MOVQ  AX, 32(BP)
  JMP   L0
LABEL L4
  LEAQ  site.0(SB), AX
  JMP   rt.fault(SB)
LABEL L5
  LEAQ  site.1(SB), AX
  JMP   rt.fault(SB)

TEXT rc_sharing.even(SB)
  LEAQ  -192(SP), R11
  CMPQ  R11, rt.stack_limit(SB)
  JCS   L4
  PUSHQ BP
  MOVQ  SP, BP
  SUBQ  $176, SP
  MOVQ  $0, AX
  MOVQ  AX, -8(BP)
  MOVQ  24(BP), AX
  MOVQ  -8(BP), CX
  CMPQ  AX, CX
  SETEQ AX
  MOVBQZX AX, AX
  MOVQ  AX, -16(BP)
  MOVQ  -16(BP), AX
  TESTQ AX, AX
  JNE   L1
  JMP   L2
LABEL L1
  LEAQ  str.1(SB), AX
  MOVQ  AX, -24(BP)
  MOVQ  16(BP), AX
  MOVQ  0(AX), AX
  MOVQ  AX, -32(BP)
  MOVQ  -32(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.int_to_text(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -40(BP)
  MOVQ  $24, AX
  MOVQ  AX, -48(BP)
  MOVQ  -48(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.alloc(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -56(BP)
  MOVQ  $2, AX
  MOVQ  AX, -64(BP)
  MOVQ  -56(BP), AX
  MOVQ  -64(BP), CX
  MOVQ  CX, 0(AX)
  MOVQ  -56(BP), AX
  MOVQ  -24(BP), CX
  MOVQ  CX, 8(AX)
  MOVQ  -56(BP), AX
  MOVQ  -40(BP), CX
  MOVQ  CX, 16(AX)
  MOVQ  -56(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.text_concat(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -72(BP)
  MOVQ  -72(BP), AX
  MOVQ  AX, 40(BP)
  MOVQ  BP, SP
  POPQ  BP
  RET
LABEL L2
  JMP   L3
LABEL L3
  MOVQ  $1, AX
  MOVQ  AX, -80(BP)
  MOVQ  24(BP), AX
  MOVQ  -80(BP), CX
  SUBQ  CX, AX
  JOS   L5
  MOVQ  AX, -88(BP)
  LEAQ  str.2(SB), AX
  MOVQ  AX, -96(BP)
  MOVQ  24(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.int_to_text(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -104(BP)
  MOVQ  $24, AX
  MOVQ  AX, -112(BP)
  MOVQ  -112(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.alloc(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -120(BP)
  MOVQ  $2, AX
  MOVQ  AX, -128(BP)
  MOVQ  -120(BP), AX
  MOVQ  -128(BP), CX
  MOVQ  CX, 0(AX)
  MOVQ  -120(BP), AX
  MOVQ  -96(BP), CX
  MOVQ  CX, 8(AX)
  MOVQ  -120(BP), AX
  MOVQ  -104(BP), CX
  MOVQ  CX, 16(AX)
  MOVQ  -120(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.text_concat(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -136(BP)
  MOVQ  -88(BP), AX
  MOVQ  AX, -144(BP)
  MOVQ  -136(BP), AX
  MOVQ  AX, -152(BP)
  MOVQ  16(BP), AX
  MOVQ  AX, -160(BP)
  MOVQ  -144(BP), AX
  MOVQ  AX, 16(BP)
  MOVQ  -152(BP), AX
  MOVQ  AX, 24(BP)
  MOVQ  -160(BP), AX
  MOVQ  AX, 32(BP)
  MOVQ  BP, SP
  POPQ  BP
  JMP   rc_sharing.odd(SB)
LABEL L4
  LEAQ  site.2(SB), AX
  JMP   rt.fault(SB)
LABEL L5
  LEAQ  site.3(SB), AX
  JMP   rt.fault(SB)

TEXT rc_sharing.odd(SB)
  LEAQ  -160(SP), R11
  CMPQ  R11, rt.stack_limit(SB)
  JCS   L4
  PUSHQ BP
  MOVQ  SP, BP
  SUBQ  $144, SP
  MOVQ  $0, AX
  MOVQ  AX, -8(BP)
  MOVQ  16(BP), AX
  MOVQ  -8(BP), CX
  CMPQ  AX, CX
  SETEQ AX
  MOVBQZX AX, AX
  MOVQ  AX, -16(BP)
  MOVQ  -16(BP), AX
  TESTQ AX, AX
  JNE   L1
  JMP   L2
LABEL L1
  LEAQ  str.3(SB), AX
  MOVQ  AX, -24(BP)
  MOVQ  $24, AX
  MOVQ  AX, -32(BP)
  MOVQ  -32(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.alloc(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -40(BP)
  MOVQ  $2, AX
  MOVQ  AX, -48(BP)
  MOVQ  -40(BP), AX
  MOVQ  -48(BP), CX
  MOVQ  CX, 0(AX)
  MOVQ  -40(BP), AX
  MOVQ  -24(BP), CX
  MOVQ  CX, 8(AX)
  MOVQ  -40(BP), AX
  MOVQ  24(BP), CX
  MOVQ  CX, 16(AX)
  MOVQ  -40(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.text_concat(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -56(BP)
  MOVQ  -56(BP), AX
  MOVQ  AX, 40(BP)
  MOVQ  BP, SP
  POPQ  BP
  RET
LABEL L2
  JMP   L3
LABEL L3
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
  MOVQ  24(BP), CX
  MOVQ  CX, 8(AX)
  MOVQ  -72(BP), AX
  MOVQ  24(BP), CX
  MOVQ  CX, 16(AX)
  MOVQ  32(BP), AX
  MOVQ  AX, 0(SP)
  MOVQ  -72(BP), AX
  MOVQ  AX, 8(SP)
  CALL  rt.join(SB)
  MOVQ  16(SP), AX
  MOVQ  AX, -88(BP)
  MOVQ  $1, AX
  MOVQ  AX, -96(BP)
  MOVQ  16(BP), AX
  MOVQ  -96(BP), CX
  SUBQ  CX, AX
  JOS   L5
  MOVQ  AX, -104(BP)
  MOVQ  -88(BP), AX
  MOVQ  AX, -112(BP)
  MOVQ  -104(BP), AX
  MOVQ  AX, -120(BP)
  MOVQ  -112(BP), AX
  MOVQ  AX, 16(BP)
  MOVQ  -120(BP), AX
  MOVQ  AX, 24(BP)
  MOVQ  BP, SP
  POPQ  BP
  JMP   rc_sharing.even(SB)
LABEL L4
  LEAQ  site.4(SB), AX
  JMP   rt.fault(SB)
LABEL L5
  LEAQ  site.5(SB), AX
  JMP   rt.fault(SB)

TEXT rc_sharing.first(SB)
  LEAQ  -144(SP), R11
  CMPQ  R11, rt.stack_limit(SB)
  JCS   L6
  PUSHQ BP
  MOVQ  SP, BP
  SUBQ  $128, SP
  MOVQ  $0, AX
  MOVQ  AX, -8(BP)
  MOVQ  16(BP), AX
  MOVQ  AX, 0(SP)
  MOVQ  -8(BP), AX
  MOVQ  AX, 8(SP)
  CALL  rt.list_index(SB)
  MOVQ  16(SP), AX
  MOVQ  AX, -16(BP)
  MOVQ  -16(BP), AX
  MOVQ  0(AX), AX
  MOVQ  AX, -24(BP)
  MOVQ  $0, AX
  MOVQ  AX, -32(BP)
  MOVQ  -24(BP), AX
  MOVQ  -32(BP), CX
  CMPQ  AX, CX
  SETEQ AX
  MOVBQZX AX, AX
  MOVQ  AX, -40(BP)
  MOVQ  -40(BP), AX
  TESTQ AX, AX
  JNE   L3
  JMP   L2
LABEL L1
  MOVQ  $0, AX
  MOVQ  AX, -104(BP)
  MOVQ  -104(BP), AX
  MOVQ  AX, 24(BP)
  MOVQ  BP, SP
  POPQ  BP
  RET
LABEL L2
  MOVQ  -16(BP), AX
  MOVQ  0(AX), AX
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
  JNE   L5
  JMP   L4
LABEL L3
  MOVQ  -16(BP), AX
  MOVQ  8(AX), AX
  MOVQ  AX, -48(BP)
  MOVQ  -48(BP), AX
  MOVQ  AX, -56(BP)
  MOVQ  -56(BP), AX
  MOVQ  AX, 24(BP)
  MOVQ  BP, SP
  POPQ  BP
  RET
LABEL L4
  LEAQ  site.7(SB), AX
  JMP   rt.fault(SB)
LABEL L5
  MOVQ  -16(BP), AX
  MOVQ  8(AX), AX
  MOVQ  AX, -88(BP)
  LEAQ  str.4(SB), AX
  MOVQ  AX, -96(BP)
  MOVQ  -96(BP), AX
  MOVQ  AX, 24(BP)
  MOVQ  BP, SP
  POPQ  BP
  RET
LABEL L6
  LEAQ  site.6(SB), AX
  JMP   rt.fault(SB)

TEXT rc_sharing.twice(SB)
  LEAQ  -64(SP), R11
  CMPQ  R11, rt.stack_limit(SB)
  JCS   L1
  PUSHQ BP
  MOVQ  SP, BP
  SUBQ  $48, SP
  MOVQ  $24, AX
  MOVQ  AX, -8(BP)
  MOVQ  -8(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.alloc(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -16(BP)
  MOVQ  $2, AX
  MOVQ  AX, -24(BP)
  MOVQ  -16(BP), AX
  MOVQ  -24(BP), CX
  MOVQ  CX, 0(AX)
  MOVQ  -16(BP), AX
  MOVQ  16(BP), CX
  MOVQ  CX, 8(AX)
  MOVQ  -16(BP), AX
  MOVQ  16(BP), CX
  MOVQ  CX, 16(AX)
  MOVQ  -16(BP), AX
  MOVQ  AX, 24(BP)
  MOVQ  BP, SP
  POPQ  BP
  RET
LABEL L1
  LEAQ  site.8(SB), AX
  JMP   rt.fault(SB)

TEXT rc_sharing.leaves(SB)
  LEAQ  -240(SP), R11
  CMPQ  R11, rt.stack_limit(SB)
  JCS   L9
  PUSHQ BP
  MOVQ  SP, BP
  SUBQ  $224, SP
  MOVQ  16(BP), AX
  MOVQ  0(AX), AX
  MOVQ  AX, -8(BP)
  MOVQ  $0, AX
  MOVQ  AX, -16(BP)
  MOVQ  -8(BP), AX
  MOVQ  -16(BP), CX
  CMPQ  AX, CX
  SETEQ AX
  MOVBQZX AX, AX
  MOVQ  AX, -24(BP)
  MOVQ  -24(BP), AX
  TESTQ AX, AX
  JNE   L3
  JMP   L2
LABEL L1
  MOVQ  $0, AX
  MOVQ  AX, -200(BP)
  MOVQ  -200(BP), AX
  MOVQ  AX, 24(BP)
  MOVQ  BP, SP
  POPQ  BP
  RET
LABEL L2
  MOVQ  16(BP), AX
  MOVQ  0(AX), AX
  MOVQ  AX, -48(BP)
  MOVQ  $1, AX
  MOVQ  AX, -56(BP)
  MOVQ  -48(BP), AX
  MOVQ  -56(BP), CX
  CMPQ  AX, CX
  SETEQ AX
  MOVBQZX AX, AX
  MOVQ  AX, -64(BP)
  MOVQ  -64(BP), AX
  TESTQ AX, AX
  JNE   L5
  JMP   L4
LABEL L3
  MOVQ  16(BP), AX
  MOVQ  8(AX), AX
  MOVQ  AX, -32(BP)
  MOVQ  $1, AX
  MOVQ  AX, -40(BP)
  MOVQ  -40(BP), AX
  MOVQ  AX, 24(BP)
  MOVQ  BP, SP
  POPQ  BP
  RET
LABEL L4
  LEAQ  site.11(SB), AX
  JMP   rt.fault(SB)
LABEL L5
  MOVQ  16(BP), AX
  MOVQ  8(AX), AX
  MOVQ  AX, -72(BP)
  MOVQ  -72(BP), AX
  MOVQ  AX, -80(BP)
  MOVQ  $0, AX
  MOVQ  AX, -88(BP)
  MOVQ  -88(BP), AX
  MOVQ  AX, -96(BP)
  MOVQ  -80(BP), AX
  MOVQ  AX, -104(BP)
  MOVQ  -104(BP), AX
  MOVQ  0(AX), AX
  MOVQ  AX, -112(BP)
  MOVQ  $0, AX
  MOVQ  AX, -120(BP)
  MOVQ  -120(BP), AX
  MOVQ  AX, -128(BP)
  JMP   L6
LABEL L6
  MOVQ  -128(BP), AX
  MOVQ  -112(BP), CX
  CMPQ  AX, CX
  SETLT AX
  MOVBQZX AX, AX
  MOVQ  AX, -136(BP)
  MOVQ  -136(BP), AX
  TESTQ AX, AX
  JNE   L7
  JMP   L8
LABEL L7
  MOVQ  $3, AX
  MOVQ  AX, -144(BP)
  MOVQ  -128(BP), AX
  MOVQ  -144(BP), CX
  SHLQ  CX, AX
  MOVQ  AX, -152(BP)
  MOVQ  -104(BP), AX
  MOVQ  -152(BP), CX
  ADDQ  CX, AX
  MOVQ  AX, -160(BP)
  MOVQ  -160(BP), AX
  MOVQ  8(AX), AX
  MOVQ  AX, -168(BP)
  MOVQ  -168(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rc_sharing.leaves(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -176(BP)
  MOVQ  -96(BP), AX
  MOVQ  -176(BP), CX
  ADDQ  CX, AX
  JOS   L10
  MOVQ  AX, -184(BP)
  MOVQ  -184(BP), AX
  MOVQ  AX, -96(BP)
  MOVQ  $1, AX
  MOVQ  AX, -192(BP)
  MOVQ  -128(BP), AX
  MOVQ  -192(BP), CX
  ADDQ  CX, AX
  MOVQ  AX, -128(BP)
  JMP   L6
LABEL L8
  MOVQ  -96(BP), AX
  MOVQ  AX, 24(BP)
  MOVQ  BP, SP
  POPQ  BP
  RET
LABEL L9
  LEAQ  site.9(SB), AX
  JMP   rt.fault(SB)
LABEL L10
  LEAQ  site.10(SB), AX
  JMP   rt.fault(SB)

TEXT rc_sharing.show(SB)
  LEAQ  -176(SP), R11
  CMPQ  R11, rt.stack_limit(SB)
  JCS   L4
  PUSHQ BP
  MOVQ  SP, BP
  SUBQ  $160, SP
  LEAQ  str.5(SB), AX
  MOVQ  AX, -8(BP)
  MOVQ  -8(BP), AX
  MOVQ  AX, -16(BP)
  MOVQ  16(BP), AX
  MOVQ  AX, -24(BP)
  MOVQ  -24(BP), AX
  MOVQ  0(AX), AX
  MOVQ  AX, -32(BP)
  MOVQ  $0, AX
  MOVQ  AX, -40(BP)
  MOVQ  -40(BP), AX
  MOVQ  AX, -48(BP)
  JMP   L1
LABEL L1
  MOVQ  -48(BP), AX
  MOVQ  -32(BP), CX
  CMPQ  AX, CX
  SETLT AX
  MOVBQZX AX, AX
  MOVQ  AX, -56(BP)
  MOVQ  -56(BP), AX
  TESTQ AX, AX
  JNE   L2
  JMP   L3
LABEL L2
  MOVQ  $3, AX
  MOVQ  AX, -64(BP)
  MOVQ  -48(BP), AX
  MOVQ  -64(BP), CX
  SHLQ  CX, AX
  MOVQ  AX, -72(BP)
  MOVQ  -24(BP), AX
  MOVQ  -72(BP), CX
  ADDQ  CX, AX
  MOVQ  AX, -80(BP)
  MOVQ  -80(BP), AX
  MOVQ  8(AX), AX
  MOVQ  AX, -88(BP)
  LEAQ  str.6(SB), AX
  MOVQ  AX, -96(BP)
  MOVQ  $32, AX
  MOVQ  AX, -104(BP)
  MOVQ  -104(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.alloc(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -112(BP)
  MOVQ  $3, AX
  MOVQ  AX, -120(BP)
  MOVQ  -112(BP), AX
  MOVQ  -120(BP), CX
  MOVQ  CX, 0(AX)
  MOVQ  -112(BP), AX
  MOVQ  -16(BP), CX
  MOVQ  CX, 8(AX)
  MOVQ  -112(BP), AX
  MOVQ  -88(BP), CX
  MOVQ  CX, 16(AX)
  MOVQ  -112(BP), AX
  MOVQ  -96(BP), CX
  MOVQ  CX, 24(AX)
  MOVQ  -112(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.text_concat(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -128(BP)
  MOVQ  -128(BP), AX
  MOVQ  AX, -16(BP)
  MOVQ  $1, AX
  MOVQ  AX, -136(BP)
  MOVQ  -48(BP), AX
  MOVQ  -136(BP), CX
  ADDQ  CX, AX
  MOVQ  AX, -48(BP)
  JMP   L1
LABEL L3
  MOVQ  -16(BP), AX
  MOVQ  AX, 24(BP)
  MOVQ  BP, SP
  POPQ  BP
  RET
LABEL L4
  LEAQ  site.12(SB), AX
  JMP   rt.fault(SB)

TEXT rc_sharing.main(SB)
  LEAQ  -2784(SP), R11
  CMPQ  R11, rt.stack_limit(SB)
  JCS   L38
  PUSHQ BP
  MOVQ  SP, BP
  SUBQ  $2768, SP
  MOVQ  $1, AX
  MOVQ  AX, -8(BP)
  MOVQ  -8(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.int_to_text(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -16(BP)
  MOVQ  $16, AX
  MOVQ  AX, -24(BP)
  MOVQ  -24(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.alloc(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -32(BP)
  MOVQ  $1, AX
  MOVQ  AX, -40(BP)
  MOVQ  -32(BP), AX
  MOVQ  -40(BP), CX
  MOVQ  CX, 0(AX)
  MOVQ  -32(BP), AX
  MOVQ  -16(BP), CX
  MOVQ  CX, 8(AX)
  MOVQ  -32(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.text_concat(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -48(BP)
  MOVQ  $2, AX
  MOVQ  AX, -56(BP)
  MOVQ  -56(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.int_to_text(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -64(BP)
  MOVQ  $16, AX
  MOVQ  AX, -72(BP)
  MOVQ  -72(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.alloc(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -80(BP)
  MOVQ  $1, AX
  MOVQ  AX, -88(BP)
  MOVQ  -80(BP), AX
  MOVQ  -88(BP), CX
  MOVQ  CX, 0(AX)
  MOVQ  -80(BP), AX
  MOVQ  -64(BP), CX
  MOVQ  CX, 8(AX)
  MOVQ  -80(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.text_concat(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -96(BP)
  MOVQ  $24, AX
  MOVQ  AX, -104(BP)
  MOVQ  -104(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.alloc(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -112(BP)
  MOVQ  $2, AX
  MOVQ  AX, -120(BP)
  MOVQ  -112(BP), AX
  MOVQ  -120(BP), CX
  MOVQ  CX, 0(AX)
  MOVQ  -112(BP), AX
  MOVQ  -48(BP), CX
  MOVQ  CX, 8(AX)
  MOVQ  -112(BP), AX
  MOVQ  -96(BP), CX
  MOVQ  CX, 16(AX)
  MOVQ  -112(BP), AX
  MOVQ  AX, -128(BP)
  MOVQ  -128(BP), AX
  MOVQ  AX, -136(BP)
  MOVQ  $3, AX
  MOVQ  AX, -144(BP)
  MOVQ  -144(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.int_to_text(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -152(BP)
  MOVQ  $16, AX
  MOVQ  AX, -160(BP)
  MOVQ  -160(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.alloc(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -168(BP)
  MOVQ  $1, AX
  MOVQ  AX, -176(BP)
  MOVQ  -168(BP), AX
  MOVQ  -176(BP), CX
  MOVQ  CX, 0(AX)
  MOVQ  -168(BP), AX
  MOVQ  -152(BP), CX
  MOVQ  CX, 8(AX)
  MOVQ  -168(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.text_concat(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -184(BP)
  MOVQ  $16, AX
  MOVQ  AX, -192(BP)
  MOVQ  -192(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.alloc(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -200(BP)
  MOVQ  $1, AX
  MOVQ  AX, -208(BP)
  MOVQ  -200(BP), AX
  MOVQ  -208(BP), CX
  MOVQ  CX, 0(AX)
  MOVQ  -200(BP), AX
  MOVQ  -184(BP), CX
  MOVQ  CX, 8(AX)
  MOVQ  -128(BP), AX
  MOVQ  AX, 0(SP)
  MOVQ  -200(BP), AX
  MOVQ  AX, 8(SP)
  CALL  rt.join(SB)
  MOVQ  16(SP), AX
  MOVQ  AX, -216(BP)
  MOVQ  -216(BP), AX
  MOVQ  AX, -128(BP)
  MOVQ  $4, AX
  MOVQ  AX, -224(BP)
  MOVQ  -224(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.int_to_text(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -232(BP)
  MOVQ  $16, AX
  MOVQ  AX, -240(BP)
  MOVQ  -240(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.alloc(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -248(BP)
  MOVQ  $1, AX
  MOVQ  AX, -256(BP)
  MOVQ  -248(BP), AX
  MOVQ  -256(BP), CX
  MOVQ  CX, 0(AX)
  MOVQ  -248(BP), AX
  MOVQ  -232(BP), CX
  MOVQ  CX, 8(AX)
  MOVQ  -248(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.text_concat(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -264(BP)
  MOVQ  $16, AX
  MOVQ  AX, -272(BP)
  MOVQ  -272(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.alloc(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -280(BP)
  MOVQ  $1, AX
  MOVQ  AX, -288(BP)
  MOVQ  -280(BP), AX
  MOVQ  -288(BP), CX
  MOVQ  CX, 0(AX)
  MOVQ  -280(BP), AX
  MOVQ  -264(BP), CX
  MOVQ  CX, 8(AX)
  MOVQ  -128(BP), AX
  MOVQ  AX, 0(SP)
  MOVQ  -280(BP), AX
  MOVQ  AX, 8(SP)
  CALL  rt.join(SB)
  MOVQ  16(SP), AX
  MOVQ  AX, -296(BP)
  MOVQ  -296(BP), AX
  MOVQ  AX, -128(BP)
  MOVQ  -136(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rc_sharing.show(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -304(BP)
  LEAQ  str.7(SB), AX
  MOVQ  AX, -312(BP)
  MOVQ  -128(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rc_sharing.show(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -320(BP)
  MOVQ  $32, AX
  MOVQ  AX, -328(BP)
  MOVQ  -328(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.alloc(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -336(BP)
  MOVQ  $3, AX
  MOVQ  AX, -344(BP)
  MOVQ  -336(BP), AX
  MOVQ  -344(BP), CX
  MOVQ  CX, 0(AX)
  MOVQ  -336(BP), AX
  MOVQ  -304(BP), CX
  MOVQ  CX, 8(AX)
  MOVQ  -336(BP), AX
  MOVQ  -312(BP), CX
  MOVQ  CX, 16(AX)
  MOVQ  -336(BP), AX
  MOVQ  -320(BP), CX
  MOVQ  CX, 24(AX)
  MOVQ  -336(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.text_concat(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -352(BP)
  MOVQ  -352(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.log(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -360(BP)
  MOVQ  -128(BP), AX
  MOVQ  AX, 0(SP)
  MOVQ  -128(BP), AX
  MOVQ  AX, 8(SP)
  CALL  rt.join(SB)
  MOVQ  16(SP), AX
  MOVQ  AX, -368(BP)
  MOVQ  -368(BP), AX
  MOVQ  AX, -128(BP)
  MOVQ  -128(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rc_sharing.show(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -376(BP)
  MOVQ  -376(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.log(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -384(BP)
  MOVQ  -128(BP), AX
  MOVQ  AX, -392(BP)
  MOVQ  -392(BP), AX
  MOVQ  AX, 0(SP)
  MOVQ  -392(BP), AX
  MOVQ  AX, 8(SP)
  CALL  rt.join(SB)
  MOVQ  16(SP), AX
  MOVQ  AX, -400(BP)
  MOVQ  -400(BP), AX
  MOVQ  AX, -128(BP)
  MOVQ  -392(BP), AX
  MOVQ  0(AX), AX
  MOVQ  AX, -408(BP)
  MOVQ  -408(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.int_to_text(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -416(BP)
  LEAQ  str.7(SB), AX
  MOVQ  AX, -424(BP)
  MOVQ  -128(BP), AX
  MOVQ  0(AX), AX
  MOVQ  AX, -432(BP)
  MOVQ  -432(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.int_to_text(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -440(BP)
  MOVQ  $32, AX
  MOVQ  AX, -448(BP)
  MOVQ  -448(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.alloc(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -456(BP)
  MOVQ  $3, AX
  MOVQ  AX, -464(BP)
  MOVQ  -456(BP), AX
  MOVQ  -464(BP), CX
  MOVQ  CX, 0(AX)
  MOVQ  -456(BP), AX
  MOVQ  -416(BP), CX
  MOVQ  CX, 8(AX)
  MOVQ  -456(BP), AX
  MOVQ  -424(BP), CX
  MOVQ  CX, 16(AX)
  MOVQ  -456(BP), AX
  MOVQ  -440(BP), CX
  MOVQ  CX, 24(AX)
  MOVQ  -456(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.text_concat(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -472(BP)
  MOVQ  -472(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.log(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -480(BP)
  MOVQ  -136(BP), AX
  MOVQ  AX, -488(BP)
  MOVQ  -488(BP), AX
  MOVQ  0(AX), AX
  MOVQ  AX, -496(BP)
  MOVQ  $0, AX
  MOVQ  AX, -504(BP)
  MOVQ  -504(BP), AX
  MOVQ  AX, -512(BP)
  JMP   L1
LABEL L1
  MOVQ  -512(BP), AX
  MOVQ  -496(BP), CX
  CMPQ  AX, CX
  SETLT AX
  MOVBQZX AX, AX
  MOVQ  AX, -520(BP)
  MOVQ  -520(BP), AX
  TESTQ AX, AX
  JNE   L2
  JMP   L3
LABEL L2
  MOVQ  $3, AX
  MOVQ  AX, -528(BP)
  MOVQ  -512(BP), AX
  MOVQ  -528(BP), CX
  SHLQ  CX, AX
  MOVQ  AX, -536(BP)
  MOVQ  -488(BP), AX
  MOVQ  -536(BP), CX
  ADDQ  CX, AX
  MOVQ  AX, -544(BP)
  MOVQ  -544(BP), AX
  MOVQ  8(AX), AX
  MOVQ  AX, -552(BP)
  MOVQ  $16, AX
  MOVQ  AX, -560(BP)
  MOVQ  -560(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.alloc(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -568(BP)
  MOVQ  $1, AX
  MOVQ  AX, -576(BP)
  MOVQ  -568(BP), AX
  MOVQ  -576(BP), CX
  MOVQ  CX, 0(AX)
  MOVQ  -568(BP), AX
  MOVQ  -552(BP), CX
  MOVQ  CX, 8(AX)
  MOVQ  -128(BP), AX
  MOVQ  AX, 0(SP)
  MOVQ  -568(BP), AX
  MOVQ  AX, 8(SP)
  CALL  rt.join(SB)
  MOVQ  16(SP), AX
  MOVQ  AX, -584(BP)
  MOVQ  -584(BP), AX
  MOVQ  AX, -128(BP)
  MOVQ  -128(BP), AX
  MOVQ  AX, -128(BP)
  MOVQ  $1, AX
  MOVQ  AX, -592(BP)
  MOVQ  -512(BP), AX
  MOVQ  -592(BP), CX
  ADDQ  CX, AX
  MOVQ  AX, -512(BP)
  JMP   L1
LABEL L3
  MOVQ  -136(BP), AX
  MOVQ  0(AX), AX
  MOVQ  AX, -600(BP)
  MOVQ  -600(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.int_to_text(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -608(BP)
  LEAQ  str.7(SB), AX
  MOVQ  AX, -616(BP)
  MOVQ  -128(BP), AX
  MOVQ  0(AX), AX
  MOVQ  AX, -624(BP)
  MOVQ  -624(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.int_to_text(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -632(BP)
  LEAQ  str.7(SB), AX
  MOVQ  AX, -640(BP)
  MOVQ  -128(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rc_sharing.first(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -648(BP)
  LEAQ  str.7(SB), AX
  MOVQ  AX, -656(BP)
  MOVQ  $8, AX
  MOVQ  AX, -664(BP)
  MOVQ  -664(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.alloc(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -672(BP)
  MOVQ  $0, AX
  MOVQ  AX, -680(BP)
  MOVQ  -672(BP), AX
  MOVQ  -680(BP), CX
  MOVQ  CX, 0(AX)
  MOVQ  -672(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rc_sharing.first(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -688(BP)
  MOVQ  $64, AX
  MOVQ  AX, -696(BP)
  MOVQ  -696(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.alloc(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -704(BP)
  MOVQ  $7, AX
  MOVQ  AX, -712(BP)
  MOVQ  -704(BP), AX
  MOVQ  -712(BP), CX
  MOVQ  CX, 0(AX)
  MOVQ  -704(BP), AX
  MOVQ  -608(BP), CX
  MOVQ  CX, 8(AX)
  MOVQ  -704(BP), AX
  MOVQ  -616(BP), CX
  MOVQ  CX, 16(AX)
  MOVQ  -704(BP), AX
  MOVQ  -632(BP), CX
  MOVQ  CX, 24(AX)
  MOVQ  -704(BP), AX
  MOVQ  -640(BP), CX
  MOVQ  CX, 32(AX)
  MOVQ  -704(BP), AX
  MOVQ  -648(BP), CX
  MOVQ  CX, 40(AX)
  MOVQ  -704(BP), AX
  MOVQ  -656(BP), CX
  MOVQ  CX, 48(AX)
  MOVQ  -704(BP), AX
  MOVQ  -688(BP), CX
  MOVQ  CX, 56(AX)
  MOVQ  -704(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.text_concat(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -720(BP)
  MOVQ  -720(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.log(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -728(BP)
  MOVQ  $1, AX
  MOVQ  AX, -736(BP)
  MOVQ  $2, AX
  MOVQ  AX, -744(BP)
  MOVQ  $3, AX
  MOVQ  AX, -752(BP)
  MOVQ  $32, AX
  MOVQ  AX, -760(BP)
  MOVQ  -760(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.alloc(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -768(BP)
  MOVQ  $3, AX
  MOVQ  AX, -776(BP)
  MOVQ  -768(BP), AX
  MOVQ  -776(BP), CX
  MOVQ  CX, 0(AX)
  MOVQ  -768(BP), AX
  MOVQ  -736(BP), CX
  MOVQ  CX, 8(AX)
  MOVQ  -768(BP), AX
  MOVQ  -744(BP), CX
  MOVQ  CX, 16(AX)
  MOVQ  -768(BP), AX
  MOVQ  -752(BP), CX
  MOVQ  CX, 24(AX)
  MOVQ  -768(BP), AX
  MOVQ  AX, -784(BP)
  MOVQ  $0, AX
  MOVQ  AX, -792(BP)
  MOVQ  $3, AX
  MOVQ  AX, -800(BP)
  MOVQ  -800(BP), AX
  MOVQ  AX, -808(BP)
  MOVQ  -792(BP), AX
  MOVQ  AX, -816(BP)
  JMP   L4
LABEL L4
  MOVQ  -816(BP), AX
  MOVQ  -808(BP), CX
  CMPQ  AX, CX
  SETLT AX
  MOVBQZX AX, AX
  MOVQ  AX, -824(BP)
  MOVQ  -824(BP), AX
  TESTQ AX, AX
  JNE   L5
  JMP   L6
LABEL L5
  MOVQ  -816(BP), AX
  MOVQ  AX, -832(BP)
  MOVQ  $1, AX
  MOVQ  AX, -840(BP)
  MOVQ  $2, AX
  MOVQ  AX, -848(BP)
  MOVQ  $3, AX
  MOVQ  AX, -856(BP)
  MOVQ  $32, AX
  MOVQ  AX, -864(BP)
  MOVQ  -864(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.alloc(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -872(BP)
  MOVQ  $3, AX
  MOVQ  AX, -880(BP)
  MOVQ  -872(BP), AX
  MOVQ  -880(BP), CX
  MOVQ  CX, 0(AX)
  MOVQ  -872(BP), AX
  MOVQ  -840(BP), CX
  MOVQ  CX, 8(AX)
  MOVQ  -872(BP), AX
  MOVQ  -848(BP), CX
  MOVQ  CX, 16(AX)
  MOVQ  -872(BP), AX
  MOVQ  -856(BP), CX
  MOVQ  CX, 24(AX)
  MOVQ  $16, AX
  MOVQ  AX, -888(BP)
  MOVQ  -888(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.alloc(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -896(BP)
  MOVQ  $1, AX
  MOVQ  AX, -904(BP)
  MOVQ  -896(BP), AX
  MOVQ  -904(BP), CX
  MOVQ  CX, 0(AX)
  MOVQ  -896(BP), AX
  MOVQ  -832(BP), CX
  MOVQ  CX, 8(AX)
  MOVQ  -872(BP), AX
  MOVQ  AX, 0(SP)
  MOVQ  -896(BP), AX
  MOVQ  AX, 8(SP)
  CALL  rt.join(SB)
  MOVQ  16(SP), AX
  MOVQ  AX, -912(BP)
  MOVQ  -912(BP), AX
  MOVQ  AX, -920(BP)
  MOVQ  -784(BP), AX
  MOVQ  AX, 0(SP)
  MOVQ  -920(BP), AX
  MOVQ  AX, 8(SP)
  CALL  rt.join(SB)
  MOVQ  16(SP), AX
  MOVQ  AX, -928(BP)
  MOVQ  -928(BP), AX
  MOVQ  AX, -784(BP)
  MOVQ  $1, AX
  MOVQ  AX, -936(BP)
  MOVQ  -816(BP), AX
  MOVQ  -936(BP), CX
  ADDQ  CX, AX
  MOVQ  AX, -816(BP)
  JMP   L4
LABEL L6
  MOVQ  -784(BP), AX
  MOVQ  0(AX), AX
  MOVQ  AX, -944(BP)
  MOVQ  -944(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.int_to_text(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -952(BP)
  MOVQ  $16, AX
  MOVQ  AX, -960(BP)
  MOVQ  -960(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.alloc(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -968(BP)
  MOVQ  $1, AX
  MOVQ  AX, -976(BP)
  MOVQ  -968(BP), AX
  MOVQ  -976(BP), CX
  MOVQ  CX, 0(AX)
  MOVQ  -968(BP), AX
  MOVQ  -952(BP), CX
  MOVQ  CX, 8(AX)
  MOVQ  -968(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.text_concat(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -984(BP)
  MOVQ  -984(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.log(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -992(BP)
  MOVQ  $8, AX
  MOVQ  AX, -1000(BP)
  MOVQ  -1000(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.alloc(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -1008(BP)
  MOVQ  $0, AX
  MOVQ  AX, -1016(BP)
  MOVQ  -1008(BP), AX
  MOVQ  -1016(BP), CX
  MOVQ  CX, 0(AX)
  MOVQ  -1008(BP), AX
  MOVQ  AX, -1024(BP)
  MOVQ  $0, AX
  MOVQ  AX, -1032(BP)
  MOVQ  $1500, AX
  MOVQ  AX, -1040(BP)
  MOVQ  -1040(BP), AX
  MOVQ  AX, -1048(BP)
  MOVQ  -1032(BP), AX
  MOVQ  AX, -1056(BP)
  JMP   L7
LABEL L7
  MOVQ  -1056(BP), AX
  MOVQ  -1048(BP), CX
  CMPQ  AX, CX
  SETLT AX
  MOVBQZX AX, AX
  MOVQ  AX, -1064(BP)
  MOVQ  -1064(BP), AX
  TESTQ AX, AX
  JNE   L8
  JMP   L9
LABEL L8
  MOVQ  -1056(BP), AX
  MOVQ  AX, -1072(BP)
  MOVQ  $16, AX
  MOVQ  AX, -1080(BP)
  MOVQ  -1080(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.alloc(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -1088(BP)
  MOVQ  $1, AX
  MOVQ  AX, -1096(BP)
  MOVQ  -1088(BP), AX
  MOVQ  -1096(BP), CX
  MOVQ  CX, 0(AX)
  MOVQ  -1088(BP), AX
  MOVQ  -1072(BP), CX
  MOVQ  CX, 8(AX)
  MOVQ  -1024(BP), AX
  MOVQ  AX, 0(SP)
  MOVQ  -1088(BP), AX
  MOVQ  AX, 8(SP)
  CALL  rt.join(SB)
  MOVQ  16(SP), AX
  MOVQ  AX, -1104(BP)
  MOVQ  -1104(BP), AX
  MOVQ  AX, -1024(BP)
  MOVQ  $1, AX
  MOVQ  AX, -1112(BP)
  MOVQ  -1056(BP), AX
  MOVQ  -1112(BP), CX
  ADDQ  CX, AX
  MOVQ  AX, -1056(BP)
  JMP   L7
LABEL L9
  MOVQ  -1024(BP), AX
  MOVQ  AX, 0(SP)
  MOVQ  -1024(BP), AX
  MOVQ  AX, 8(SP)
  CALL  rt.join(SB)
  MOVQ  16(SP), AX
  MOVQ  AX, -1120(BP)
  MOVQ  -1120(BP), AX
  MOVQ  AX, -1024(BP)
  MOVQ  $4, AX
  MOVQ  AX, -1128(BP)
  MOVQ  $16, AX
  MOVQ  AX, -1136(BP)
  MOVQ  -1136(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.alloc(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -1144(BP)
  MOVQ  $1, AX
  MOVQ  AX, -1152(BP)
  MOVQ  -1144(BP), AX
  MOVQ  -1152(BP), CX
  MOVQ  CX, 0(AX)
  MOVQ  -1144(BP), AX
  MOVQ  -1128(BP), CX
  MOVQ  CX, 8(AX)
  MOVQ  -1024(BP), AX
  MOVQ  AX, 0(SP)
  MOVQ  -1144(BP), AX
  MOVQ  AX, 8(SP)
  CALL  rt.join(SB)
  MOVQ  16(SP), AX
  MOVQ  AX, -1160(BP)
  MOVQ  -1160(BP), AX
  MOVQ  AX, -1024(BP)
  MOVQ  $0, AX
  MOVQ  AX, -1168(BP)
  MOVQ  -1168(BP), AX
  MOVQ  AX, -1176(BP)
  MOVQ  -1024(BP), AX
  MOVQ  AX, -1184(BP)
  MOVQ  -1184(BP), AX
  MOVQ  0(AX), AX
  MOVQ  AX, -1192(BP)
  MOVQ  $0, AX
  MOVQ  AX, -1200(BP)
  MOVQ  -1200(BP), AX
  MOVQ  AX, -1208(BP)
  JMP   L10
LABEL L10
  MOVQ  -1208(BP), AX
  MOVQ  -1192(BP), CX
  CMPQ  AX, CX
  SETLT AX
  MOVBQZX AX, AX
  MOVQ  AX, -1216(BP)
  MOVQ  -1216(BP), AX
  TESTQ AX, AX
  JNE   L11
  JMP   L12
LABEL L11
  MOVQ  $3, AX
  MOVQ  AX, -1224(BP)
  MOVQ  -1208(BP), AX
  MOVQ  -1224(BP), CX
  SHLQ  CX, AX
  MOVQ  AX, -1232(BP)
  MOVQ  -1184(BP), AX
  MOVQ  -1232(BP), CX
  ADDQ  CX, AX
  MOVQ  AX, -1240(BP)
  MOVQ  -1240(BP), AX
  MOVQ  8(AX), AX
  MOVQ  AX, -1248(BP)
  MOVQ  -1176(BP), AX
  MOVQ  -1248(BP), CX
  ADDQ  CX, AX
  JOS   L39
  MOVQ  AX, -1256(BP)
  MOVQ  -1256(BP), AX
  MOVQ  AX, -1176(BP)
  MOVQ  $1, AX
  MOVQ  AX, -1264(BP)
  MOVQ  -1208(BP), AX
  MOVQ  -1264(BP), CX
  ADDQ  CX, AX
  MOVQ  AX, -1208(BP)
  JMP   L10
LABEL L12
  MOVQ  -1024(BP), AX
  MOVQ  0(AX), AX
  MOVQ  AX, -1272(BP)
  MOVQ  -1272(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.int_to_text(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -1280(BP)
  LEAQ  str.7(SB), AX
  MOVQ  AX, -1288(BP)
  MOVQ  -1176(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.int_to_text(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -1296(BP)
  MOVQ  $32, AX
  MOVQ  AX, -1304(BP)
  MOVQ  -1304(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.alloc(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -1312(BP)
  MOVQ  $3, AX
  MOVQ  AX, -1320(BP)
  MOVQ  -1312(BP), AX
  MOVQ  -1320(BP), CX
  MOVQ  CX, 0(AX)
  MOVQ  -1312(BP), AX
  MOVQ  -1280(BP), CX
  MOVQ  CX, 8(AX)
  MOVQ  -1312(BP), AX
  MOVQ  -1288(BP), CX
  MOVQ  CX, 16(AX)
  MOVQ  -1312(BP), AX
  MOVQ  -1296(BP), CX
  MOVQ  CX, 24(AX)
  MOVQ  -1312(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.text_concat(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -1328(BP)
  MOVQ  -1328(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.log(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -1336(BP)
  MOVQ  -784(BP), AX
  MOVQ  0(AX), AX
  MOVQ  AX, -1344(BP)
  MOVQ  -1344(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.int_to_text(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -1352(BP)
  MOVQ  $16, AX
  MOVQ  AX, -1360(BP)
  MOVQ  -1360(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.alloc(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -1368(BP)
  MOVQ  $1, AX
  MOVQ  AX, -1376(BP)
  MOVQ  -1368(BP), AX
  MOVQ  -1376(BP), CX
  MOVQ  CX, 0(AX)
  MOVQ  -1368(BP), AX
  MOVQ  -1352(BP), CX
  MOVQ  CX, 8(AX)
  MOVQ  -1368(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.text_concat(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -1384(BP)
  MOVQ  -1384(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rc_sharing.twice(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -1392(BP)
  MOVQ  -1392(BP), AX
  MOVQ  AX, -1400(BP)
  MOVQ  $1, AX
  MOVQ  AX, -1408(BP)
  MOVQ  -1408(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.int_to_text(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -1416(BP)
  MOVQ  $16, AX
  MOVQ  AX, -1424(BP)
  MOVQ  -1424(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.alloc(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -1432(BP)
  MOVQ  $1, AX
  MOVQ  AX, -1440(BP)
  MOVQ  -1432(BP), AX
  MOVQ  -1440(BP), CX
  MOVQ  CX, 0(AX)
  MOVQ  -1432(BP), AX
  MOVQ  -1416(BP), CX
  MOVQ  CX, 8(AX)
  MOVQ  -1432(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.text_concat(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -1448(BP)
  MOVQ  $16, AX
  MOVQ  AX, -1456(BP)
  MOVQ  -1456(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.alloc(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -1464(BP)
  MOVQ  -1464(BP), AX
  MOVQ  -1448(BP), CX
  MOVQ  CX, 0(AX)
  MOVQ  -1464(BP), AX
  MOVQ  -1400(BP), CX
  MOVQ  CX, 8(AX)
  MOVQ  $2, AX
  MOVQ  AX, -1472(BP)
  MOVQ  -1472(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.int_to_text(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -1480(BP)
  MOVQ  $16, AX
  MOVQ  AX, -1488(BP)
  MOVQ  -1488(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.alloc(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -1496(BP)
  MOVQ  $1, AX
  MOVQ  AX, -1504(BP)
  MOVQ  -1496(BP), AX
  MOVQ  -1504(BP), CX
  MOVQ  CX, 0(AX)
  MOVQ  -1496(BP), AX
  MOVQ  -1480(BP), CX
  MOVQ  CX, 8(AX)
  MOVQ  -1496(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.text_concat(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -1512(BP)
  MOVQ  -1400(BP), AX
  MOVQ  AX, 0(SP)
  MOVQ  -1400(BP), AX
  MOVQ  AX, 8(SP)
  CALL  rt.join(SB)
  MOVQ  16(SP), AX
  MOVQ  AX, -1520(BP)
  MOVQ  $16, AX
  MOVQ  AX, -1528(BP)
  MOVQ  -1528(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.alloc(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -1536(BP)
  MOVQ  -1536(BP), AX
  MOVQ  -1512(BP), CX
  MOVQ  CX, 0(AX)
  MOVQ  -1536(BP), AX
  MOVQ  -1520(BP), CX
  MOVQ  CX, 8(AX)
  MOVQ  $24, AX
  MOVQ  AX, -1544(BP)
  MOVQ  -1544(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.alloc(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -1552(BP)
  MOVQ  $2, AX
  MOVQ  AX, -1560(BP)
  MOVQ  -1552(BP), AX
  MOVQ  -1560(BP), CX
  MOVQ  CX, 0(AX)
  MOVQ  -1552(BP), AX
  MOVQ  -1464(BP), CX
  MOVQ  CX, 8(AX)
  MOVQ  -1552(BP), AX
  MOVQ  -1536(BP), CX
  MOVQ  CX, 16(AX)
  MOVQ  -1552(BP), AX
  MOVQ  AX, -1568(BP)
  MOVQ  -1568(BP), AX
  MOVQ  AX, -1576(BP)
  MOVQ  -1576(BP), AX
  MOVQ  0(AX), AX
  MOVQ  AX, -1584(BP)
  MOVQ  $0, AX
  MOVQ  AX, -1592(BP)
  MOVQ  -1592(BP), AX
  MOVQ  AX, -1600(BP)
  JMP   L13
LABEL L13
  MOVQ  -1600(BP), AX
  MOVQ  -1584(BP), CX
  CMPQ  AX, CX
  SETLT AX
  MOVBQZX AX, AX
  MOVQ  AX, -1608(BP)
  MOVQ  -1608(BP), AX
  TESTQ AX, AX
  JNE   L14
  JMP   L15
LABEL L14
  MOVQ  $3, AX
  MOVQ  AX, -1616(BP)
  MOVQ  -1600(BP), AX
  MOVQ  -1616(BP), CX
  SHLQ  CX, AX
  MOVQ  AX, -1624(BP)
  MOVQ  -1576(BP), AX
  MOVQ  -1624(BP), CX
  ADDQ  CX, AX
  MOVQ  AX, -1632(BP)
  MOVQ  -1632(BP), AX
  MOVQ  8(AX), AX
  MOVQ  AX, -1640(BP)
  MOVQ  -1640(BP), AX
  MOVQ  0(AX), AX
  MOVQ  AX, -1648(BP)
  LEAQ  str.7(SB), AX
  MOVQ  AX, -1656(BP)
  MOVQ  -1640(BP), AX
  MOVQ  8(AX), AX
  MOVQ  AX, -1664(BP)
  MOVQ  -1664(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rc_sharing.show(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -1672(BP)
  MOVQ  $32, AX
  MOVQ  AX, -1680(BP)
  MOVQ  -1680(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.alloc(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -1688(BP)
  MOVQ  $3, AX
  MOVQ  AX, -1696(BP)
  MOVQ  -1688(BP), AX
  MOVQ  -1696(BP), CX
  MOVQ  CX, 0(AX)
  MOVQ  -1688(BP), AX
  MOVQ  -1648(BP), CX
  MOVQ  CX, 8(AX)
  MOVQ  -1688(BP), AX
  MOVQ  -1656(BP), CX
  MOVQ  CX, 16(AX)
  MOVQ  -1688(BP), AX
  MOVQ  -1672(BP), CX
  MOVQ  CX, 24(AX)
  MOVQ  -1688(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.text_concat(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -1704(BP)
  MOVQ  -1704(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.log(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -1712(BP)
  MOVQ  $1, AX
  MOVQ  AX, -1720(BP)
  MOVQ  -1600(BP), AX
  MOVQ  -1720(BP), CX
  ADDQ  CX, AX
  MOVQ  AX, -1600(BP)
  JMP   L13
LABEL L15
  MOVQ  $5, AX
  MOVQ  AX, -1728(BP)
  LEAQ  str.8(SB), AX
  MOVQ  AX, -1736(BP)
  MOVQ  -136(BP), AX
  MOVQ  AX, 0(SP)
  MOVQ  -1728(BP), AX
  MOVQ  AX, 8(SP)
  MOVQ  -1736(BP), AX
  MOVQ  AX, 16(SP)
  CALL  rc_sharing.grow(SB)
  MOVQ  24(SP), AX
  MOVQ  AX, -1744(BP)
  MOVQ  -1744(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rc_sharing.show(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -1752(BP)
  MOVQ  -1752(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.log(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -1760(BP)
  MOVQ  $6, AX
  MOVQ  AX, -1768(BP)
  MOVQ  $0, AX
  MOVQ  AX, -1776(BP)
  MOVQ  -136(BP), AX
  MOVQ  AX, 0(SP)
  MOVQ  -1768(BP), AX
  MOVQ  AX, 8(SP)
  MOVQ  -1776(BP), AX
  MOVQ  AX, 16(SP)
  CALL  rc_sharing.even(SB)
  MOVQ  24(SP), AX
  MOVQ  AX, -1784(BP)
  MOVQ  -1784(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.log(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -1792(BP)
  MOVQ  $7, AX
  MOVQ  AX, -1800(BP)
  MOVQ  $0, AX
  MOVQ  AX, -1808(BP)
  MOVQ  -136(BP), AX
  MOVQ  AX, 0(SP)
  MOVQ  -1800(BP), AX
  MOVQ  AX, 8(SP)
  MOVQ  -1808(BP), AX
  MOVQ  AX, 16(SP)
  CALL  rc_sharing.even(SB)
  MOVQ  24(SP), AX
  MOVQ  AX, -1816(BP)
  MOVQ  -1816(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.log(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -1824(BP)
  LEAQ  var.rc_sharing.Chain.End(SB), AX
  MOVQ  AX, -1832(BP)
  MOVQ  -1832(BP), AX
  MOVQ  AX, -1840(BP)
  MOVQ  $0, AX
  MOVQ  AX, -1848(BP)
  MOVQ  -1848(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.int_to_text(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -1856(BP)
  MOVQ  $16, AX
  MOVQ  AX, -1864(BP)
  MOVQ  -1864(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.alloc(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -1872(BP)
  MOVQ  $1, AX
  MOVQ  AX, -1880(BP)
  MOVQ  -1872(BP), AX
  MOVQ  -1880(BP), CX
  MOVQ  CX, 0(AX)
  MOVQ  -1872(BP), AX
  MOVQ  -1856(BP), CX
  MOVQ  CX, 8(AX)
  MOVQ  -1872(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.text_concat(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -1888(BP)
  MOVQ  $0, AX
  MOVQ  AX, -1896(BP)
  MOVQ  $16, AX
  MOVQ  AX, -1904(BP)
  MOVQ  -1904(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.alloc(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -1912(BP)
  MOVQ  -1912(BP), AX
  MOVQ  -1896(BP), CX
  MOVQ  CX, 0(AX)
  MOVQ  -1912(BP), AX
  MOVQ  -1888(BP), CX
  MOVQ  CX, 8(AX)
  MOVQ  -1912(BP), AX
  MOVQ  AX, -1920(BP)
  MOVQ  $0, AX
  MOVQ  AX, -1928(BP)
  MOVQ  $50, AX
  MOVQ  AX, -1936(BP)
  MOVQ  -1936(BP), AX
  MOVQ  AX, -1944(BP)
  MOVQ  -1928(BP), AX
  MOVQ  AX, -1952(BP)
  JMP   L16
LABEL L16
  MOVQ  -1952(BP), AX
  MOVQ  -1944(BP), CX
  CMPQ  AX, CX
  SETLT AX
  MOVBQZX AX, AX
  MOVQ  AX, -1960(BP)
  MOVQ  -1960(BP), AX
  TESTQ AX, AX
  JNE   L17
  JMP   L18
LABEL L17
  MOVQ  -1952(BP), AX
  MOVQ  AX, -1968(BP)
  MOVQ  -1968(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.int_to_text(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -1976(BP)
  MOVQ  $16, AX
  MOVQ  AX, -1984(BP)
  MOVQ  -1984(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.alloc(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -1992(BP)
  MOVQ  $1, AX
  MOVQ  AX, -2000(BP)
  MOVQ  -1992(BP), AX
  MOVQ  -2000(BP), CX
  MOVQ  CX, 0(AX)
  MOVQ  -1992(BP), AX
  MOVQ  -1976(BP), CX
  MOVQ  CX, 8(AX)
  MOVQ  -1992(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.text_concat(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -2008(BP)
  MOVQ  $16, AX
  MOVQ  AX, -2016(BP)
  MOVQ  -2016(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.alloc(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -2024(BP)
  MOVQ  -2024(BP), AX
  MOVQ  -2008(BP), CX
  MOVQ  CX, 0(AX)
  MOVQ  -2024(BP), AX
  MOVQ  -1840(BP), CX
  MOVQ  CX, 8(AX)
  MOVQ  $0, AX
  MOVQ  AX, -2032(BP)
  MOVQ  $16, AX
  MOVQ  AX, -2040(BP)
  MOVQ  -2040(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.alloc(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -2048(BP)
  MOVQ  -2048(BP), AX
  MOVQ  -2032(BP), CX
  MOVQ  CX, 0(AX)
  MOVQ  -2048(BP), AX
  MOVQ  -2024(BP), CX
  MOVQ  CX, 8(AX)
  MOVQ  -2048(BP), AX
  MOVQ  AX, -1840(BP)
  MOVQ  $6, AX
  MOVQ  AX, -2056(BP)
  MOVQ  -1968(BP), AX
  MOVQ  -2056(BP), CX
  CMPQ  AX, CX
  SETLT AX
  MOVBQZX AX, AX
  MOVQ  AX, -2064(BP)
  MOVQ  -2064(BP), AX
  TESTQ AX, AX
  JNE   L19
  JMP   L20
LABEL L18
  MOVQ  -1840(BP), AX
  MOVQ  AX, -2192(BP)
  MOVQ  $0, AX
  MOVQ  AX, -2200(BP)
  MOVQ  -2200(BP), AX
  MOVQ  AX, -2208(BP)
  LEAQ  str.5(SB), AX
  MOVQ  AX, -2216(BP)
  MOVQ  -2216(BP), AX
  MOVQ  AX, -2224(BP)
  JMP   L22
LABEL L19
  MOVQ  -1968(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.int_to_text(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -2072(BP)
  MOVQ  $16, AX
  MOVQ  AX, -2080(BP)
  MOVQ  -2080(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.alloc(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -2088(BP)
  MOVQ  $1, AX
  MOVQ  AX, -2096(BP)
  MOVQ  -2088(BP), AX
  MOVQ  -2096(BP), CX
  MOVQ  CX, 0(AX)
  MOVQ  -2088(BP), AX
  MOVQ  -2072(BP), CX
  MOVQ  CX, 8(AX)
  MOVQ  -2088(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.text_concat(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -2104(BP)
  MOVQ  $0, AX
  MOVQ  AX, -2112(BP)
  MOVQ  $16, AX
  MOVQ  AX, -2120(BP)
  MOVQ  -2120(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.alloc(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -2128(BP)
  MOVQ  -2128(BP), AX
  MOVQ  -2112(BP), CX
  MOVQ  CX, 0(AX)
  MOVQ  -2128(BP), AX
  MOVQ  -2104(BP), CX
  MOVQ  CX, 8(AX)
  MOVQ  $32, AX
  MOVQ  AX, -2136(BP)
  MOVQ  -2136(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.alloc(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -2144(BP)
  MOVQ  $3, AX
  MOVQ  AX, -2152(BP)
  MOVQ  -2144(BP), AX
  MOVQ  -2152(BP), CX
  MOVQ  CX, 0(AX)
  MOVQ  -2144(BP), AX
  MOVQ  -1920(BP), CX
  MOVQ  CX, 8(AX)
  MOVQ  -2144(BP), AX
  MOVQ  -2128(BP), CX
  MOVQ  CX, 16(AX)
  MOVQ  -2144(BP), AX
  MOVQ  -1920(BP), CX
  MOVQ  CX, 24(AX)
  MOVQ  $1, AX
  MOVQ  AX, -2160(BP)
  MOVQ  $16, AX
  MOVQ  AX, -2168(BP)
  MOVQ  -2168(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.alloc(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -2176(BP)
  MOVQ  -2176(BP), AX
  MOVQ  -2160(BP), CX
  MOVQ  CX, 0(AX)
  MOVQ  -2176(BP), AX
  MOVQ  -2144(BP), CX
  MOVQ  CX, 8(AX)
  MOVQ  -2176(BP), AX
  MOVQ  AX, -1920(BP)
  JMP   L21
LABEL L20
  JMP   L21
LABEL L21
  MOVQ  $1, AX
  MOVQ  AX, -2184(BP)
  MOVQ  -1952(BP), AX
  MOVQ  -2184(BP), CX
  ADDQ  CX, AX
  MOVQ  AX, -1952(BP)
  JMP   L16
LABEL L22
  MOVQ  -1840(BP), AX
  MOVQ  0(AX), AX
  MOVQ  AX, -2232(BP)
  MOVQ  $0, AX
  MOVQ  AX, -2240(BP)
  MOVQ  -2232(BP), AX
  MOVQ  -2240(BP), CX
  CMPQ  AX, CX
  SETEQ AX
  MOVBQZX AX, AX
  MOVQ  AX, -2248(BP)
  MOVQ  -2248(BP), AX
  TESTQ AX, AX
  JNE   L23
  JMP   L24
LABEL L23
  MOVQ  -1840(BP), AX
  MOVQ  8(AX), AX
  MOVQ  AX, -2256(BP)
  MOVQ  -2256(BP), AX
  MOVQ  AX, -2264(BP)
  MOVQ  $1, AX
  MOVQ  AX, -2272(BP)
  MOVQ  -2208(BP), AX
  MOVQ  -2272(BP), CX
  ADDQ  CX, AX
  JOS   L40
  MOVQ  AX, -2280(BP)
  MOVQ  -2280(BP), AX
  MOVQ  AX, -2208(BP)
  MOVQ  -2264(BP), AX
  MOVQ  0(AX), AX
  MOVQ  AX, -2288(BP)
  MOVQ  -2288(BP), AX
  MOVQ  AX, -2224(BP)
  MOVQ  -2264(BP), AX
  MOVQ  8(AX), AX
  MOVQ  AX, -2296(BP)
  MOVQ  -2296(BP), AX
  MOVQ  AX, -1840(BP)
  JMP   L22
LABEL L24
  MOVQ  -2192(BP), AX
  MOVQ  0(AX), AX
  MOVQ  AX, -2312(BP)
  MOVQ  $0, AX
  MOVQ  AX, -2320(BP)
  MOVQ  -2312(BP), AX
  MOVQ  -2320(BP), CX
  CMPQ  AX, CX
  SETEQ AX
  MOVBQZX AX, AX
  MOVQ  AX, -2328(BP)
  MOVQ  -2328(BP), AX
  TESTQ AX, AX
  JNE   L27
  JMP   L26
LABEL L25
  LEAQ  var.rc_sharing.Mark.Seen(SB), AX
  MOVQ  AX, -2488(BP)
  MOVQ  $16, AX
  MOVQ  AX, -2496(BP)
  MOVQ  -2496(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.alloc(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -2504(BP)
  MOVQ  $1, AX
  MOVQ  AX, -2512(BP)
  MOVQ  -2504(BP), AX
  MOVQ  -2512(BP), CX
  MOVQ  CX, 0(AX)
  MOVQ  -2504(BP), AX
  MOVQ  -2488(BP), CX
  MOVQ  CX, 8(AX)
  MOVQ  -2504(BP), AX
  MOVQ  AX, -2520(BP)
  LEAQ  var.rc_sharing.Mark.Unseen(SB), AX
  MOVQ  AX, -2528(BP)
  MOVQ  $16, AX
  MOVQ  AX, -2536(BP)
  MOVQ  -2536(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.alloc(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -2544(BP)
  MOVQ  $1, AX
  MOVQ  AX, -2552(BP)
  MOVQ  -2544(BP), AX
  MOVQ  -2552(BP), CX
  MOVQ  CX, 0(AX)
  MOVQ  -2544(BP), AX
  MOVQ  -2528(BP), CX
  MOVQ  CX, 8(AX)
  MOVQ  -2520(BP), AX
  MOVQ  AX, 0(SP)
  MOVQ  -2544(BP), AX
  MOVQ  AX, 8(SP)
  CALL  rt.join(SB)
  MOVQ  16(SP), AX
  MOVQ  AX, -2560(BP)
  MOVQ  -2560(BP), AX
  MOVQ  AX, -2520(BP)
  MOVQ  -2520(BP), AX
  MOVQ  AX, -2568(BP)
  MOVQ  -2568(BP), AX
  MOVQ  0(AX), AX
  MOVQ  AX, -2576(BP)
  MOVQ  $0, AX
  MOVQ  AX, -2584(BP)
  MOVQ  -2584(BP), AX
  MOVQ  AX, -2592(BP)
  JMP   L30
LABEL L26
  MOVQ  -2192(BP), AX
  MOVQ  0(AX), AX
  MOVQ  AX, -2448(BP)
  MOVQ  $1, AX
  MOVQ  AX, -2456(BP)
  MOVQ  -2448(BP), AX
  MOVQ  -2456(BP), CX
  CMPQ  AX, CX
  SETEQ AX
  MOVBQZX AX, AX
  MOVQ  AX, -2464(BP)
  MOVQ  -2464(BP), AX
  TESTQ AX, AX
  JNE   L29
  JMP   L28
LABEL L27
  MOVQ  -2192(BP), AX
  MOVQ  8(AX), AX
  MOVQ  AX, -2336(BP)
  MOVQ  -2336(BP), AX
  MOVQ  AX, -2344(BP)
  MOVQ  -2344(BP), AX
  MOVQ  0(AX), AX
  MOVQ  AX, -2352(BP)
  LEAQ  str.7(SB), AX
  MOVQ  AX, -2360(BP)
  MOVQ  -2208(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.int_to_text(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -2368(BP)
  LEAQ  str.7(SB), AX
  MOVQ  AX, -2376(BP)
  LEAQ  str.7(SB), AX
  MOVQ  AX, -2384(BP)
  MOVQ  -1920(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rc_sharing.leaves(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -2392(BP)
  MOVQ  -2392(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.int_to_text(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -2400(BP)
  MOVQ  $64, AX
  MOVQ  AX, -2408(BP)
  MOVQ  -2408(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.alloc(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -2416(BP)
  MOVQ  $7, AX
  MOVQ  AX, -2424(BP)
  MOVQ  -2416(BP), AX
  MOVQ  -2424(BP), CX
  MOVQ  CX, 0(AX)
  MOVQ  -2416(BP), AX
  MOVQ  -2352(BP), CX
  MOVQ  CX, 8(AX)
  MOVQ  -2416(BP), AX
  MOVQ  -2360(BP), CX
  MOVQ  CX, 16(AX)
  MOVQ  -2416(BP), AX
  MOVQ  -2368(BP), CX
  MOVQ  CX, 24(AX)
  MOVQ  -2416(BP), AX
  MOVQ  -2376(BP), CX
  MOVQ  CX, 32(AX)
  MOVQ  -2416(BP), AX
  MOVQ  -2224(BP), CX
  MOVQ  CX, 40(AX)
  MOVQ  -2416(BP), AX
  MOVQ  -2384(BP), CX
  MOVQ  CX, 48(AX)
  MOVQ  -2416(BP), AX
  MOVQ  -2400(BP), CX
  MOVQ  CX, 56(AX)
  MOVQ  -2416(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.text_concat(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -2432(BP)
  MOVQ  -2432(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.log(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -2440(BP)
  MOVQ  -2440(BP), AX
  MOVQ  AX, -2304(BP)
  JMP   L25
LABEL L28
  LEAQ  site.16(SB), AX
  JMP   rt.fault(SB)
LABEL L29
  LEAQ  str.9(SB), AX
  MOVQ  AX, -2472(BP)
  MOVQ  -2472(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.log(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -2480(BP)
  MOVQ  -2480(BP), AX
  MOVQ  AX, -2304(BP)
  JMP   L25
LABEL L30
  MOVQ  -2592(BP), AX
  MOVQ  -2576(BP), CX
  CMPQ  AX, CX
  SETLT AX
  MOVBQZX AX, AX
  MOVQ  AX, -2600(BP)
  MOVQ  -2600(BP), AX
  TESTQ AX, AX
  JNE   L31
  JMP   L32
LABEL L31
  MOVQ  $3, AX
  MOVQ  AX, -2608(BP)
  MOVQ  -2592(BP), AX
  MOVQ  -2608(BP), CX
  SHLQ  CX, AX
  MOVQ  AX, -2616(BP)
  MOVQ  -2568(BP), AX
  MOVQ  -2616(BP), CX
  ADDQ  CX, AX
  MOVQ  AX, -2624(BP)
  MOVQ  -2624(BP), AX
  MOVQ  8(AX), AX
  MOVQ  AX, -2632(BP)
  MOVQ  -2632(BP), AX
  MOVQ  0(AX), AX
  MOVQ  AX, -2648(BP)
  MOVQ  $0, AX
  MOVQ  AX, -2656(BP)
  MOVQ  -2648(BP), AX
  MOVQ  -2656(BP), CX
  CMPQ  AX, CX
  SETEQ AX
  MOVBQZX AX, AX
  MOVQ  AX, -2664(BP)
  MOVQ  -2664(BP), AX
  TESTQ AX, AX
  JNE   L35
  JMP   L34
LABEL L32
  MOVQ  $0, AX
  MOVQ  AX, -2736(BP)
  MOVQ  -2736(BP), AX
  MOVQ  AX, 16(BP)
  MOVQ  BP, SP
  POPQ  BP
  RET
LABEL L33
  MOVQ  $1, AX
  MOVQ  AX, -2728(BP)
  MOVQ  -2592(BP), AX
  MOVQ  -2728(BP), CX
  ADDQ  CX, AX
  MOVQ  AX, -2592(BP)
  JMP   L30
LABEL L34
  MOVQ  -2632(BP), AX
  MOVQ  0(AX), AX
  MOVQ  AX, -2688(BP)
  MOVQ  $1, AX
  MOVQ  AX, -2696(BP)
  MOVQ  -2688(BP), AX
  MOVQ  -2696(BP), CX
  CMPQ  AX, CX
  SETEQ AX
  MOVBQZX AX, AX
  MOVQ  AX, -2704(BP)
  MOVQ  -2704(BP), AX
  TESTQ AX, AX
  JNE   L37
  JMP   L36
LABEL L35
  LEAQ  str.10(SB), AX
  MOVQ  AX, -2672(BP)
  MOVQ  -2672(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.log(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -2680(BP)
  MOVQ  -2680(BP), AX
  MOVQ  AX, -2640(BP)
  JMP   L33
LABEL L36
  LEAQ  site.17(SB), AX
  JMP   rt.fault(SB)
LABEL L37
  LEAQ  str.11(SB), AX
  MOVQ  AX, -2712(BP)
  MOVQ  -2712(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.log(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -2720(BP)
  MOVQ  -2720(BP), AX
  MOVQ  AX, -2640(BP)
  JMP   L33
LABEL L38
  LEAQ  site.13(SB), AX
  JMP   rt.fault(SB)
LABEL L39
  LEAQ  site.14(SB), AX
  JMP   rt.fault(SB)
LABEL L40
  LEAQ  site.15(SB), AX
  JMP   rt.fault(SB)

TEXT int_ranges.mean(SB)
  LEAQ  -64(SP), R11
  CMPQ  R11, rt.stack_limit(SB)
  JCS   L1
  PUSHQ BP
  MOVQ  SP, BP
  SUBQ  $48, SP
  MOVQ  16(BP), AX
  MOVQ  24(BP), CX
  ADDQ  CX, AX
  MOVQ  AX, -8(BP)
  MOVQ  -8(BP), AX
  MOVQ  AX, -16(BP)
  MOVQ  $2, AX
  MOVQ  AX, -24(BP)
  MOVQ  -16(BP), AX
  MOVQ  -24(BP), CX
  TESTQ CX, CX
  JEQ   L2
  CMPQ  CX, $-1
  JNE   L4
  MOVQ  $-9223372036854775808, DX
  CMPQ  AX, DX
  JEQ   L3
LABEL L4
  CQO
  IDIVQ CX
  MOVQ  AX, -32(BP)
  MOVQ  -32(BP), AX
  MOVQ  AX, 32(BP)
  MOVQ  BP, SP
  POPQ  BP
  RET
LABEL L1
  LEAQ  site.0(SB), AX
  JMP   rt.fault(SB)
LABEL L2
  LEAQ  site.1(SB), AX
  JMP   rt.fault(SB)
LABEL L3
  LEAQ  site.1.1(SB), AX
  JMP   rt.fault(SB)

TEXT int_ranges.left(SB)
  LEAQ  -48(SP), R11
  CMPQ  R11, rt.stack_limit(SB)
  JCS   L1
  PUSHQ BP
  MOVQ  SP, BP
  SUBQ  $32, SP
  MOVQ  $100, AX
  MOVQ  AX, -8(BP)
  MOVQ  -8(BP), AX
  MOVQ  AX, -16(BP)
  MOVQ  -16(BP), AX
  MOVQ  16(BP), CX
  SUBQ  CX, AX
  MOVQ  AX, -24(BP)
  MOVQ  -24(BP), AX
  MOVQ  AX, 24(BP)
  MOVQ  BP, SP
  POPQ  BP
  RET
LABEL L1
  LEAQ  site.2(SB), AX
  JMP   rt.fault(SB)

TEXT int_ranges.wide(SB)
  LEAQ  -64(SP), R11
  CMPQ  R11, rt.stack_limit(SB)
  JCS   L1
  PUSHQ BP
  MOVQ  SP, BP
  SUBQ  $48, SP
  MOVQ  $1, AX
  MOVQ  AX, -8(BP)
  MOVQ  16(BP), AX
  MOVQ  -8(BP), CX
  ADDQ  CX, AX
  MOVQ  AX, -16(BP)
  MOVQ  -16(BP), AX
  MOVQ  AX, -24(BP)
  MOVQ  -24(BP), AX
  MOVQ  -24(BP), CX
  ADDQ  CX, AX
  JOS   L2
  MOVQ  AX, -32(BP)
  MOVQ  -32(BP), AX
  MOVQ  AX, 24(BP)
  MOVQ  BP, SP
  POPQ  BP
  RET
LABEL L1
  LEAQ  site.3(SB), AX
  JMP   rt.fault(SB)
LABEL L2
  LEAQ  site.4(SB), AX
  JMP   rt.fault(SB)

TEXT int_ranges.spread(SB)
  LEAQ  -112(SP), R11
  CMPQ  R11, rt.stack_limit(SB)
  JCS   L4
  PUSHQ BP
  MOVQ  SP, BP
  SUBQ  $96, SP
  MOVQ  16(BP), AX
  MOVQ  24(BP), CX
  IMULQ CX, AX
  MOVQ  AX, -8(BP)
  MOVQ  -8(BP), AX
  MOVQ  AX, -16(BP)
  MOVQ  $100, AX
  MOVQ  AX, -24(BP)
  MOVQ  -16(BP), AX
  MOVQ  -24(BP), CX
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
  MOVQ  DX, -32(BP)
  MOVQ  -32(BP), AX
  MOVQ  AX, -40(BP)
  MOVQ  16(BP), AX
  NEGQ  AX
  JOS   L8
  MOVQ  AX, -48(BP)
  MOVQ  -40(BP), AX
  MOVQ  -48(BP), CX
  CMPQ  AX, CX
  SETGE AX
  MOVBQZX AX, AX
  MOVQ  AX, -64(BP)
  MOVQ  -64(BP), AX
  TESTQ AX, AX
  JNE   L1
  JMP   L2
LABEL L1
  MOVQ  -40(BP), AX
  MOVQ  AX, -56(BP)
  JMP   L3
LABEL L2
  MOVQ  -48(BP), AX
  MOVQ  AX, -56(BP)
  JMP   L3
LABEL L3
  MOVQ  -56(BP), AX
  MOVQ  AX, -72(BP)
  MOVQ  $2, AX
  MOVQ  AX, -80(BP)
  MOVQ  -72(BP), AX
  MOVQ  -80(BP), CX
  IMULQ CX, AX
  MOVQ  AX, -88(BP)
  MOVQ  -88(BP), AX
  MOVQ  AX, 32(BP)
  MOVQ  BP, SP
  POPQ  BP
  RET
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

TEXT int_ranges.main(SB)
  LEAQ  -688(SP), R11
  CMPQ  R11, rt.stack_limit(SB)
  JCS   L4
  PUSHQ BP
  MOVQ  SP, BP
  SUBQ  $672, SP
  LEAQ  str.0(SB), AX
  MOVQ  AX, -8(BP)
  MOVQ  $1, AX
  MOVQ  AX, -16(BP)
  MOVQ  $10, AX
  MOVQ  AX, -24(BP)
  MOVQ  -16(BP), AX
  MOVQ  AX, 0(SP)
  MOVQ  -24(BP), AX
  MOVQ  AX, 8(SP)
  CALL  int_ranges.mean(SB)
  MOVQ  16(SP), AX
  MOVQ  AX, -32(BP)
  MOVQ  -32(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.int_to_text(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -40(BP)
  LEAQ  str.1(SB), AX
  MOVQ  AX, -48(BP)
  MOVQ  $10, AX
  MOVQ  AX, -56(BP)
  MOVQ  $10, AX
  MOVQ  AX, -64(BP)
  MOVQ  -56(BP), AX
  MOVQ  AX, 0(SP)
  MOVQ  -64(BP), AX
  MOVQ  AX, 8(SP)
  CALL  int_ranges.mean(SB)
  MOVQ  16(SP), AX
  MOVQ  AX, -72(BP)
  MOVQ  -72(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.int_to_text(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -80(BP)
  MOVQ  $40, AX
  MOVQ  AX, -88(BP)
  MOVQ  -88(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.alloc(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -96(BP)
  MOVQ  $4, AX
  MOVQ  AX, -104(BP)
  MOVQ  -96(BP), AX
  MOVQ  -104(BP), CX
  MOVQ  CX, 0(AX)
  MOVQ  -96(BP), AX
  MOVQ  -8(BP), CX
  MOVQ  CX, 8(AX)
  MOVQ  -96(BP), AX
  MOVQ  -40(BP), CX
  MOVQ  CX, 16(AX)
  MOVQ  -96(BP), AX
  MOVQ  -48(BP), CX
  MOVQ  CX, 24(AX)
  MOVQ  -96(BP), AX
  MOVQ  -80(BP), CX
  MOVQ  CX, 32(AX)
  MOVQ  -96(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.text_concat(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -112(BP)
  MOVQ  -112(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.log(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -120(BP)
  LEAQ  str.2(SB), AX
  MOVQ  AX, -128(BP)
  MOVQ  $100, AX
  MOVQ  AX, -136(BP)
  MOVQ  -136(BP), AX
  MOVQ  AX, 0(SP)
  CALL  int_ranges.left(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -144(BP)
  MOVQ  -144(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.int_to_text(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -152(BP)
  MOVQ  $24, AX
  MOVQ  AX, -160(BP)
  MOVQ  -160(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.alloc(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -168(BP)
  MOVQ  $2, AX
  MOVQ  AX, -176(BP)
  MOVQ  -168(BP), AX
  MOVQ  -176(BP), CX
  MOVQ  CX, 0(AX)
  MOVQ  -168(BP), AX
  MOVQ  -128(BP), CX
  MOVQ  CX, 8(AX)
  MOVQ  -168(BP), AX
  MOVQ  -152(BP), CX
  MOVQ  CX, 16(AX)
  MOVQ  -168(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.text_concat(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -184(BP)
  MOVQ  -184(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.log(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -192(BP)
  LEAQ  str.3(SB), AX
  MOVQ  AX, -200(BP)
  MOVQ  $10, AX
  MOVQ  AX, -208(BP)
  MOVQ  -208(BP), AX
  MOVQ  AX, 0(SP)
  CALL  int_ranges.wide(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -216(BP)
  MOVQ  -216(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.int_to_text(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -224(BP)
  MOVQ  $24, AX
  MOVQ  AX, -232(BP)
  MOVQ  -232(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.alloc(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -240(BP)
  MOVQ  $2, AX
  MOVQ  AX, -248(BP)
  MOVQ  -240(BP), AX
  MOVQ  -248(BP), CX
  MOVQ  CX, 0(AX)
  MOVQ  -240(BP), AX
  MOVQ  -200(BP), CX
  MOVQ  CX, 8(AX)
  MOVQ  -240(BP), AX
  MOVQ  -224(BP), CX
  MOVQ  CX, 16(AX)
  MOVQ  -240(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.text_concat(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -256(BP)
  MOVQ  -256(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.log(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -264(BP)
  LEAQ  str.4(SB), AX
  MOVQ  AX, -272(BP)
  MOVQ  $-4, AX
  MOVQ  AX, -280(BP)
  MOVQ  $3, AX
  MOVQ  AX, -288(BP)
  MOVQ  -280(BP), AX
  MOVQ  AX, 0(SP)
  MOVQ  -288(BP), AX
  MOVQ  AX, 8(SP)
  CALL  int_ranges.spread(SB)
  MOVQ  16(SP), AX
  MOVQ  AX, -296(BP)
  MOVQ  -296(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.int_to_text(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -304(BP)
  LEAQ  str.1(SB), AX
  MOVQ  AX, -312(BP)
  MOVQ  $4, AX
  MOVQ  AX, -320(BP)
  MOVQ  $3, AX
  MOVQ  AX, -328(BP)
  MOVQ  -320(BP), AX
  MOVQ  AX, 0(SP)
  MOVQ  -328(BP), AX
  MOVQ  AX, 8(SP)
  CALL  int_ranges.spread(SB)
  MOVQ  16(SP), AX
  MOVQ  AX, -336(BP)
  MOVQ  -336(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.int_to_text(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -344(BP)
  MOVQ  $40, AX
  MOVQ  AX, -352(BP)
  MOVQ  -352(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.alloc(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -360(BP)
  MOVQ  $4, AX
  MOVQ  AX, -368(BP)
  MOVQ  -360(BP), AX
  MOVQ  -368(BP), CX
  MOVQ  CX, 0(AX)
  MOVQ  -360(BP), AX
  MOVQ  -272(BP), CX
  MOVQ  CX, 8(AX)
  MOVQ  -360(BP), AX
  MOVQ  -304(BP), CX
  MOVQ  CX, 16(AX)
  MOVQ  -360(BP), AX
  MOVQ  -312(BP), CX
  MOVQ  CX, 24(AX)
  MOVQ  -360(BP), AX
  MOVQ  -344(BP), CX
  MOVQ  CX, 32(AX)
  MOVQ  -360(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.text_concat(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -376(BP)
  MOVQ  -376(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.log(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -384(BP)
  MOVQ  $3, AX
  MOVQ  AX, -392(BP)
  MOVQ  -392(BP), AX
  MOVQ  AX, -400(BP)
  MOVQ  $1, AX
  MOVQ  AX, -408(BP)
  MOVQ  -400(BP), AX
  MOVQ  AX, -416(BP)
  MOVQ  -408(BP), AX
  MOVQ  AX, -424(BP)
  JMP   L1
LABEL L1
  MOVQ  -424(BP), AX
  MOVQ  -416(BP), CX
  CMPQ  AX, CX
  SETLT AX
  MOVBQZX AX, AX
  MOVQ  AX, -432(BP)
  MOVQ  -432(BP), AX
  TESTQ AX, AX
  JNE   L2
  JMP   L3
LABEL L2
  MOVQ  -424(BP), AX
  MOVQ  AX, -440(BP)
  LEAQ  str.5(SB), AX
  MOVQ  AX, -448(BP)
  MOVQ  $1, AX
  MOVQ  AX, -456(BP)
  MOVQ  -440(BP), AX
  MOVQ  -456(BP), CX
  ADDQ  CX, AX
  MOVQ  AX, -464(BP)
  MOVQ  -464(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.int_to_text(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -472(BP)
  MOVQ  $24, AX
  MOVQ  AX, -480(BP)
  MOVQ  -480(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.alloc(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -488(BP)
  MOVQ  $2, AX
  MOVQ  AX, -496(BP)
  MOVQ  -488(BP), AX
  MOVQ  -496(BP), CX
  MOVQ  CX, 0(AX)
  MOVQ  -488(BP), AX
  MOVQ  -448(BP), CX
  MOVQ  CX, 8(AX)
  MOVQ  -488(BP), AX
  MOVQ  -472(BP), CX
  MOVQ  CX, 16(AX)
  MOVQ  -488(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.text_concat(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -504(BP)
  MOVQ  -504(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.log(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -512(BP)
  MOVQ  $1, AX
  MOVQ  AX, -520(BP)
  MOVQ  -424(BP), AX
  MOVQ  -520(BP), CX
  ADDQ  CX, AX
  MOVQ  AX, -424(BP)
  JMP   L1
LABEL L3
  MOVQ  $1, AX
  MOVQ  AX, -528(BP)
  MOVQ  $1, AX
  MOVQ  AX, -536(BP)
  MOVQ  -528(BP), AX
  MOVQ  -536(BP), CX
  ADDQ  CX, AX
  MOVQ  AX, -544(BP)
  MOVQ  -544(BP), AX
  MOVQ  AX, -552(BP)
  MOVQ  $1, AX
  MOVQ  AX, -560(BP)
  MOVQ  -552(BP), AX
  MOVQ  -560(BP), CX
  ADDQ  CX, AX
  JOS   L5
  MOVQ  AX, -568(BP)
  MOVQ  -568(BP), AX
  MOVQ  AX, -552(BP)
  LEAQ  str.6(SB), AX
  MOVQ  AX, -576(BP)
  MOVQ  $1, AX
  MOVQ  AX, -584(BP)
  MOVQ  -552(BP), AX
  MOVQ  -584(BP), CX
  ADDQ  CX, AX
  JOS   L6
  MOVQ  AX, -592(BP)
  MOVQ  -592(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.int_to_text(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -600(BP)
  MOVQ  $24, AX
  MOVQ  AX, -608(BP)
  MOVQ  -608(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.alloc(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -616(BP)
  MOVQ  $2, AX
  MOVQ  AX, -624(BP)
  MOVQ  -616(BP), AX
  MOVQ  -624(BP), CX
  MOVQ  CX, 0(AX)
  MOVQ  -616(BP), AX
  MOVQ  -576(BP), CX
  MOVQ  CX, 8(AX)
  MOVQ  -616(BP), AX
  MOVQ  -600(BP), CX
  MOVQ  CX, 16(AX)
  MOVQ  -616(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.text_concat(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -632(BP)
  MOVQ  -632(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.log(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -640(BP)
  MOVQ  $0, AX
  MOVQ  AX, -648(BP)
  MOVQ  -648(BP), AX
  MOVQ  AX, 16(BP)
  MOVQ  BP, SP
  POPQ  BP
  RET
LABEL L4
  LEAQ  site.8(SB), AX
  JMP   rt.fault(SB)
LABEL L5
  LEAQ  site.9(SB), AX
  JMP   rt.fault(SB)
LABEL L6
  LEAQ  site.10(SB), AX
  JMP   rt.fault(SB)

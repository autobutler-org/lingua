TEXT abs.distance(SB)
  LEAQ  -64(SP), R11
  CMPQ  R11, rt.stack_limit(SB)
  JCS   L4
  PUSHQ BP
  MOVQ  SP, BP
  SUBQ  $48, SP
  MOVQ  16(BP), AX
  MOVQ  24(BP), CX
  SUBQ  CX, AX
  MOVQ  AX, -8(BP)
  MOVQ  $0, AX
  MOVQ  AX, -16(BP)
  MOVQ  -8(BP), AX
  MOVQ  -16(BP), CX
  CMPQ  AX, CX
  SETGE AX
  MOVBQZX AX, AX
  MOVQ  AX, -32(BP)
  MOVQ  -32(BP), AX
  TESTQ AX, AX
  JNE   L1
  JMP   L2
LABEL L1
  MOVQ  -8(BP), AX
  MOVQ  AX, -24(BP)
  JMP   L3
LABEL L2
  MOVQ  -16(BP), AX
  MOVQ  -8(BP), CX
  SUBQ  CX, AX
  MOVQ  AX, -40(BP)
  MOVQ  -40(BP), AX
  MOVQ  AX, -24(BP)
  JMP   L3
LABEL L3
  MOVQ  -24(BP), AX
  MOVQ  AX, 32(BP)
  MOVQ  BP, SP
  POPQ  BP
  RET
LABEL L4
  LEAQ  site.0(SB), AX
  JMP   rt.fault(SB)

TEXT abs.main(SB)
  LEAQ  -560(SP), R11
  CMPQ  R11, rt.stack_limit(SB)
  JCS   L13
  PUSHQ BP
  MOVQ  SP, BP
  SUBQ  $544, SP
  MOVQ  $3, AX
  MOVQ  AX, -8(BP)
  MOVQ  $10, AX
  MOVQ  AX, -16(BP)
  MOVQ  -8(BP), AX
  MOVQ  AX, 0(SP)
  MOVQ  -16(BP), AX
  MOVQ  AX, 8(SP)
  CALL  abs.distance(SB)
  MOVQ  16(SP), AX
  MOVQ  AX, -24(BP)
  MOVQ  -24(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.int_to_text(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -32(BP)
  LEAQ  str.0(SB), AX
  MOVQ  AX, -40(BP)
  MOVQ  $10, AX
  MOVQ  AX, -48(BP)
  MOVQ  $3, AX
  MOVQ  AX, -56(BP)
  MOVQ  -48(BP), AX
  MOVQ  AX, 0(SP)
  MOVQ  -56(BP), AX
  MOVQ  AX, 8(SP)
  CALL  abs.distance(SB)
  MOVQ  16(SP), AX
  MOVQ  AX, -64(BP)
  MOVQ  -64(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.int_to_text(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -72(BP)
  LEAQ  str.0(SB), AX
  MOVQ  AX, -80(BP)
  MOVQ  $5, AX
  MOVQ  AX, -88(BP)
  MOVQ  $5, AX
  MOVQ  AX, -96(BP)
  MOVQ  -88(BP), AX
  MOVQ  AX, 0(SP)
  MOVQ  -96(BP), AX
  MOVQ  AX, 8(SP)
  CALL  abs.distance(SB)
  MOVQ  16(SP), AX
  MOVQ  AX, -104(BP)
  MOVQ  -104(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.int_to_text(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -112(BP)
  MOVQ  $48, AX
  MOVQ  AX, -120(BP)
  MOVQ  -120(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.alloc(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -128(BP)
  MOVQ  $5, AX
  MOVQ  AX, -136(BP)
  MOVQ  -128(BP), AX
  MOVQ  -136(BP), CX
  MOVQ  CX, 0(AX)
  MOVQ  -128(BP), AX
  MOVQ  -32(BP), CX
  MOVQ  CX, 8(AX)
  MOVQ  -128(BP), AX
  MOVQ  -40(BP), CX
  MOVQ  CX, 16(AX)
  MOVQ  -128(BP), AX
  MOVQ  -72(BP), CX
  MOVQ  CX, 24(AX)
  MOVQ  -128(BP), AX
  MOVQ  -80(BP), CX
  MOVQ  CX, 32(AX)
  MOVQ  -128(BP), AX
  MOVQ  -112(BP), CX
  MOVQ  CX, 40(AX)
  MOVQ  -128(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.text_concat(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -144(BP)
  MOVQ  -144(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.log(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -152(BP)
  MOVQ  $-9223372036854775807, AX
  MOVQ  AX, -160(BP)
  MOVQ  -160(BP), AX
  MOVQ  AX, -168(BP)
  MOVQ  $0, AX
  MOVQ  AX, -176(BP)
  MOVQ  -168(BP), AX
  MOVQ  -176(BP), CX
  CMPQ  AX, CX
  SETGE AX
  MOVBQZX AX, AX
  MOVQ  AX, -192(BP)
  MOVQ  -192(BP), AX
  TESTQ AX, AX
  JNE   L1
  JMP   L2
LABEL L1
  MOVQ  -168(BP), AX
  MOVQ  AX, -184(BP)
  JMP   L3
LABEL L2
  MOVQ  -168(BP), AX
  NEGQ  AX
  JOS   L14
  MOVQ  AX, -200(BP)
  MOVQ  -200(BP), AX
  MOVQ  AX, -184(BP)
  JMP   L3
LABEL L3
  MOVQ  -184(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.int_to_text(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -208(BP)
  LEAQ  str.0(SB), AX
  MOVQ  AX, -216(BP)
  MOVQ  $0, AX
  MOVQ  AX, -224(BP)
  MOVQ  -224(BP), AX
  MOVQ  -168(BP), CX
  SUBQ  CX, AX
  JOS   L15
  MOVQ  AX, -232(BP)
  MOVQ  $0, AX
  MOVQ  AX, -240(BP)
  MOVQ  -232(BP), AX
  MOVQ  -240(BP), CX
  CMPQ  AX, CX
  SETGE AX
  MOVBQZX AX, AX
  MOVQ  AX, -256(BP)
  MOVQ  -256(BP), AX
  TESTQ AX, AX
  JNE   L4
  JMP   L5
LABEL L4
  MOVQ  -232(BP), AX
  MOVQ  AX, -248(BP)
  JMP   L6
LABEL L5
  MOVQ  -240(BP), AX
  MOVQ  -232(BP), CX
  SUBQ  CX, AX
  MOVQ  AX, -264(BP)
  MOVQ  -264(BP), AX
  MOVQ  AX, -248(BP)
  JMP   L6
LABEL L6
  MOVQ  -248(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.int_to_text(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -272(BP)
  LEAQ  str.0(SB), AX
  MOVQ  AX, -280(BP)
  MOVQ  $9223372036854775807, AX
  MOVQ  AX, -288(BP)
  MOVQ  -168(BP), AX
  MOVQ  -288(BP), CX
  ADDQ  CX, AX
  JOS   L16
  MOVQ  AX, -296(BP)
  MOVQ  $0, AX
  MOVQ  AX, -304(BP)
  MOVQ  -296(BP), AX
  MOVQ  -304(BP), CX
  CMPQ  AX, CX
  SETGE AX
  MOVBQZX AX, AX
  MOVQ  AX, -320(BP)
  MOVQ  -320(BP), AX
  TESTQ AX, AX
  JNE   L7
  JMP   L8
LABEL L7
  MOVQ  -296(BP), AX
  MOVQ  AX, -312(BP)
  JMP   L9
LABEL L8
  MOVQ  -304(BP), AX
  MOVQ  -296(BP), CX
  SUBQ  CX, AX
  MOVQ  AX, -328(BP)
  MOVQ  -328(BP), AX
  MOVQ  AX, -312(BP)
  JMP   L9
LABEL L9
  MOVQ  -312(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.int_to_text(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -336(BP)
  MOVQ  $48, AX
  MOVQ  AX, -344(BP)
  MOVQ  -344(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.alloc(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -352(BP)
  MOVQ  $5, AX
  MOVQ  AX, -360(BP)
  MOVQ  -352(BP), AX
  MOVQ  -360(BP), CX
  MOVQ  CX, 0(AX)
  MOVQ  -352(BP), AX
  MOVQ  -208(BP), CX
  MOVQ  CX, 8(AX)
  MOVQ  -352(BP), AX
  MOVQ  -216(BP), CX
  MOVQ  CX, 16(AX)
  MOVQ  -352(BP), AX
  MOVQ  -272(BP), CX
  MOVQ  CX, 24(AX)
  MOVQ  -352(BP), AX
  MOVQ  -280(BP), CX
  MOVQ  CX, 32(AX)
  MOVQ  -352(BP), AX
  MOVQ  -336(BP), CX
  MOVQ  CX, 40(AX)
  MOVQ  -352(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.text_concat(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -368(BP)
  MOVQ  -368(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.log(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -376(BP)
  MOVQ  $4, AX
  MOVQ  AX, -384(BP)
  MOVQ  -384(BP), AX
  MOVQ  AX, -392(BP)
  MOVQ  -392(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.int_to_text(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -400(BP)
  LEAQ  str.0(SB), AX
  MOVQ  AX, -408(BP)
  MOVQ  $0, AX
  MOVQ  AX, -416(BP)
  MOVQ  -416(BP), AX
  MOVQ  -392(BP), CX
  SUBQ  CX, AX
  MOVQ  AX, -424(BP)
  MOVQ  $0, AX
  MOVQ  AX, -432(BP)
  MOVQ  -424(BP), AX
  MOVQ  -432(BP), CX
  CMPQ  AX, CX
  SETGE AX
  MOVBQZX AX, AX
  MOVQ  AX, -448(BP)
  MOVQ  -448(BP), AX
  TESTQ AX, AX
  JNE   L10
  JMP   L11
LABEL L10
  MOVQ  -424(BP), AX
  MOVQ  AX, -440(BP)
  JMP   L12
LABEL L11
  MOVQ  -432(BP), AX
  MOVQ  -424(BP), CX
  SUBQ  CX, AX
  MOVQ  AX, -456(BP)
  MOVQ  -456(BP), AX
  MOVQ  AX, -440(BP)
  JMP   L12
LABEL L12
  MOVQ  -440(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.int_to_text(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -464(BP)
  MOVQ  $32, AX
  MOVQ  AX, -472(BP)
  MOVQ  -472(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.alloc(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -480(BP)
  MOVQ  $3, AX
  MOVQ  AX, -488(BP)
  MOVQ  -480(BP), AX
  MOVQ  -488(BP), CX
  MOVQ  CX, 0(AX)
  MOVQ  -480(BP), AX
  MOVQ  -400(BP), CX
  MOVQ  CX, 8(AX)
  MOVQ  -480(BP), AX
  MOVQ  -408(BP), CX
  MOVQ  CX, 16(AX)
  MOVQ  -480(BP), AX
  MOVQ  -464(BP), CX
  MOVQ  CX, 24(AX)
  MOVQ  -480(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.text_concat(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -496(BP)
  MOVQ  -496(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.log(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -504(BP)
  MOVQ  $0, AX
  MOVQ  AX, -512(BP)
  MOVQ  -512(BP), AX
  MOVQ  AX, 16(BP)
  MOVQ  BP, SP
  POPQ  BP
  RET
LABEL L13
  LEAQ  site.1(SB), AX
  JMP   rt.fault(SB)
LABEL L14
  LEAQ  site.2(SB), AX
  JMP   rt.fault(SB)
LABEL L15
  LEAQ  site.3(SB), AX
  JMP   rt.fault(SB)
LABEL L16
  LEAQ  site.4(SB), AX
  JMP   rt.fault(SB)

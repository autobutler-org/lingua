TEXT chars.main(SB)
  LEAQ  -384(SP), R11
  CMPQ  R11, rt.stack_limit(SB)
  JCS   L7
  PUSHQ BP
  MOVQ  SP, BP
  SUBQ  $368, SP
  LEAQ  str.0(SB), AX
  MOVQ  AX, -8(BP)
  LEAQ  str.1(SB), AX
  MOVQ  AX, -16(BP)
  LEAQ  str.2(SB), AX
  MOVQ  AX, -24(BP)
  LEAQ  str.3(SB), AX
  MOVQ  AX, -32(BP)
  MOVQ  $40, AX
  MOVQ  AX, -40(BP)
  MOVQ  -40(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.alloc(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -48(BP)
  MOVQ  $4, AX
  MOVQ  AX, -56(BP)
  MOVQ  -48(BP), AX
  MOVQ  -56(BP), CX
  MOVQ  CX, 0(AX)
  MOVQ  -48(BP), AX
  MOVQ  -8(BP), CX
  MOVQ  CX, 8(AX)
  MOVQ  -48(BP), AX
  MOVQ  -16(BP), CX
  MOVQ  CX, 16(AX)
  MOVQ  -48(BP), AX
  MOVQ  -24(BP), CX
  MOVQ  CX, 24(AX)
  MOVQ  -48(BP), AX
  MOVQ  -32(BP), CX
  MOVQ  CX, 32(AX)
  MOVQ  -48(BP), AX
  MOVQ  AX, -64(BP)
  MOVQ  -64(BP), AX
  MOVQ  0(AX), AX
  MOVQ  AX, -72(BP)
  MOVQ  $0, AX
  MOVQ  AX, -80(BP)
  MOVQ  -80(BP), AX
  MOVQ  AX, -88(BP)
  JMP   L1
LABEL L1
  MOVQ  -88(BP), AX
  MOVQ  -72(BP), CX
  CMPQ  AX, CX
  SETLT AX
  MOVBQZX AX, AX
  MOVQ  AX, -96(BP)
  MOVQ  -96(BP), AX
  TESTQ AX, AX
  JNE   L2
  JMP   L3
LABEL L2
  MOVQ  $3, AX
  MOVQ  AX, -104(BP)
  MOVQ  -88(BP), AX
  MOVQ  -104(BP), CX
  SHLQ  CX, AX
  MOVQ  AX, -112(BP)
  MOVQ  -64(BP), AX
  MOVQ  -112(BP), CX
  ADDQ  CX, AX
  MOVQ  AX, -120(BP)
  MOVQ  -120(BP), AX
  MOVQ  8(AX), AX
  MOVQ  AX, -128(BP)
  MOVQ  -128(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.chars(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -136(BP)
  MOVQ  -136(BP), AX
  MOVQ  0(AX), AX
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
  MOVQ  -184(BP), AX
  MOVQ  AX, -192(BP)
  MOVQ  -128(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.chars(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -200(BP)
  MOVQ  -200(BP), AX
  MOVQ  AX, -208(BP)
  MOVQ  -208(BP), AX
  MOVQ  0(AX), AX
  MOVQ  AX, -216(BP)
  MOVQ  $0, AX
  MOVQ  AX, -224(BP)
  MOVQ  -224(BP), AX
  MOVQ  AX, -232(BP)
  JMP   L4
LABEL L3
  MOVQ  $0, AX
  MOVQ  AX, -352(BP)
  MOVQ  -352(BP), AX
  MOVQ  AX, 16(BP)
  MOVQ  BP, SP
  POPQ  BP
  RET
LABEL L4
  MOVQ  -232(BP), AX
  MOVQ  -216(BP), CX
  CMPQ  AX, CX
  SETLT AX
  MOVBQZX AX, AX
  MOVQ  AX, -240(BP)
  MOVQ  -240(BP), AX
  TESTQ AX, AX
  JNE   L5
  JMP   L6
LABEL L5
  MOVQ  $3, AX
  MOVQ  AX, -248(BP)
  MOVQ  -232(BP), AX
  MOVQ  -248(BP), CX
  SHLQ  CX, AX
  MOVQ  AX, -256(BP)
  MOVQ  -208(BP), AX
  MOVQ  -256(BP), CX
  ADDQ  CX, AX
  MOVQ  AX, -264(BP)
  MOVQ  -264(BP), AX
  MOVQ  8(AX), AX
  MOVQ  AX, -272(BP)
  LEAQ  str.4(SB), AX
  MOVQ  AX, -280(BP)
  LEAQ  str.5(SB), AX
  MOVQ  AX, -288(BP)
  MOVQ  $40, AX
  MOVQ  AX, -296(BP)
  MOVQ  -296(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.alloc(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -304(BP)
  MOVQ  $4, AX
  MOVQ  AX, -312(BP)
  MOVQ  -304(BP), AX
  MOVQ  -312(BP), CX
  MOVQ  CX, 0(AX)
  MOVQ  -304(BP), AX
  MOVQ  -192(BP), CX
  MOVQ  CX, 8(AX)
  MOVQ  -304(BP), AX
  MOVQ  -280(BP), CX
  MOVQ  CX, 16(AX)
  MOVQ  -304(BP), AX
  MOVQ  -272(BP), CX
  MOVQ  CX, 24(AX)
  MOVQ  -304(BP), AX
  MOVQ  -288(BP), CX
  MOVQ  CX, 32(AX)
  MOVQ  -304(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.text_concat(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -320(BP)
  MOVQ  -320(BP), AX
  MOVQ  AX, -192(BP)
  MOVQ  $1, AX
  MOVQ  AX, -328(BP)
  MOVQ  -232(BP), AX
  MOVQ  -328(BP), CX
  ADDQ  CX, AX
  MOVQ  AX, -232(BP)
  JMP   L4
LABEL L6
  MOVQ  -192(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.log(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -336(BP)
  MOVQ  $1, AX
  MOVQ  AX, -344(BP)
  MOVQ  -88(BP), AX
  MOVQ  -344(BP), CX
  ADDQ  CX, AX
  MOVQ  AX, -88(BP)
  JMP   L1
LABEL L7
  LEAQ  site.0(SB), AX
  JMP   rt.fault(SB)

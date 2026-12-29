TEXT replace_empty.main(SB)
  LEAQ  -160(SP), R11
  CMPQ  R11, rt.stack_limit(SB)
  JCS   L1
  PUSHQ BP
  MOVQ  SP, BP
  SUBQ  $144, SP
  LEAQ  str.0(SB), AX
  MOVQ  AX, -8(BP)
  MOVQ  -8(BP), AX
  MOVQ  AX, -16(BP)
  LEAQ  str.1(SB), AX
  MOVQ  AX, -24(BP)
  LEAQ  str.2(SB), AX
  MOVQ  AX, -32(BP)
  LEAQ  site.1(SB), AX
  MOVQ  AX, -40(BP)
  MOVQ  -24(BP), AX
  MOVQ  AX, 0(SP)
  MOVQ  -32(BP), AX
  MOVQ  AX, 8(SP)
  MOVQ  -16(BP), AX
  MOVQ  AX, 16(SP)
  MOVQ  -40(BP), AX
  MOVQ  AX, 24(SP)
  CALL  rt.replace(SB)
  MOVQ  32(SP), AX
  MOVQ  AX, -48(BP)
  MOVQ  -48(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.log(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -56(BP)
  LEAQ  str.1(SB), AX
  MOVQ  AX, -64(BP)
  LEAQ  str.3(SB), AX
  MOVQ  AX, -72(BP)
  LEAQ  site.2(SB), AX
  MOVQ  AX, -80(BP)
  MOVQ  -64(BP), AX
  MOVQ  AX, 0(SP)
  MOVQ  -16(BP), AX
  MOVQ  AX, 8(SP)
  MOVQ  -72(BP), AX
  MOVQ  AX, 16(SP)
  MOVQ  -80(BP), AX
  MOVQ  AX, 24(SP)
  CALL  rt.replace(SB)
  MOVQ  32(SP), AX
  MOVQ  AX, -88(BP)
  MOVQ  -88(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.log(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -96(BP)
  MOVQ  $0, AX
  MOVQ  AX, -104(BP)
  MOVQ  -104(BP), AX
  MOVQ  AX, 16(BP)
  MOVQ  BP, SP
  POPQ  BP
  RET
LABEL L1
  LEAQ  site.0(SB), AX
  JMP   rt.fault(SB)

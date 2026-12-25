TEXT factorial.factorial(SB)
  LEAQ  -32(SP), R11
  CMPQ  R11, rt.stack_limit(SB)
  JCS   L3
  PUSHQ BP
  MOVQ  SP, BP
  SUBQ  $16, SP
  MOVQ  16(BP), AX
  CMPQ  AX, $1
  JGT   L2
LABEL L1
  MOVQ  $1, 24(BP)
  MOVQ  BP, SP
  POPQ  BP
  RET
LABEL L2
  MOVQ  16(BP), AX
  LEAQ  -1(AX), BX
  MOVQ  BX, 0(SP)
  CALL  factorial.factorial(SB)
  MOVQ  8(SP), BX
  MOVQ  16(BP), CX
  IMULQ CX, BX
  JOS   L4
  MOVQ  BX, 24(BP)
  MOVQ  BP, SP
  POPQ  BP
  RET
LABEL L3
  LEAQ  site.0(SB), AX
  JMP   rt.fault(SB)
LABEL L4
  LEAQ  site.2(SB), AX
  JMP   rt.fault(SB)

TEXT factorial.main(SB)
  LEAQ  -80(SP), R11
  CMPQ  R11, rt.stack_limit(SB)
  JCS   L6
  PUSHQ BP
  MOVQ  SP, BP
  SUBQ  $64, SP
  MOVQ  rt.heap_ptr(SB), AX
  MOVQ  AX, -8(BP)
  MOVQ  rt.heap_end(SB), AX
  MOVQ  AX, -16(BP)
  XORL  AX, AX
  MOVQ  AX, -24(BP)
LABEL L1
  MOVQ  -24(BP), AX
  CMPQ  AX, $6
  JGE   L3
LABEL L2
  MOVQ  -24(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.int_to_text(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -32(BP)
  MOVQ  -24(BP), AX
  MOVQ  AX, 0(SP)
  CALL  factorial.factorial(SB)
  MOVQ  8(SP), BX
  MOVQ  BX, 0(SP)
  CALL  rt.int_to_text(SB)
  MOVQ  8(SP), BX
  MOVQ  -32(BP), AX
  MOVQ  AX, 0(SP)
  LEAQ  str.0(SB), AX
  MOVQ  AX, 8(SP)
  MOVQ  BX, 16(SP)
  CALL  rt.text_concat3(SB)
  MOVQ  24(SP), BX
  MOVQ  BX, 0(SP)
  CALL  rt.log(SB)
  MOVQ  -24(BP), AX
  ADDQ  $1, AX
  MOVQ  AX, -24(BP)
  JMP   L1
LABEL L3
  MOVQ  $20, 0(SP)
  CALL  factorial.factorial(SB)
  MOVQ  8(SP), BX
  MOVQ  BX, 0(SP)
  CALL  rt.int_to_text(SB)
  MOVQ  8(SP), BX
  LEAQ  str.1(SB), AX
  MOVQ  AX, 0(SP)
  MOVQ  BX, 8(SP)
  CALL  rt.text_concat2(SB)
  MOVQ  16(SP), BX
  MOVQ  BX, 0(SP)
  CALL  rt.log(SB)
  MOVQ  rt.heap_end(SB), BX
  MOVQ  -16(BP), CX
  CMPQ  BX, CX
  JNE   L5
LABEL L4
  LEAQ  rt.heap_ptr(SB), AX
  MOVQ  -8(BP), DX
  MOVQ  DX, 0(AX)
LABEL L5
  MOVQ  $0, 16(BP)
  MOVQ  BP, SP
  POPQ  BP
  RET
LABEL L6
  LEAQ  site.3(SB), AX
  JMP   rt.fault(SB)

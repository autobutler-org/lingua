TEXT while_collatz.main(SB)
  LEAQ  -64(SP), R11
  CMPQ  R11, rt.stack_limit(SB)
  JCS   L10
  PUSHQ BP
  MOVQ  SP, BP
  SUBQ  $48, SP
  XORL  BX, BX
  MOVL  $27, SI
  XORL  DI, DI
  MOVL  $27, AX
  MOVQ  AX, -8(BP)
LABEL L1
  TESTQ BX, BX
  JNE   L9
LABEL L2
  MOVQ  SI, R8
  MOVQ  -8(BP), CX
  CMPQ  SI, CX
  JLE   L4
LABEL L3
  MOVQ  R8, -8(BP)
LABEL L4
  CMPQ  R8, $1
  JNE   L6
LABEL L5
  MOVL  $1, BX
  XORL  SI, SI
  JMP   L1
LABEL L6
  ADDQ  $1, DI
  JOS   L11
  MOVQ  R8, R9
  SARQ  $63, R9
  ANDQ  $1, R9
  ADDQ  R8, R9
  ANDQ  $-2, R9
  MOVQ  R8, AX
  SUBQ  R9, AX
  MOVQ  AX, R9
  TESTQ R9, R9
  JNE   L8
LABEL L7
  MOVQ  R8, R9
  SARQ  $63, R9
  ANDQ  $1, R9
  ADDQ  R8, R9
  SARQ  $1, R9
  XORL  BX, BX
  MOVQ  R9, SI
  JMP   L1
LABEL L8
  IMULQ $3, R8, R8
  JOS   L12
  ADDQ  $1, R8
  JOS   L13
  XORL  BX, BX
  MOVQ  R8, SI
  JMP   L1
LABEL L9
  MOVQ  DI, 0(SP)
  CALL  rt.int_to_text(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -16(BP)
  LEAQ  str.0(SB), AX
  MOVQ  AX, 0(SP)
  MOVQ  -16(BP), AX
  MOVQ  AX, 8(SP)
  CALL  rt.text_concat2(SB)
  MOVQ  16(SP), AX
  MOVQ  AX, -24(BP)
  MOVQ  -16(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.drop(SB)
  MOVQ  -24(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.log(SB)
  MOVQ  -24(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.drop(SB)
  MOVQ  -8(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.int_to_text(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -8(BP)
  LEAQ  str.1(SB), AX
  MOVQ  AX, 0(SP)
  MOVQ  -8(BP), AX
  MOVQ  AX, 8(SP)
  CALL  rt.text_concat2(SB)
  MOVQ  16(SP), AX
  MOVQ  AX, -16(BP)
  MOVQ  -8(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.drop(SB)
  MOVQ  -16(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.log(SB)
  MOVQ  -16(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.drop(SB)
  MOVQ  $0, 16(BP)
  MOVQ  BP, SP
  POPQ  BP
  RET
LABEL L10
  LEAQ  site.0(SB), AX
  JMP   rt.fault(SB)
LABEL L11
  LEAQ  site.1(SB), AX
  JMP   rt.fault(SB)
LABEL L12
  LEAQ  site.4(SB), AX
  JMP   rt.fault(SB)
LABEL L13
  LEAQ  site.5(SB), AX
  JMP   rt.fault(SB)

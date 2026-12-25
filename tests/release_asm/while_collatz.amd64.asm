TEXT while_collatz.main(SB)
  LEAQ  -64(SP), R11
  CMPQ  R11, rt.stack_limit(SB)
  JCS   L12
  PUSHQ BP
  MOVQ  SP, BP
  SUBQ  $48, SP
  MOVQ  rt.heap_ptr(SB), AX
  MOVQ  AX, -8(BP)
  MOVQ  rt.heap_end(SB), AX
  MOVQ  AX, -16(BP)
  XORL  BX, BX
  MOVL  $27, SI
  XORL  DI, DI
  MOVL  $27, AX
  MOVQ  AX, -24(BP)
LABEL L1
  TESTQ BX, BX
  JNE   L3
LABEL L2
  MOVQ  SI, R8
  MOVQ  -24(BP), CX
  CMPQ  SI, CX
  JGT   L4
  JMP   L5
LABEL L3
  MOVQ  DI, 0(SP)
  CALL  rt.int_to_text(SB)
  MOVQ  8(SP), R9
  LEAQ  str.0(SB), AX
  MOVQ  AX, 0(SP)
  MOVQ  R9, 8(SP)
  CALL  rt.text_concat2(SB)
  MOVQ  16(SP), R9
  MOVQ  R9, 0(SP)
  CALL  rt.log(SB)
  MOVQ  -24(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.int_to_text(SB)
  MOVQ  8(SP), R9
  LEAQ  str.1(SB), AX
  MOVQ  AX, 0(SP)
  MOVQ  R9, 8(SP)
  CALL  rt.text_concat2(SB)
  MOVQ  16(SP), R9
  MOVQ  R9, 0(SP)
  CALL  rt.log(SB)
  MOVQ  rt.heap_end(SB), R9
  MOVQ  -16(BP), CX
  CMPQ  R9, CX
  JEQ   L10
  JMP   L11
LABEL L4
  MOVQ  R8, -24(BP)
LABEL L5
  CMPQ  R8, $1
  JNE   L7
LABEL L6
  MOVL  $1, BX
  XORL  SI, SI
  JMP   L1
LABEL L7
  ADDQ  $1, DI
  JOS   L13
  MOVQ  R8, R9
  SARQ  $63, R9
  ANDQ  $1, R9
  ADDQ  R8, R9
  ANDQ  $-2, R9
  MOVQ  R8, AX
  SUBQ  R9, AX
  MOVQ  AX, R9
  TESTQ R9, R9
  JNE   L9
LABEL L8
  MOVQ  R8, R9
  SARQ  $63, R9
  ANDQ  $1, R9
  ADDQ  R8, R9
  SARQ  $1, R9
  XORL  BX, BX
  MOVQ  R9, SI
  JMP   L1
LABEL L9
  IMULQ $3, R8, R8
  JOS   L14
  ADDQ  $1, R8
  JOS   L15
  XORL  BX, BX
  MOVQ  R8, SI
  JMP   L1
LABEL L10
  LEAQ  rt.heap_ptr(SB), AX
  MOVQ  -8(BP), DX
  MOVQ  DX, 0(AX)
LABEL L11
  MOVQ  $0, 16(BP)
  MOVQ  BP, SP
  POPQ  BP
  RET
LABEL L12
  LEAQ  site.0(SB), AX
  JMP   rt.fault(SB)
LABEL L13
  LEAQ  site.1(SB), AX
  JMP   rt.fault(SB)
LABEL L14
  LEAQ  site.4(SB), AX
  JMP   rt.fault(SB)
LABEL L15
  LEAQ  site.5(SB), AX
  JMP   rt.fault(SB)

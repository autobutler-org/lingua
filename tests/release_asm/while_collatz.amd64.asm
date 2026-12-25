TEXT while_collatz.main(SB)
  LEAQ  -40(SP), R11
  CMPQ  R11, rt.stack_limit(SB)
  JCS   L10
  PUSHQ R12
  PUSHQ R13
  PUSHQ R14
  XORL  R9, R9
  MOVL  $27, R10
  XORL  R8, R8
  MOVL  $27, R12
LABEL L1
  TESTQ R9, R9
  JNE   L9
LABEL L2
  MOVQ  R10, SI
  CMPQ  R10, R12
  JLE   L4
LABEL L3
  MOVQ  SI, R12
LABEL L4
  CMPQ  SI, $1
  JNE   L6
LABEL L5
  MOVL  $1, R9
  XORL  R10, R10
  JMP   L1
LABEL L6
  ADDQ  $1, R8
  JOS   L11
  MOVQ  SI, DI
  SARQ  $63, DI
  ANDQ  $1, DI
  ADDQ  SI, DI
  ANDQ  $-2, DI
  MOVQ  SI, AX
  SUBQ  DI, AX
  MOVQ  AX, DI
  TESTQ DI, DI
  JNE   L8
LABEL L7
  MOVQ  SI, DI
  SARQ  $63, DI
  ANDQ  $1, DI
  ADDQ  SI, DI
  SARQ  $1, DI
  XORL  R9, R9
  MOVQ  DI, R10
  JMP   L1
LABEL L8
  IMULQ $3, SI, SI
  JOS   L12
  ADDQ  $1, SI
  JOS   L13
  XORL  R9, R9
  MOVQ  SI, R10
  JMP   L1
LABEL L9
  MOVQ  R8, AX
  CALL  rt.int_to_text(SB)
  MOVQ  AX, R13
  MOVQ  R13, BX
  LEAQ  str.0(SB), AX
  CALL  rt.text_concat2(SB)
  MOVQ  AX, R14
  MOVQ  R13, AX
  CALL  rt.drop(SB)
  MOVQ  R14, AX
  CALL  rt.log(SB)
  MOVQ  R14, AX
  CALL  rt.drop(SB)
  MOVQ  R12, AX
  CALL  rt.int_to_text(SB)
  MOVQ  AX, R12
  MOVQ  R12, BX
  LEAQ  str.1(SB), AX
  CALL  rt.text_concat2(SB)
  MOVQ  AX, R13
  MOVQ  R12, AX
  CALL  rt.drop(SB)
  MOVQ  R13, AX
  CALL  rt.log(SB)
  MOVQ  R13, AX
  CALL  rt.drop(SB)
  XORL  AX, AX
  POPQ  R14
  POPQ  R13
  POPQ  R12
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

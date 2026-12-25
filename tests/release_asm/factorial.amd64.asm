TEXT factorial.factorial(SB)
  LEAQ  -24(SP), R11
  CMPQ  R11, rt.stack_limit(SB)
  JCS   L3
  PUSHQ R12
  MOVQ  AX, R12
  CMPQ  R12, $1
  JGT   L2
LABEL L1
  MOVL  $1, AX
  POPQ  R12
  RET
LABEL L2
  LEAQ  -1(R12), R9
  MOVQ  R9, AX
  CALL  factorial.factorial(SB)
  MOVQ  AX, R9
  IMULQ R9, R12
  JOS   L4
  MOVQ  R12, AX
  POPQ  R12
  RET
LABEL L3
  LEAQ  site.0(SB), AX
  JMP   rt.fault(SB)
LABEL L4
  LEAQ  site.2(SB), AX
  JMP   rt.fault(SB)

TEXT factorial.main(SB)
  LEAQ  -56(SP), R11
  CMPQ  R11, rt.stack_limit(SB)
  JCS   L4
  PUSHQ R12
  PUSHQ R13
  PUSHQ R14
  PUSHQ R15
  SUBQ  $8, SP
  XORL  R12, R12
LABEL L1
  CMPQ  R12, $6
  JGE   L3
LABEL L2
  MOVQ  R12, AX
  CALL  rt.int_to_text(SB)
  MOVQ  AX, R13
  MOVQ  R12, AX
  CALL  factorial.factorial(SB)
  MOVQ  AX, R9
  CALL  rt.int_to_text(SB)
  MOVQ  AX, R14
  MOVQ  R13, AX
  MOVQ  R14, CX
  LEAQ  str.0(SB), BX
  CALL  rt.text_concat3(SB)
  MOVQ  AX, R15
  MOVQ  R13, AX
  CALL  rt.drop(SB)
  MOVQ  R14, AX
  CALL  rt.drop(SB)
  MOVQ  R15, AX
  CALL  rt.log(SB)
  MOVQ  R15, AX
  CALL  rt.drop(SB)
  ADDQ  $1, R12
  JMP   L1
LABEL L3
  MOVL  $20, AX
  CALL  factorial.factorial(SB)
  MOVQ  AX, R9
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
  ADDQ  $8, SP
  POPQ  R15
  POPQ  R14
  POPQ  R13
  POPQ  R12
  RET
LABEL L4
  LEAQ  site.3(SB), AX
  JMP   rt.fault(SB)

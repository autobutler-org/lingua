TEXT many_args.digits(SB)
  LEAQ  -208(SP), R11
  CMPQ  R11, rt.stack_limit(SB)
  JCS   L1
  PUSHQ BP
  MOVQ  SP, BP
  SUBQ  $192, SP
  MOVQ  $10, AX
  MOVQ  AX, -8(BP)
  MOVQ  16(BP), AX
  MOVQ  -8(BP), CX
  IMULQ CX, AX
  JOS   L2
  MOVQ  AX, -16(BP)
  MOVQ  -16(BP), AX
  MOVQ  24(BP), CX
  ADDQ  CX, AX
  JOS   L3
  MOVQ  AX, -24(BP)
  MOVQ  $10, AX
  MOVQ  AX, -32(BP)
  MOVQ  -24(BP), AX
  MOVQ  -32(BP), CX
  IMULQ CX, AX
  JOS   L4
  MOVQ  AX, -40(BP)
  MOVQ  -40(BP), AX
  MOVQ  32(BP), CX
  ADDQ  CX, AX
  JOS   L5
  MOVQ  AX, -48(BP)
  MOVQ  $10, AX
  MOVQ  AX, -56(BP)
  MOVQ  -48(BP), AX
  MOVQ  -56(BP), CX
  IMULQ CX, AX
  JOS   L6
  MOVQ  AX, -64(BP)
  MOVQ  -64(BP), AX
  MOVQ  40(BP), CX
  ADDQ  CX, AX
  JOS   L7
  MOVQ  AX, -72(BP)
  MOVQ  -72(BP), AX
  MOVQ  AX, -80(BP)
  MOVQ  $10, AX
  MOVQ  AX, -88(BP)
  MOVQ  -80(BP), AX
  MOVQ  -88(BP), CX
  IMULQ CX, AX
  JOS   L8
  MOVQ  AX, -96(BP)
  MOVQ  -96(BP), AX
  MOVQ  48(BP), CX
  ADDQ  CX, AX
  JOS   L9
  MOVQ  AX, -104(BP)
  MOVQ  $10, AX
  MOVQ  AX, -112(BP)
  MOVQ  -104(BP), AX
  MOVQ  -112(BP), CX
  IMULQ CX, AX
  JOS   L10
  MOVQ  AX, -120(BP)
  MOVQ  -120(BP), AX
  MOVQ  56(BP), CX
  ADDQ  CX, AX
  JOS   L11
  MOVQ  AX, -128(BP)
  MOVQ  $10, AX
  MOVQ  AX, -136(BP)
  MOVQ  -128(BP), AX
  MOVQ  -136(BP), CX
  IMULQ CX, AX
  JOS   L12
  MOVQ  AX, -144(BP)
  MOVQ  -144(BP), AX
  MOVQ  64(BP), CX
  ADDQ  CX, AX
  JOS   L13
  MOVQ  AX, -152(BP)
  MOVQ  $10, AX
  MOVQ  AX, -160(BP)
  MOVQ  -152(BP), AX
  MOVQ  -160(BP), CX
  IMULQ CX, AX
  JOS   L14
  MOVQ  AX, -168(BP)
  MOVQ  -168(BP), AX
  MOVQ  72(BP), CX
  ADDQ  CX, AX
  JOS   L15
  MOVQ  AX, -176(BP)
  MOVQ  -176(BP), AX
  MOVQ  AX, 80(BP)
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
  LEAQ  site.2(SB), AX
  JMP   rt.fault(SB)
LABEL L4
  LEAQ  site.3(SB), AX
  JMP   rt.fault(SB)
LABEL L5
  LEAQ  site.4(SB), AX
  JMP   rt.fault(SB)
LABEL L6
  LEAQ  site.5(SB), AX
  JMP   rt.fault(SB)
LABEL L7
  LEAQ  site.6(SB), AX
  JMP   rt.fault(SB)
LABEL L8
  LEAQ  site.7(SB), AX
  JMP   rt.fault(SB)
LABEL L9
  LEAQ  site.8(SB), AX
  JMP   rt.fault(SB)
LABEL L10
  LEAQ  site.9(SB), AX
  JMP   rt.fault(SB)
LABEL L11
  LEAQ  site.10(SB), AX
  JMP   rt.fault(SB)
LABEL L12
  LEAQ  site.11(SB), AX
  JMP   rt.fault(SB)
LABEL L13
  LEAQ  site.12(SB), AX
  JMP   rt.fault(SB)
LABEL L14
  LEAQ  site.13(SB), AX
  JMP   rt.fault(SB)
LABEL L15
  LEAQ  site.14(SB), AX
  JMP   rt.fault(SB)

TEXT many_args.backward(SB)
  LEAQ  -96(SP), R11
  CMPQ  R11, rt.stack_limit(SB)
  JCS   L1
  PUSHQ BP
  MOVQ  SP, BP
  SUBQ  $80, SP
  MOVQ  72(BP), AX
  MOVQ  AX, -8(BP)
  MOVQ  64(BP), AX
  MOVQ  AX, -16(BP)
  MOVQ  56(BP), AX
  MOVQ  AX, -24(BP)
  MOVQ  48(BP), AX
  MOVQ  AX, -32(BP)
  MOVQ  40(BP), AX
  MOVQ  AX, -40(BP)
  MOVQ  32(BP), AX
  MOVQ  AX, -48(BP)
  MOVQ  24(BP), AX
  MOVQ  AX, -56(BP)
  MOVQ  16(BP), AX
  MOVQ  AX, -64(BP)
  MOVQ  -8(BP), AX
  MOVQ  AX, 16(BP)
  MOVQ  -16(BP), AX
  MOVQ  AX, 24(BP)
  MOVQ  -24(BP), AX
  MOVQ  AX, 32(BP)
  MOVQ  -32(BP), AX
  MOVQ  AX, 40(BP)
  MOVQ  -40(BP), AX
  MOVQ  AX, 48(BP)
  MOVQ  -48(BP), AX
  MOVQ  AX, 56(BP)
  MOVQ  -56(BP), AX
  MOVQ  AX, 64(BP)
  MOVQ  -64(BP), AX
  MOVQ  AX, 72(BP)
  MOVQ  BP, SP
  POPQ  BP
  JMP   many_args.digits(SB)
LABEL L1
  LEAQ  site.15(SB), AX
  JMP   rt.fault(SB)

TEXT many_args.narrow(SB)
  LEAQ  -144(SP), R11
  CMPQ  R11, rt.stack_limit(SB)
  JCS   L1
  PUSHQ BP
  MOVQ  SP, BP
  SUBQ  $128, SP
  MOVQ  $0, AX
  MOVQ  AX, -8(BP)
  LEAQ  str.0(SB), AX
  MOVQ  AX, -16(BP)
  MOVQ  $24, AX
  MOVQ  AX, -24(BP)
  MOVQ  -24(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.alloc(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -32(BP)
  MOVQ  $2, AX
  MOVQ  AX, -40(BP)
  MOVQ  -32(BP), AX
  MOVQ  -40(BP), CX
  MOVQ  CX, 0(AX)
  MOVQ  -32(BP), AX
  MOVQ  24(BP), CX
  MOVQ  CX, 8(AX)
  MOVQ  -32(BP), AX
  MOVQ  -16(BP), CX
  MOVQ  CX, 16(AX)
  MOVQ  -32(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.text_concat(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -48(BP)
  LEAQ  str.1(SB), AX
  MOVQ  AX, -56(BP)
  LEAQ  str.2(SB), AX
  MOVQ  AX, -64(BP)
  MOVQ  16(BP), AX
  MOVQ  AX, -72(BP)
  MOVQ  -8(BP), AX
  MOVQ  AX, -80(BP)
  MOVQ  -48(BP), AX
  MOVQ  AX, -88(BP)
  MOVQ  -56(BP), AX
  MOVQ  AX, -96(BP)
  MOVQ  -64(BP), AX
  MOVQ  AX, -104(BP)
  MOVQ  -72(BP), AX
  MOVQ  AX, 16(BP)
  MOVQ  -80(BP), AX
  MOVQ  AX, 24(BP)
  MOVQ  -88(BP), AX
  MOVQ  AX, 32(BP)
  MOVQ  -96(BP), AX
  MOVQ  AX, 40(BP)
  MOVQ  -104(BP), AX
  MOVQ  AX, 48(BP)
  MOVQ  BP, SP
  POPQ  BP
  JMP   many_args.wide(SB)
LABEL L1
  LEAQ  site.16(SB), AX
  JMP   rt.fault(SB)

TEXT many_args.wide(SB)
  LEAQ  -176(SP), R11
  CMPQ  R11, rt.stack_limit(SB)
  JCS   L4
  PUSHQ BP
  MOVQ  SP, BP
  SUBQ  $160, SP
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
  LEAQ  str.3(SB), AX
  MOVQ  AX, -32(BP)
  MOVQ  24(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.int_to_text(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -40(BP)
  MOVQ  $48, AX
  MOVQ  AX, -48(BP)
  MOVQ  -48(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.alloc(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -56(BP)
  MOVQ  $5, AX
  MOVQ  AX, -64(BP)
  MOVQ  -56(BP), AX
  MOVQ  -64(BP), CX
  MOVQ  CX, 0(AX)
  MOVQ  -56(BP), AX
  MOVQ  32(BP), CX
  MOVQ  CX, 8(AX)
  MOVQ  -56(BP), AX
  MOVQ  -24(BP), CX
  MOVQ  CX, 16(AX)
  MOVQ  -56(BP), AX
  MOVQ  40(BP), CX
  MOVQ  CX, 24(AX)
  MOVQ  -56(BP), AX
  MOVQ  -32(BP), CX
  MOVQ  CX, 32(AX)
  MOVQ  -56(BP), AX
  MOVQ  -40(BP), CX
  MOVQ  CX, 40(AX)
  MOVQ  -56(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.text_concat(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -72(BP)
  MOVQ  -72(BP), AX
  MOVQ  AX, 56(BP)
  MOVQ  BP, SP
  POPQ  BP
  RET
LABEL L2
  JMP   L3
LABEL L3
  MOVQ  24(BP), AX
  MOVQ  16(BP), CX
  ADDQ  CX, AX
  JOS   L5
  MOVQ  AX, -80(BP)
  MOVQ  -80(BP), AX
  MOVQ  AX, -88(BP)
  MOVQ  $1, AX
  MOVQ  AX, -96(BP)
  MOVQ  16(BP), AX
  MOVQ  -96(BP), CX
  SUBQ  CX, AX
  JOS   L6
  MOVQ  AX, -104(BP)
  MOVQ  -104(BP), AX
  MOVQ  AX, -112(BP)
  MOVQ  -112(BP), AX
  MOVQ  AX, -120(BP)
  MOVQ  40(BP), AX
  MOVQ  AX, -128(BP)
  MOVQ  32(BP), AX
  MOVQ  AX, -136(BP)
  MOVQ  -88(BP), AX
  MOVQ  AX, -144(BP)
  MOVQ  -120(BP), AX
  MOVQ  AX, 16(BP)
  MOVQ  -128(BP), AX
  MOVQ  AX, 24(BP)
  MOVQ  -136(BP), AX
  MOVQ  AX, 32(BP)
  MOVQ  -144(BP), AX
  MOVQ  AX, 40(BP)
  MOVQ  BP, SP
  POPQ  BP
  JMP   many_args.swap(SB)
LABEL L4
  LEAQ  site.17(SB), AX
  JMP   rt.fault(SB)
LABEL L5
  LEAQ  site.18(SB), AX
  JMP   rt.fault(SB)
LABEL L6
  LEAQ  site.19(SB), AX
  JMP   rt.fault(SB)

TEXT many_args.swap(SB)
  LEAQ  -64(SP), R11
  CMPQ  R11, rt.stack_limit(SB)
  JCS   L1
  PUSHQ BP
  MOVQ  SP, BP
  SUBQ  $48, SP
  MOVQ  16(BP), AX
  MOVQ  AX, -8(BP)
  MOVQ  40(BP), AX
  MOVQ  AX, -16(BP)
  MOVQ  32(BP), AX
  MOVQ  AX, -24(BP)
  MOVQ  24(BP), AX
  MOVQ  AX, -32(BP)
  MOVQ  32(BP), AX
  MOVQ  AX, -40(BP)
  MOVQ  -8(BP), AX
  MOVQ  AX, 16(BP)
  MOVQ  -16(BP), AX
  MOVQ  AX, 24(BP)
  MOVQ  -24(BP), AX
  MOVQ  AX, 32(BP)
  MOVQ  -32(BP), AX
  MOVQ  AX, 40(BP)
  MOVQ  -40(BP), AX
  MOVQ  AX, 48(BP)
  MOVQ  BP, SP
  POPQ  BP
  JMP   many_args.wide(SB)
LABEL L1
  LEAQ  site.20(SB), AX
  JMP   rt.fault(SB)

TEXT many_args.spread(SB)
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
  MOVQ  24(BP), AX
  MOVQ  AX, 80(BP)
  MOVQ  BP, SP
  POPQ  BP
  RET
LABEL L2
  JMP   L3
LABEL L3
  MOVQ  $1, AX
  MOVQ  AX, -24(BP)
  MOVQ  $2, AX
  MOVQ  AX, -32(BP)
  MOVQ  $3, AX
  MOVQ  AX, -40(BP)
  MOVQ  $4, AX
  MOVQ  AX, -48(BP)
  MOVQ  $5, AX
  MOVQ  AX, -56(BP)
  MOVQ  $6, AX
  MOVQ  AX, -64(BP)
  MOVQ  24(BP), AX
  MOVQ  AX, -72(BP)
  MOVQ  -24(BP), AX
  MOVQ  AX, -80(BP)
  MOVQ  -32(BP), AX
  MOVQ  AX, -88(BP)
  MOVQ  -40(BP), AX
  MOVQ  AX, -96(BP)
  MOVQ  -48(BP), AX
  MOVQ  AX, -104(BP)
  MOVQ  -56(BP), AX
  MOVQ  AX, -112(BP)
  MOVQ  -64(BP), AX
  MOVQ  AX, -120(BP)
  MOVQ  16(BP), AX
  MOVQ  AX, -128(BP)
  MOVQ  -72(BP), AX
  MOVQ  AX, 16(BP)
  MOVQ  -80(BP), AX
  MOVQ  AX, 24(BP)
  MOVQ  -88(BP), AX
  MOVQ  AX, 32(BP)
  MOVQ  -96(BP), AX
  MOVQ  AX, 40(BP)
  MOVQ  -104(BP), AX
  MOVQ  AX, 48(BP)
  MOVQ  -112(BP), AX
  MOVQ  AX, 56(BP)
  MOVQ  -120(BP), AX
  MOVQ  AX, 64(BP)
  MOVQ  -128(BP), AX
  MOVQ  AX, 72(BP)
  MOVQ  BP, SP
  POPQ  BP
  JMP   many_args.gather(SB)
LABEL L4
  LEAQ  site.21(SB), AX
  JMP   rt.fault(SB)

TEXT many_args.gather(SB)
  LEAQ  -112(SP), R11
  CMPQ  R11, rt.stack_limit(SB)
  JCS   L1
  PUSHQ BP
  MOVQ  SP, BP
  SUBQ  $96, SP
  MOVQ  $1, AX
  MOVQ  AX, -8(BP)
  MOVQ  72(BP), AX
  MOVQ  -8(BP), CX
  SUBQ  CX, AX
  JOS   L2
  MOVQ  AX, -16(BP)
  MOVQ  16(BP), AX
  MOVQ  24(BP), CX
  ADDQ  CX, AX
  JOS   L3
  MOVQ  AX, -24(BP)
  MOVQ  -24(BP), AX
  MOVQ  32(BP), CX
  ADDQ  CX, AX
  JOS   L4
  MOVQ  AX, -32(BP)
  MOVQ  -32(BP), AX
  MOVQ  40(BP), CX
  ADDQ  CX, AX
  JOS   L5
  MOVQ  AX, -40(BP)
  MOVQ  -40(BP), AX
  MOVQ  48(BP), CX
  ADDQ  CX, AX
  JOS   L6
  MOVQ  AX, -48(BP)
  MOVQ  -48(BP), AX
  MOVQ  56(BP), CX
  ADDQ  CX, AX
  JOS   L7
  MOVQ  AX, -56(BP)
  MOVQ  -56(BP), AX
  MOVQ  64(BP), CX
  ADDQ  CX, AX
  JOS   L8
  MOVQ  AX, -64(BP)
  MOVQ  -16(BP), AX
  MOVQ  AX, -72(BP)
  MOVQ  -64(BP), AX
  MOVQ  AX, -80(BP)
  MOVQ  -72(BP), AX
  MOVQ  AX, 16(BP)
  MOVQ  -80(BP), AX
  MOVQ  AX, 24(BP)
  MOVQ  BP, SP
  POPQ  BP
  JMP   many_args.spread(SB)
LABEL L1
  LEAQ  site.22(SB), AX
  JMP   rt.fault(SB)
LABEL L2
  LEAQ  site.23(SB), AX
  JMP   rt.fault(SB)
LABEL L3
  LEAQ  site.24(SB), AX
  JMP   rt.fault(SB)
LABEL L4
  LEAQ  site.25(SB), AX
  JMP   rt.fault(SB)
LABEL L5
  LEAQ  site.26(SB), AX
  JMP   rt.fault(SB)
LABEL L6
  LEAQ  site.27(SB), AX
  JMP   rt.fault(SB)
LABEL L7
  LEAQ  site.28(SB), AX
  JMP   rt.fault(SB)
LABEL L8
  LEAQ  site.29(SB), AX
  JMP   rt.fault(SB)

TEXT many_args.main(SB)
  LEAQ  -672(SP), R11
  CMPQ  R11, rt.stack_limit(SB)
  JCS   L4
  PUSHQ BP
  MOVQ  SP, BP
  SUBQ  $656, SP
  MOVQ  $1, AX
  MOVQ  AX, -8(BP)
  MOVQ  $2, AX
  MOVQ  AX, -16(BP)
  MOVQ  $3, AX
  MOVQ  AX, -24(BP)
  MOVQ  $4, AX
  MOVQ  AX, -32(BP)
  MOVQ  $5, AX
  MOVQ  AX, -40(BP)
  MOVQ  $6, AX
  MOVQ  AX, -48(BP)
  MOVQ  $7, AX
  MOVQ  AX, -56(BP)
  MOVQ  $8, AX
  MOVQ  AX, -64(BP)
  MOVQ  -8(BP), AX
  MOVQ  AX, 0(SP)
  MOVQ  -16(BP), AX
  MOVQ  AX, 8(SP)
  MOVQ  -24(BP), AX
  MOVQ  AX, 16(SP)
  MOVQ  -32(BP), AX
  MOVQ  AX, 24(SP)
  MOVQ  -40(BP), AX
  MOVQ  AX, 32(SP)
  MOVQ  -48(BP), AX
  MOVQ  AX, 40(SP)
  MOVQ  -56(BP), AX
  MOVQ  AX, 48(SP)
  MOVQ  -64(BP), AX
  MOVQ  AX, 56(SP)
  CALL  many_args.digits(SB)
  MOVQ  64(SP), AX
  MOVQ  AX, -72(BP)
  MOVQ  -72(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.int_to_text(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -80(BP)
  MOVQ  $16, AX
  MOVQ  AX, -88(BP)
  MOVQ  -88(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.alloc(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -96(BP)
  MOVQ  $1, AX
  MOVQ  AX, -104(BP)
  MOVQ  -96(BP), AX
  MOVQ  -104(BP), CX
  MOVQ  CX, 0(AX)
  MOVQ  -96(BP), AX
  MOVQ  -80(BP), CX
  MOVQ  CX, 8(AX)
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
  MOVQ  $1, AX
  MOVQ  AX, -128(BP)
  MOVQ  $2, AX
  MOVQ  AX, -136(BP)
  MOVQ  $3, AX
  MOVQ  AX, -144(BP)
  MOVQ  $4, AX
  MOVQ  AX, -152(BP)
  MOVQ  $5, AX
  MOVQ  AX, -160(BP)
  MOVQ  $6, AX
  MOVQ  AX, -168(BP)
  MOVQ  $7, AX
  MOVQ  AX, -176(BP)
  MOVQ  $8, AX
  MOVQ  AX, -184(BP)
  MOVQ  -128(BP), AX
  MOVQ  AX, 0(SP)
  MOVQ  -136(BP), AX
  MOVQ  AX, 8(SP)
  MOVQ  -144(BP), AX
  MOVQ  AX, 16(SP)
  MOVQ  -152(BP), AX
  MOVQ  AX, 24(SP)
  MOVQ  -160(BP), AX
  MOVQ  AX, 32(SP)
  MOVQ  -168(BP), AX
  MOVQ  AX, 40(SP)
  MOVQ  -176(BP), AX
  MOVQ  AX, 48(SP)
  MOVQ  -184(BP), AX
  MOVQ  AX, 56(SP)
  CALL  many_args.backward(SB)
  MOVQ  64(SP), AX
  MOVQ  AX, -192(BP)
  MOVQ  -192(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.int_to_text(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -200(BP)
  MOVQ  $16, AX
  MOVQ  AX, -208(BP)
  MOVQ  -208(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.alloc(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -216(BP)
  MOVQ  $1, AX
  MOVQ  AX, -224(BP)
  MOVQ  -216(BP), AX
  MOVQ  -224(BP), CX
  MOVQ  CX, 0(AX)
  MOVQ  -216(BP), AX
  MOVQ  -200(BP), CX
  MOVQ  CX, 8(AX)
  MOVQ  -216(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.text_concat(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -232(BP)
  MOVQ  -232(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.log(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -240(BP)
  MOVQ  $300000, AX
  MOVQ  AX, -248(BP)
  LEAQ  str.4(SB), AX
  MOVQ  AX, -256(BP)
  MOVQ  $0, AX
  MOVQ  AX, -264(BP)
  MOVQ  -248(BP), AX
  MOVQ  AX, 0(SP)
  MOVQ  -256(BP), AX
  MOVQ  AX, 8(SP)
  MOVQ  -264(BP), AX
  MOVQ  AX, 16(SP)
  MOVQ  -264(BP), AX
  MOVQ  AX, 24(SP)
  MOVQ  -264(BP), AX
  MOVQ  AX, 32(SP)
  CALL  many_args.narrow(SB)
  MOVQ  40(SP), AX
  MOVQ  AX, -272(BP)
  MOVQ  -272(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.log(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -280(BP)
  MOVQ  $300000, AX
  MOVQ  AX, -288(BP)
  MOVQ  $0, AX
  MOVQ  AX, -296(BP)
  MOVQ  $0, AX
  MOVQ  AX, -304(BP)
  MOVQ  -288(BP), AX
  MOVQ  AX, 0(SP)
  MOVQ  -296(BP), AX
  MOVQ  AX, 8(SP)
  MOVQ  -304(BP), AX
  MOVQ  AX, 16(SP)
  MOVQ  -304(BP), AX
  MOVQ  AX, 24(SP)
  MOVQ  -304(BP), AX
  MOVQ  AX, 32(SP)
  MOVQ  -304(BP), AX
  MOVQ  AX, 40(SP)
  MOVQ  -304(BP), AX
  MOVQ  AX, 48(SP)
  MOVQ  -304(BP), AX
  MOVQ  AX, 56(SP)
  CALL  many_args.spread(SB)
  MOVQ  64(SP), AX
  MOVQ  AX, -312(BP)
  MOVQ  -312(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.int_to_text(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -320(BP)
  MOVQ  $16, AX
  MOVQ  AX, -328(BP)
  MOVQ  -328(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.alloc(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -336(BP)
  MOVQ  $1, AX
  MOVQ  AX, -344(BP)
  MOVQ  -336(BP), AX
  MOVQ  -344(BP), CX
  MOVQ  CX, 0(AX)
  MOVQ  -336(BP), AX
  MOVQ  -320(BP), CX
  MOVQ  CX, 8(AX)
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
  MOVQ  $0, AX
  MOVQ  AX, -368(BP)
  MOVQ  -368(BP), AX
  MOVQ  AX, -376(BP)
  MOVQ  $0, AX
  MOVQ  AX, -384(BP)
  MOVQ  $5, AX
  MOVQ  AX, -392(BP)
  MOVQ  -392(BP), AX
  MOVQ  AX, -400(BP)
  MOVQ  -384(BP), AX
  MOVQ  AX, -408(BP)
  JMP   L1
LABEL L1
  MOVQ  -408(BP), AX
  MOVQ  -400(BP), CX
  CMPQ  AX, CX
  SETLT AX
  MOVBQZX AX, AX
  MOVQ  AX, -416(BP)
  MOVQ  -416(BP), AX
  TESTQ AX, AX
  JNE   L2
  JMP   L3
LABEL L2
  MOVQ  -408(BP), AX
  MOVQ  AX, -424(BP)
  MOVQ  $0, AX
  MOVQ  AX, -432(BP)
  MOVQ  $0, AX
  MOVQ  AX, -440(BP)
  MOVQ  $0, AX
  MOVQ  AX, -448(BP)
  MOVQ  $0, AX
  MOVQ  AX, -456(BP)
  MOVQ  $0, AX
  MOVQ  AX, -464(BP)
  MOVQ  $0, AX
  MOVQ  AX, -472(BP)
  MOVQ  -432(BP), AX
  MOVQ  AX, 0(SP)
  MOVQ  -440(BP), AX
  MOVQ  AX, 8(SP)
  MOVQ  -448(BP), AX
  MOVQ  AX, 16(SP)
  MOVQ  -456(BP), AX
  MOVQ  AX, 24(SP)
  MOVQ  -464(BP), AX
  MOVQ  AX, 32(SP)
  MOVQ  -472(BP), AX
  MOVQ  AX, 40(SP)
  MOVQ  -424(BP), AX
  MOVQ  AX, 48(SP)
  MOVQ  -376(BP), AX
  MOVQ  AX, 56(SP)
  CALL  many_args.digits(SB)
  MOVQ  64(SP), AX
  MOVQ  AX, -480(BP)
  MOVQ  -480(BP), AX
  MOVQ  AX, -488(BP)
  MOVQ  -376(BP), AX
  MOVQ  -488(BP), CX
  ADDQ  CX, AX
  JOS   L5
  MOVQ  AX, -496(BP)
  MOVQ  $9, AX
  MOVQ  AX, -504(BP)
  MOVQ  -504(BP), AX
  MOVQ  -424(BP), CX
  IMULQ CX, AX
  JOS   L6
  MOVQ  AX, -512(BP)
  MOVQ  -496(BP), AX
  MOVQ  -512(BP), CX
  SUBQ  CX, AX
  JOS   L7
  MOVQ  AX, -520(BP)
  MOVQ  -520(BP), AX
  MOVQ  AX, -376(BP)
  MOVQ  $1, AX
  MOVQ  AX, -528(BP)
  MOVQ  -408(BP), AX
  MOVQ  -528(BP), CX
  ADDQ  CX, AX
  MOVQ  AX, -408(BP)
  JMP   L1
LABEL L3
  MOVQ  -376(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.int_to_text(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -536(BP)
  MOVQ  $16, AX
  MOVQ  AX, -544(BP)
  MOVQ  -544(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.alloc(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -552(BP)
  MOVQ  $1, AX
  MOVQ  AX, -560(BP)
  MOVQ  -552(BP), AX
  MOVQ  -560(BP), CX
  MOVQ  CX, 0(AX)
  MOVQ  -552(BP), AX
  MOVQ  -536(BP), CX
  MOVQ  CX, 8(AX)
  MOVQ  -552(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.text_concat(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -568(BP)
  MOVQ  -568(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.log(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -576(BP)
  MOVQ  $0, AX
  MOVQ  AX, -584(BP)
  MOVQ  -584(BP), AX
  MOVQ  AX, 16(BP)
  MOVQ  BP, SP
  POPQ  BP
  RET
LABEL L4
  LEAQ  site.30(SB), AX
  JMP   rt.fault(SB)
LABEL L5
  LEAQ  site.31(SB), AX
  JMP   rt.fault(SB)
LABEL L6
  LEAQ  site.32(SB), AX
  JMP   rt.fault(SB)
LABEL L7
  LEAQ  site.33(SB), AX
  JMP   rt.fault(SB)

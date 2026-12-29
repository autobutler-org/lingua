TEXT bytes.main(SB)
  LEAQ  -624(SP), R11
  CMPQ  R11, rt.stack_limit(SB)
  JCS   L12
  PUSHQ BP
  MOVQ  SP, BP
  SUBQ  $608, SP
  LEAQ  str.0(SB), AX
  MOVQ  AX, -8(BP)
  LEAQ  str.1(SB), AX
  MOVQ  AX, -16(BP)
  LEAQ  str.2(SB), AX
  MOVQ  AX, -24(BP)
  MOVQ  $32, AX
  MOVQ  AX, -32(BP)
  MOVQ  -32(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.alloc(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -40(BP)
  MOVQ  $3, AX
  MOVQ  AX, -48(BP)
  MOVQ  -40(BP), AX
  MOVQ  -48(BP), CX
  MOVQ  CX, 0(AX)
  MOVQ  -40(BP), AX
  MOVQ  -8(BP), CX
  MOVQ  CX, 8(AX)
  MOVQ  -40(BP), AX
  MOVQ  -16(BP), CX
  MOVQ  CX, 16(AX)
  MOVQ  -40(BP), AX
  MOVQ  -24(BP), CX
  MOVQ  CX, 24(AX)
  MOVQ  -40(BP), AX
  MOVQ  AX, -56(BP)
  MOVQ  -56(BP), AX
  MOVQ  0(AX), AX
  MOVQ  AX, -64(BP)
  MOVQ  $0, AX
  MOVQ  AX, -72(BP)
  MOVQ  -72(BP), AX
  MOVQ  AX, -80(BP)
  JMP   L1
LABEL L1
  MOVQ  -80(BP), AX
  MOVQ  -64(BP), CX
  CMPQ  AX, CX
  SETLT AX
  MOVBQZX AX, AX
  MOVQ  AX, -88(BP)
  MOVQ  -88(BP), AX
  TESTQ AX, AX
  JNE   L2
  JMP   L3
LABEL L2
  MOVQ  $3, AX
  MOVQ  AX, -96(BP)
  MOVQ  -80(BP), AX
  MOVQ  -96(BP), CX
  SHLQ  CX, AX
  MOVQ  AX, -104(BP)
  MOVQ  -56(BP), AX
  MOVQ  -104(BP), CX
  ADDQ  CX, AX
  MOVQ  AX, -112(BP)
  MOVQ  -112(BP), AX
  MOVQ  8(AX), AX
  MOVQ  AX, -120(BP)
  MOVQ  -120(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.bytes(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -128(BP)
  MOVQ  -128(BP), AX
  MOVQ  0(AX), AX
  MOVQ  AX, -136(BP)
  MOVQ  -136(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.int_to_text(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -144(BP)
  MOVQ  $16, AX
  MOVQ  AX, -152(BP)
  MOVQ  -152(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.alloc(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -160(BP)
  MOVQ  $1, AX
  MOVQ  AX, -168(BP)
  MOVQ  -160(BP), AX
  MOVQ  -168(BP), CX
  MOVQ  CX, 0(AX)
  MOVQ  -160(BP), AX
  MOVQ  -144(BP), CX
  MOVQ  CX, 8(AX)
  MOVQ  -160(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.text_concat(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -176(BP)
  MOVQ  -176(BP), AX
  MOVQ  AX, -184(BP)
  MOVQ  $0, AX
  MOVQ  AX, -192(BP)
  MOVQ  -192(BP), AX
  MOVQ  AX, -200(BP)
  MOVQ  -120(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.bytes(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -208(BP)
  MOVQ  -208(BP), AX
  MOVQ  AX, -216(BP)
  MOVQ  -216(BP), AX
  MOVQ  0(AX), AX
  MOVQ  AX, -224(BP)
  MOVQ  $0, AX
  MOVQ  AX, -232(BP)
  MOVQ  -232(BP), AX
  MOVQ  AX, -240(BP)
  JMP   L4
LABEL L3
  LEAQ  str.5(SB), AX
  MOVQ  AX, -424(BP)
  MOVQ  -424(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.bytes(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -432(BP)
  MOVQ  $0, AX
  MOVQ  AX, -440(BP)
  MOVQ  -432(BP), AX
  MOVQ  AX, 0(SP)
  MOVQ  -440(BP), AX
  MOVQ  AX, 8(SP)
  CALL  rt.list_index(SB)
  MOVQ  16(SP), AX
  MOVQ  AX, -448(BP)
  MOVQ  -448(BP), AX
  MOVQ  0(AX), AX
  MOVQ  AX, -456(BP)
  MOVQ  $0, AX
  MOVQ  AX, -464(BP)
  MOVQ  -456(BP), AX
  MOVQ  -464(BP), CX
  CMPQ  AX, CX
  SETEQ AX
  MOVBQZX AX, AX
  MOVQ  AX, -472(BP)
  MOVQ  -472(BP), AX
  TESTQ AX, AX
  JNE   L9
  JMP   L8
LABEL L4
  MOVQ  -240(BP), AX
  MOVQ  -224(BP), CX
  CMPQ  AX, CX
  SETLT AX
  MOVBQZX AX, AX
  MOVQ  AX, -248(BP)
  MOVQ  -248(BP), AX
  TESTQ AX, AX
  JNE   L5
  JMP   L6
LABEL L5
  MOVQ  $3, AX
  MOVQ  AX, -256(BP)
  MOVQ  -240(BP), AX
  MOVQ  -256(BP), CX
  SHLQ  CX, AX
  MOVQ  AX, -264(BP)
  MOVQ  -216(BP), AX
  MOVQ  -264(BP), CX
  ADDQ  CX, AX
  MOVQ  AX, -272(BP)
  MOVQ  -272(BP), AX
  MOVQ  8(AX), AX
  MOVQ  AX, -280(BP)
  LEAQ  str.3(SB), AX
  MOVQ  AX, -288(BP)
  MOVQ  -280(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.int_to_text(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -296(BP)
  MOVQ  $32, AX
  MOVQ  AX, -304(BP)
  MOVQ  -304(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.alloc(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -312(BP)
  MOVQ  $3, AX
  MOVQ  AX, -320(BP)
  MOVQ  -312(BP), AX
  MOVQ  -320(BP), CX
  MOVQ  CX, 0(AX)
  MOVQ  -312(BP), AX
  MOVQ  -184(BP), CX
  MOVQ  CX, 8(AX)
  MOVQ  -312(BP), AX
  MOVQ  -288(BP), CX
  MOVQ  CX, 16(AX)
  MOVQ  -312(BP), AX
  MOVQ  -296(BP), CX
  MOVQ  CX, 24(AX)
  MOVQ  -312(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.text_concat(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -328(BP)
  MOVQ  -328(BP), AX
  MOVQ  AX, -184(BP)
  MOVQ  -200(BP), AX
  MOVQ  -280(BP), CX
  ADDQ  CX, AX
  JOS   L13
  MOVQ  AX, -336(BP)
  MOVQ  -336(BP), AX
  MOVQ  AX, -200(BP)
  MOVQ  $1, AX
  MOVQ  AX, -344(BP)
  MOVQ  -240(BP), AX
  MOVQ  -344(BP), CX
  ADDQ  CX, AX
  MOVQ  AX, -240(BP)
  JMP   L4
LABEL L6
  LEAQ  str.4(SB), AX
  MOVQ  AX, -352(BP)
  MOVQ  -200(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.int_to_text(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -360(BP)
  MOVQ  $32, AX
  MOVQ  AX, -368(BP)
  MOVQ  -368(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.alloc(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -376(BP)
  MOVQ  $3, AX
  MOVQ  AX, -384(BP)
  MOVQ  -376(BP), AX
  MOVQ  -384(BP), CX
  MOVQ  CX, 0(AX)
  MOVQ  -376(BP), AX
  MOVQ  -184(BP), CX
  MOVQ  CX, 8(AX)
  MOVQ  -376(BP), AX
  MOVQ  -352(BP), CX
  MOVQ  CX, 16(AX)
  MOVQ  -376(BP), AX
  MOVQ  -360(BP), CX
  MOVQ  CX, 24(AX)
  MOVQ  -376(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.text_concat(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -392(BP)
  MOVQ  -392(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.log(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -400(BP)
  MOVQ  $1, AX
  MOVQ  AX, -408(BP)
  MOVQ  -80(BP), AX
  MOVQ  -408(BP), CX
  ADDQ  CX, AX
  MOVQ  AX, -80(BP)
  JMP   L1
LABEL L7
  MOVQ  -416(BP), AX
  MOVQ  AX, -528(BP)
  MOVQ  -528(BP), AX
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
LABEL L8
  MOVQ  -448(BP), AX
  MOVQ  0(AX), AX
  MOVQ  AX, -496(BP)
  MOVQ  $1, AX
  MOVQ  AX, -504(BP)
  MOVQ  -496(BP), AX
  MOVQ  -504(BP), CX
  CMPQ  AX, CX
  SETEQ AX
  MOVBQZX AX, AX
  MOVQ  AX, -512(BP)
  MOVQ  -512(BP), AX
  TESTQ AX, AX
  JNE   L11
  JMP   L10
LABEL L9
  MOVQ  -448(BP), AX
  MOVQ  8(AX), AX
  MOVQ  AX, -480(BP)
  MOVQ  -480(BP), AX
  MOVQ  AX, -488(BP)
  MOVQ  -488(BP), AX
  MOVQ  AX, -416(BP)
  JMP   L7
LABEL L10
  LEAQ  site.3(SB), AX
  JMP   rt.fault(SB)
LABEL L11
  MOVQ  -448(BP), AX
  MOVQ  8(AX), AX
  MOVQ  AX, -520(BP)
  LEAQ  site.2(SB), AX
  JMP   rt.fault(SB)
LABEL L12
  LEAQ  site.0(SB), AX
  JMP   rt.fault(SB)
LABEL L13
  LEAQ  site.1(SB), AX
  JMP   rt.fault(SB)

TEXT starts_ends_with.show(SB)
  LEAQ  -48(SP), R11
  CMPQ  R11, rt.stack_limit(SB)
  JCS   L4
  PUSHQ BP
  MOVQ  SP, BP
  SUBQ  $32, SP
  MOVQ  16(BP), AX
  TESTQ AX, AX
  JNE   L1
  JMP   L2
LABEL L1
  LEAQ  str.0(SB), AX
  MOVQ  AX, -8(BP)
  MOVQ  -8(BP), AX
  MOVQ  AX, 24(BP)
  MOVQ  BP, SP
  POPQ  BP
  RET
LABEL L2
  JMP   L3
LABEL L3
  LEAQ  str.1(SB), AX
  MOVQ  AX, -16(BP)
  MOVQ  -16(BP), AX
  MOVQ  AX, 24(BP)
  MOVQ  BP, SP
  POPQ  BP
  RET
LABEL L4
  LEAQ  site.0(SB), AX
  JMP   rt.fault(SB)

TEXT starts_ends_with.main(SB)
  LEAQ  -736(SP), R11
  CMPQ  R11, rt.stack_limit(SB)
  JCS   L1
  PUSHQ BP
  MOVQ  SP, BP
  SUBQ  $720, SP
  LEAQ  str.2(SB), AX
  MOVQ  AX, -8(BP)
  LEAQ  str.3(SB), AX
  MOVQ  AX, -16(BP)
  MOVQ  -8(BP), AX
  MOVQ  AX, 0(SP)
  MOVQ  -16(BP), AX
  MOVQ  AX, 8(SP)
  CALL  rt.starts_with(SB)
  MOVQ  16(SP), AX
  MOVQ  AX, -24(BP)
  MOVQ  -24(BP), AX
  MOVQ  AX, 0(SP)
  CALL  starts_ends_with.show(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -32(BP)
  MOVQ  -32(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.log(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -40(BP)
  LEAQ  str.2(SB), AX
  MOVQ  AX, -48(BP)
  LEAQ  str.4(SB), AX
  MOVQ  AX, -56(BP)
  MOVQ  -48(BP), AX
  MOVQ  AX, 0(SP)
  MOVQ  -56(BP), AX
  MOVQ  AX, 8(SP)
  CALL  rt.starts_with(SB)
  MOVQ  16(SP), AX
  MOVQ  AX, -64(BP)
  MOVQ  -64(BP), AX
  MOVQ  AX, 0(SP)
  CALL  starts_ends_with.show(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -72(BP)
  MOVQ  -72(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.log(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -80(BP)
  LEAQ  str.5(SB), AX
  MOVQ  AX, -88(BP)
  LEAQ  str.6(SB), AX
  MOVQ  AX, -96(BP)
  MOVQ  -88(BP), AX
  MOVQ  AX, 0(SP)
  MOVQ  -96(BP), AX
  MOVQ  AX, 8(SP)
  CALL  rt.starts_with(SB)
  MOVQ  16(SP), AX
  MOVQ  AX, -104(BP)
  MOVQ  -104(BP), AX
  MOVQ  AX, 0(SP)
  CALL  starts_ends_with.show(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -112(BP)
  MOVQ  -112(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.log(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -120(BP)
  LEAQ  str.5(SB), AX
  MOVQ  AX, -128(BP)
  LEAQ  str.7(SB), AX
  MOVQ  AX, -136(BP)
  MOVQ  -128(BP), AX
  MOVQ  AX, 0(SP)
  MOVQ  -136(BP), AX
  MOVQ  AX, 8(SP)
  CALL  rt.starts_with(SB)
  MOVQ  16(SP), AX
  MOVQ  AX, -144(BP)
  MOVQ  -144(BP), AX
  MOVQ  AX, 0(SP)
  CALL  starts_ends_with.show(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -152(BP)
  MOVQ  -152(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.log(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -160(BP)
  LEAQ  str.8(SB), AX
  MOVQ  AX, -168(BP)
  LEAQ  str.9(SB), AX
  MOVQ  AX, -176(BP)
  MOVQ  -168(BP), AX
  MOVQ  AX, 0(SP)
  MOVQ  -176(BP), AX
  MOVQ  AX, 8(SP)
  CALL  rt.starts_with(SB)
  MOVQ  16(SP), AX
  MOVQ  AX, -184(BP)
  MOVQ  -184(BP), AX
  MOVQ  AX, 0(SP)
  CALL  starts_ends_with.show(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -192(BP)
  MOVQ  -192(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.log(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -200(BP)
  LEAQ  str.9(SB), AX
  MOVQ  AX, -208(BP)
  LEAQ  str.9(SB), AX
  MOVQ  AX, -216(BP)
  MOVQ  -208(BP), AX
  MOVQ  AX, 0(SP)
  MOVQ  -216(BP), AX
  MOVQ  AX, 8(SP)
  CALL  rt.starts_with(SB)
  MOVQ  16(SP), AX
  MOVQ  AX, -224(BP)
  MOVQ  -224(BP), AX
  MOVQ  AX, 0(SP)
  CALL  starts_ends_with.show(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -232(BP)
  MOVQ  -232(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.log(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -240(BP)
  LEAQ  str.9(SB), AX
  MOVQ  AX, -248(BP)
  LEAQ  str.10(SB), AX
  MOVQ  AX, -256(BP)
  MOVQ  -248(BP), AX
  MOVQ  AX, 0(SP)
  MOVQ  -256(BP), AX
  MOVQ  AX, 8(SP)
  CALL  rt.starts_with(SB)
  MOVQ  16(SP), AX
  MOVQ  AX, -264(BP)
  MOVQ  -264(BP), AX
  MOVQ  AX, 0(SP)
  CALL  starts_ends_with.show(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -272(BP)
  MOVQ  -272(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.log(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -280(BP)
  LEAQ  str.10(SB), AX
  MOVQ  AX, -288(BP)
  LEAQ  str.10(SB), AX
  MOVQ  AX, -296(BP)
  MOVQ  -288(BP), AX
  MOVQ  AX, 0(SP)
  MOVQ  -296(BP), AX
  MOVQ  AX, 8(SP)
  CALL  rt.starts_with(SB)
  MOVQ  16(SP), AX
  MOVQ  AX, -304(BP)
  MOVQ  -304(BP), AX
  MOVQ  AX, 0(SP)
  CALL  starts_ends_with.show(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -312(BP)
  MOVQ  -312(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.log(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -320(BP)
  LEAQ  str.2(SB), AX
  MOVQ  AX, -328(BP)
  LEAQ  str.11(SB), AX
  MOVQ  AX, -336(BP)
  MOVQ  -328(BP), AX
  MOVQ  AX, 0(SP)
  MOVQ  -336(BP), AX
  MOVQ  AX, 8(SP)
  CALL  rt.ends_with(SB)
  MOVQ  16(SP), AX
  MOVQ  AX, -344(BP)
  MOVQ  -344(BP), AX
  MOVQ  AX, 0(SP)
  CALL  starts_ends_with.show(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -352(BP)
  MOVQ  -352(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.log(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -360(BP)
  LEAQ  str.2(SB), AX
  MOVQ  AX, -368(BP)
  LEAQ  str.4(SB), AX
  MOVQ  AX, -376(BP)
  MOVQ  -368(BP), AX
  MOVQ  AX, 0(SP)
  MOVQ  -376(BP), AX
  MOVQ  AX, 8(SP)
  CALL  rt.ends_with(SB)
  MOVQ  16(SP), AX
  MOVQ  AX, -384(BP)
  MOVQ  -384(BP), AX
  MOVQ  AX, 0(SP)
  CALL  starts_ends_with.show(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -392(BP)
  MOVQ  -392(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.log(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -400(BP)
  LEAQ  str.12(SB), AX
  MOVQ  AX, -408(BP)
  LEAQ  str.6(SB), AX
  MOVQ  AX, -416(BP)
  MOVQ  -408(BP), AX
  MOVQ  AX, 0(SP)
  MOVQ  -416(BP), AX
  MOVQ  AX, 8(SP)
  CALL  rt.ends_with(SB)
  MOVQ  16(SP), AX
  MOVQ  AX, -424(BP)
  MOVQ  -424(BP), AX
  MOVQ  AX, 0(SP)
  CALL  starts_ends_with.show(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -432(BP)
  MOVQ  -432(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.log(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -440(BP)
  LEAQ  str.12(SB), AX
  MOVQ  AX, -448(BP)
  LEAQ  str.7(SB), AX
  MOVQ  AX, -456(BP)
  MOVQ  -448(BP), AX
  MOVQ  AX, 0(SP)
  MOVQ  -456(BP), AX
  MOVQ  AX, 8(SP)
  CALL  rt.ends_with(SB)
  MOVQ  16(SP), AX
  MOVQ  AX, -464(BP)
  MOVQ  -464(BP), AX
  MOVQ  AX, 0(SP)
  CALL  starts_ends_with.show(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -472(BP)
  MOVQ  -472(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.log(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -480(BP)
  LEAQ  str.13(SB), AX
  MOVQ  AX, -488(BP)
  LEAQ  str.9(SB), AX
  MOVQ  AX, -496(BP)
  MOVQ  -488(BP), AX
  MOVQ  AX, 0(SP)
  MOVQ  -496(BP), AX
  MOVQ  AX, 8(SP)
  CALL  rt.ends_with(SB)
  MOVQ  16(SP), AX
  MOVQ  AX, -504(BP)
  MOVQ  -504(BP), AX
  MOVQ  AX, 0(SP)
  CALL  starts_ends_with.show(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -512(BP)
  MOVQ  -512(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.log(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -520(BP)
  LEAQ  str.9(SB), AX
  MOVQ  AX, -528(BP)
  LEAQ  str.9(SB), AX
  MOVQ  AX, -536(BP)
  MOVQ  -528(BP), AX
  MOVQ  AX, 0(SP)
  MOVQ  -536(BP), AX
  MOVQ  AX, 8(SP)
  CALL  rt.ends_with(SB)
  MOVQ  16(SP), AX
  MOVQ  AX, -544(BP)
  MOVQ  -544(BP), AX
  MOVQ  AX, 0(SP)
  CALL  starts_ends_with.show(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -552(BP)
  MOVQ  -552(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.log(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -560(BP)
  LEAQ  str.9(SB), AX
  MOVQ  AX, -568(BP)
  LEAQ  str.10(SB), AX
  MOVQ  AX, -576(BP)
  MOVQ  -568(BP), AX
  MOVQ  AX, 0(SP)
  MOVQ  -576(BP), AX
  MOVQ  AX, 8(SP)
  CALL  rt.ends_with(SB)
  MOVQ  16(SP), AX
  MOVQ  AX, -584(BP)
  MOVQ  -584(BP), AX
  MOVQ  AX, 0(SP)
  CALL  starts_ends_with.show(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -592(BP)
  MOVQ  -592(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.log(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -600(BP)
  LEAQ  str.10(SB), AX
  MOVQ  AX, -608(BP)
  LEAQ  str.10(SB), AX
  MOVQ  AX, -616(BP)
  MOVQ  -608(BP), AX
  MOVQ  AX, 0(SP)
  MOVQ  -616(BP), AX
  MOVQ  AX, 8(SP)
  CALL  rt.ends_with(SB)
  MOVQ  16(SP), AX
  MOVQ  AX, -624(BP)
  MOVQ  -624(BP), AX
  MOVQ  AX, 0(SP)
  CALL  starts_ends_with.show(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -632(BP)
  MOVQ  -632(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.log(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -640(BP)
  LEAQ  str.14(SB), AX
  MOVQ  AX, -648(BP)
  MOVQ  -648(BP), AX
  MOVQ  AX, -656(BP)
  LEAQ  str.15(SB), AX
  MOVQ  AX, -664(BP)
  MOVQ  -664(BP), AX
  MOVQ  AX, 0(SP)
  MOVQ  -656(BP), AX
  MOVQ  AX, 8(SP)
  CALL  rt.ends_with(SB)
  MOVQ  16(SP), AX
  MOVQ  AX, -672(BP)
  MOVQ  -672(BP), AX
  MOVQ  AX, 0(SP)
  CALL  starts_ends_with.show(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -680(BP)
  MOVQ  -680(BP), AX
  MOVQ  AX, 0(SP)
  CALL  rt.log(SB)
  MOVQ  8(SP), AX
  MOVQ  AX, -688(BP)
  MOVQ  $0, AX
  MOVQ  AX, -696(BP)
  MOVQ  -696(BP), AX
  MOVQ  AX, 16(BP)
  MOVQ  BP, SP
  POPQ  BP
  RET
LABEL L1
  LEAQ  site.1(SB), AX
  JMP   rt.fault(SB)

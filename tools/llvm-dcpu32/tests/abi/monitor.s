; Reset code supplies an assembly function pointer in A to the LLVM entry.
LI SP,0x300000
ADDI SP,SP,-16
LI A,probe
LI EX,ENTRY_ADDR
JALR L,EX,0
LI Y,0xffff2004
STW A,[Y]
HALT
; For probe(tag, wide, tail, callback, init, small, short_value), slot 1 is unused.
probe:
LI Y,33
BNE A,Y,bad
LI Y,0x55667788
BNE C,Y,bad
LI Y,0x11223344
BNE X,Y,bad
LDW Y,[SP+16]
LI Z,12
BNE Y,Z,bad
ANDI Y,SP,15
BNE Y,ZERO,bad
LDW Y,[SP+28]
LI Z,-12
BNE Y,Z,bad
LDW Y,[SP+32]
LI Z,48879
BNE Y,Z,bad
; Save nested call state above the callback argument area.
LDW Y,[SP+20]
LDW Z,[SP+24]
ADDI SP,SP,-48
STW L,[SP+32]
STW Z,[SP+36]
LI A,89
LI C,0xffffffff
LI X,0x100
LI Z,2
STW Z,[SP+16]
JALR L,Y,0
LI Z,1
BNE A,Z,inner_bad
LI Z,0x101
BNE B,Z,inner_bad
; sret passes a buffer in A and returns the identical address in A.
ADDI A,SP,24
LI B,97
LDW Z,[SP+36]
JALR L,Z,0
ADDI Z,SP,24
BNE A,Z,inner_bad
LDW Y,[SP+24]
LI Z,97
BNE Y,Z,inner_bad
LDW Y,[SP+28]
LI Z,42
BNE Y,Z,inner_bad
LDW L,[SP+32]
ADDI SP,SP,48
; Return a distinct 64-bit value in B:A.
LI A,0x1999befd
LI B,0x50
RET
inner_bad:
LDW L,[SP+32]
ADDI SP,SP,48
bad:
LI A,0
LI B,0
RET

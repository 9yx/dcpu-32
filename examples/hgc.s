; Programs the GB101 CRTC and draws directly into all four graphics banks.
LA B,0xffff4000
LI A,1
STW A,[B+0x3c] ; 3BF: enable graphics
LI A,2
STW A,[B+0x20] ; 3B8: graphics with output disabled

LA I,crtc
LI J,0
LI X,12
load_crtc:
    STW J,[B+0x10]
    LDBU A,[I]
    STW A,[B+0x14]
    ADDI I,I,1
    ADDI J,J,1
    BNE J,X,load_crtc

LA I,0xfffe0000
LI A,255
LI C,128
LI J,0
LI X,87
sides:
    STB A,[I]
    STB A,[I+89]
    STB A,[I+0x2000]
    STB A,[I+0x2059]
    LA Y,0x4000
    ADD Y,I,Y
    STB A,[Y]
    STB A,[Y+89]
    STB A,[Y+0x2000]
    STB A,[Y+0x2059]

    ; A dot in each scanline forms a diagonal across the interleaved banks.
    ADD Z,I,J
    STB C,[Z+1]
    ADDI C,ZERO,32
    STB C,[Z+0x2001]
    LA Y,0x4000
    ADD Z,Z,Y
    ADDI C,ZERO,8
    STB C,[Z+1]
    ADDI C,ZERO,2
    STB C,[Z+0x2001]
    ADDI C,ZERO,128
    ADDI I,I,90
    ADDI J,J,1
    BNE J,X,sides

LA I,0xfffe0000
LA Y,0xfffe7e3c
LI X,90
border_top_bottom:
    STB A,[I]
    STB A,[Y]
    ADDI I,I,1
    ADDI Y,Y,1
    ADDI X,X,-1
    BNE X,ZERO,border_top_bottom

LI A,10
STW A,[B+0x20] ; enable output
HALT

crtc:
.byte 0x35,0x2d,0x2e,7,0x5b,2,0x57,0x57,2,3,0,0

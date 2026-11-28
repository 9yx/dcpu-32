.text
.globl _start
.globl readback
_start:
    ; The standard application stack is 64 KiB. Supply this test's own stack,
    ; initially aligned to 16 bytes and intentionally misaligned to 64.
    LA R8, stack_end
    ADDI R8,R8,-16
    SET SP,R8
    LI R10,0x513
    LI R9,0x888
    LI I,0x355
    ADDI SP,SP,-32
    LI A,2
    LI B,0
    LI C,0
    LI X,0
    LI EX,63
    STW EX,[SP+16]
    CALL frame_check
    LI EX,65
    BNE A,EX,fail
    LI A,333
    LI EX,65
    STW EX,[SP+16]
    CALL dynamic_check
    ADDI SP,SP,32
    BNE R8,SP,fail
    LA EX,stack_end
    ADDI EX,EX,-16
    BNE EX,R8,fail
    LI EX,0x513
    BNE EX,R10,fail
    LI EX,0x888
    BNE EX,R9,fail
    LI EX,0x355
    BNE EX,I,fail
    LI EX,65
    BNE A,EX,fail
    JMP done
fail:
    LI A,33
done:
    SET B,A
    LI EX,1
    SYS
    LI EX,0
    SYS

readback:
    ANDI C,A,63
    BNE C,ZERO,fail
    ADD B,A,B
    LDW A,[B]
    RET

.bss
.balign 64
.space 200000
stack_end:

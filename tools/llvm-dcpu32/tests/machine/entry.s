.text
.globl _start
.globl readback
.globl frame_is_current
.globl clobber_volatile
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
    LI EX,65
    BNE A,EX,fail
    CALL leaf_frame_address
    BGEU A,SP,fail
    ANDI B,A,15
    BNE B,ZERO,fail
    LA B,test_stack
    BLTU A,B,fail
    CALL leaf_return_address
resume_leaf:
    LA EX,resume_leaf
    BNE A,EX,fail
    SET A,ZERO
    CALL nested_return_address
resume_single:
    LA EX,resume_single
    BNE A,EX,fail
    LI A,1
    CALL nested_return_address
resume_double:
    LA EX,resume_double
    BNE A,EX,fail
    CALL unavailable_addresses
    LI EX,1
    BNE A,EX,fail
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
    LI A,65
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

frame_is_current:
    BNE A,R10,fail
    BGEU B,A,fail
    LI A,1
    RET

clobber_volatile:
    SET A,ZERO
    SET B,ZERO
    SET C,ZERO
    SET X,ZERO
    SET Y,ZERO
    SET Z,ZERO
    SET EX,ZERO
    RET

.bss
.balign 64
test_stack:
.space 200000
stack_end:

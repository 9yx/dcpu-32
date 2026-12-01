; Measure one 64 KiB fill, including boot and a byte of result output.
.text
.globl _start
_start:
    ADDI SP, SP, -16
    LA A, buffer
    LI B, 0x123456a5
    LI C, 65536
    CALL memset
    LA B, buffer
    BNE A, B, fail
    LI C, 0xa5a5a5a5
    LDW X, [B]
    BNE X, C, fail
    LI Y, 65532
    ADD B, B, Y
    LDW X, [B]
    BNE X, C, fail
    LDW X, [B+4]
    BNE X, ZERO, fail
    ADDI EX, ZERO, 1
    ADDI B, ZERO, 77
    SYS
fail:
    SET EX, ZERO
    SYS

.bss
.p2align 4
buffer:
    .space 65540

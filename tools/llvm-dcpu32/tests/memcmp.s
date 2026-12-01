; Measure one 64 KiB equality comparison, including boot and a byte of output.
.text
.globl _start
_start:
    ADDI SP, SP, -16
    LA A, left_buffer
    LA B, right_buffer
    LI C, 65536
    CALL memcmp
    BNE A, ZERO, fail
    ADDI EX, ZERO, 1
    ADDI B, ZERO, 67
    SYS
fail:
    SET EX, ZERO
    SYS

.bss
.p2align 4
left_buffer:
    .space 65536
right_buffer:
    .space 65536

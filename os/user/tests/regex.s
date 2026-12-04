.text
.globl _start
_start:
    ADDI SP, SP, -32
    LA A, compiled
    LA B, pattern
    LI C, 1
    CALL regcomp
    BNE A, ZERO, fail
    LA X, compiled
    LDW A, [X]
    LI B, 2
    BNE A, B, fail

    LA A, compiled
    LA B, subject
    LI C, 4
    LA X, spans
    STW ZERO, [SP+16] ; fifth argument: eflags
    CALL regexec
    BNE A, ZERO, fail
    LA I, spans
    LA J, expected
    LI C, 8
check:
    LDW A, [I]
    LDW B, [J]
    BNE A, B, fail
    ADDI I, I, 4
    ADDI J, J, 4
    ADDI C, C, -1
    BNE C, ZERO, check

    LA A, compiled
    LA B, missing
    SET C, ZERO
    SET X, ZERO
    STW ZERO, [SP+16]
    CALL regexec
    LI B, 1
    BNE A, B, fail

    LI A, 1
    SET B, ZERO
    LA C, buffer
    LI X, 4
    CALL regerror
    LI B, 9
    BNE A, B, fail
    LA X, buffer
    LDW A, [X]
    LI B, 0x00206f4e
    BNE A, B, fail

    CALL __dcpu_errno_location
    SET I, A
    LI A, 37
    STW A, [I]
    LA A, compiled
    CALL regfree
    LDW A, [I]
    LI B, 37
    BNE A, B, fail

    LI A, 1
    LA B, success
    LI C, 13
    CALL write
    SET A, ZERO
    CALL _Exit
fail:
    LI A, 1
    CALL _Exit

.data
.p2align 2
compiled:
    .long 0, 0
spans:
    .long 0, 0, 0, 0, 0, 0, 0, 0
buffer:
    .long 0

.section .rodata
.p2align 2
expected:
    .long 0, 3, 0, 2, 2, 3, -1, -1
pattern:
    .asciz "(.*?)(c)"
subject:
    .asciz "abc abc"
missing:
    .asciz "abba"
success:
    .ascii "regex ABI ok\n"

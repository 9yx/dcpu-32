; Independent ILP32 caller linked only to the C archive and DCPU runtime.
.text
.globl _start
.type _start,@function
_start:
    ADDI SP, SP, -16
    CALL getpid
    LI B, 1
    BNE A, B, fail
    LI A, -1
    SET B, ZERO
    SET C, ZERO
    CALL write
    LI B, -1
    BNE A, B, fail
    CALL __dcpu_errno_location
    LDW C, [A]
    LI B, 9
    BNE C, B, fail
    LI A, 1
    CALL dup
    BNE A, ZERO, fail
    LI A, 1
    CALL close
    BNE A, ZERO, fail
    LI A, 1
    SET B, ZERO
    SET C, ZERO
    CALL write
    LI B, -1
    BNE A, B, fail
    SET A, ZERO
    LI B, 2
    CALL dup2
    LI B, 2
    BNE A, B, fail
    SET A, ZERO
    CALL close
    BNE A, ZERO, fail
    LI A, 2
    LA B, passed
    LI C, 9
    CALL write
    LI B, 9
    BNE A, B, fail
    SET A, ZERO
    JMP done
fail:
    LI A, 1
done:
    SET EX, ZERO
    SYS
.size _start, .-_start
.section .rodata
passed:
    .ascii "C ABI ok\n"

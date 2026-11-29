; The ABI caller runs against both ordinary POSIX and 9P system images.
.text
.globl _start
_start:
    ADDI SP, SP, -48
    LI I, 19
    LA A, jump_env
    CALL setjmp
    BNE A, ZERO, no_mask_resume
    LI A, 8192 ; SIGALRM
    STW A, [SP+28]
    LI A, 2 ; SIG_SETMASK
    ADDI B, SP, 28
    SET C, ZERO
    CALL sigprocmask
    BNE A, ZERO, fail
    LI I, 99
    LA A, jump_env
    SET B, ZERO
    CALL longjmp
    JMP fail
no_mask_resume:
    LI B, 1
    BNE A, B, fail
    LI A, 19
    BNE A, I, fail
    CALL query_mask
    LI B, 8192
    BNE A, B, fail

    LA A, alt_stack
    STW A, [SP+16]
    LI A, 8192
    STW A, [SP+20]
    STW ZERO, [SP+24]
    ADDI A, SP, 16
    SET B, ZERO
    CALL sigaltstack
    BNE A, ZERO, fail
    LI A, 11 ; SIGSEGV
    LA B, fault_action
    SET C, ZERO
    CALL sigaction
    BNE A, ZERO, fail
    LI A, 10 ; SIGUSR1
    LA B, nested_action
    SET C, ZERO
    CALL sigaction
    BNE A, ZERO, fail
    LI A, 12 ; SIGUSR2
    LA B, resume_action
    SET C, ZERO
    CALL sigaction
    BNE A, ZERO, fail

    SET I, SP
    LI J, 31
    LI R8, 82
    LI R9, 93
    LI R10, 104
    LA A, jump_env
    LI B, 1
    CALL sigsetjmp
    BNE A, ZERO, fault_resume
    LI I, 99
    LI J, 99
    LI R8, 99
    LI R9, 99
    LI R10, 99
    LI A, 0x60000000
    LDW A, [A] ; precise user page fault
    JMP fail
fault_resume:
    LI B, 73
    BNE A, B, fail
    BNE SP, I, fail
    LI A, 31
    BNE A, J, fail
    LI A, 82
    BNE A, R8, fail
    LI A, 93
    BNE A, R9, fail
    LI A, 104
    BNE A, R10, fail
    CALL query_mask
    LI B, 8192
    BNE A, B, fail
    LA A, resumed
    LDW A, [A]
    LI B, 1
    BNE A, B, fail
    SET A, ZERO
    ADDI B, SP, 16
    CALL sigaltstack
    BNE A, ZERO, fail
    LDW A, [SP+24]
    BNE A, ZERO, fail
    LI EX, 23 ; SIGRETURN rejects an already-unwound handler context.
    SYS
    LI A, 22
    BNE B, A, fail

    LI A, 1
    LA B, passed
    LI C, 8
    CALL write
    LI B, 8
    BNE A, B, fail
    SET A, ZERO
    JMP done

query_mask:
    ADDI SP, SP, -32
    STW L, [SP+16]
    LI A, 2
    SET B, ZERO
    ADDI C, SP, 20
    CALL sigprocmask
    BNE A, ZERO, fail
    LDW A, [SP+20]
    LDW L, [SP+16]
    ADDI SP, SP, 32
    RET

fault_handler:
    ADDI SP, SP, -16
    LI A, 12 ; Blocked by this handler's action until siglongjmp.
    CALL raise
    BNE A, ZERO, fail
    LI A, 10
    CALL raise
    JMP fail
nested_handler:
    ADDI SP, SP, -16
    LA A, jump_env
    LI B, 73
    CALL siglongjmp
    JMP fail
resume_handler:
    LA A, resumed
    LI B, 1
    STW B, [A]
    RET

fail:
    LI A, 1
done:
    SET EX, ZERO
    SYS

.section .rodata
.balign 4
fault_action:
    .long fault_handler, 2048, 64 ; mask SIGUSR2 and use the alternate stack
nested_action:
    .long nested_handler, 0, 64
resume_action:
    .long resume_handler, 0, 0
passed:
    .ascii "jump ok\n"

.bss
.balign 16
alt_stack:
    .space 8192
jump_env:
    .space 44
resumed:
    .space 4

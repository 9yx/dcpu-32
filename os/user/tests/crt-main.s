; Independent C ABI main linked with the guest startup and C archives.
.text
.globl main
.type main,@function
main:
    ANDI C, SP, 15
    BNE C, ZERO, fail
    ADDI SP, SP, -64
    STW L, [SP+60]
    STW I, [SP+56]
    STW J, [SP+52]
    SET I, B
    BEQ I, ZERO, fail
    LA C, environ
    LDW C, [C]
    BEQ C, ZERO, fail
    BNE A, ZERO, from_exec

    LDW X, [I]
    BNE X, ZERO, fail
    LDW X, [C]
    BNE X, ZERO, fail
    LA A, path_name
    CALL getenv
    BNE A, ZERO, fail
    LA A, boot_handler
    CALL atexit
    BNE A, ZERO, fail
    CALL fork
    BEQ A, ZERO, exec_child
    SET J, A
    ADDI B, SP, 16
    SET C, ZERO
    CALL waitpid
    BNE A, J, fail
    LDW A, [SP+16]
    LI B, 18688 ; 73 << 8
    BNE A, B, fail

    CALL fork
    BEQ A, ZERO, immediate_child
    SET J, A
    ADDI B, SP, 16
    SET C, ZERO
    CALL waitpid
    BNE A, J, fail
    LDW A, [SP+16]
    LI B, 1280 ; 5 << 8
    BNE A, B, fail
    SET A, ZERO
    JMP return_from_main

exec_child:
    LA A, program_name
    STW A, [SP+20]
    LA A, first_arg
    STW A, [SP+24]
    STW ZERO, [SP+28]
    LA A, marker_env
    STW A, [SP+32]
    LA A, path_env
    STW A, [SP+36]
    LA A, empty_env
    STW A, [SP+40]
    STW ZERO, [SP+44]
    LA A, path
    ADDI B, SP, 20
    ADDI C, SP, 32
    CALL execve
    JMP fail

immediate_child:
    LI A, 5
    CALL _Exit

from_exec:
    LI X, 2
    BNE A, X, fail
    LDW X, [I+8]
    BNE X, ZERO, fail
    LDW X, [I]
    LDBU X, [X]
    LI A, 112 ; 'p'
    BNE X, A, fail
    LDW X, [C+12]
    BNE X, ZERO, fail
    LDW J, [C]
    ADDI J, J, 6 ; address of value after START=
    LA A, marker
    CALL getenv
    BNE A, J, fail
    LDBU A, [A]
    LI B, 103 ; 'g'
    BNE A, B, fail
    LA A, marker_prefix
    CALL getenv
    BNE A, ZERO, fail
    LA A, empty_name
    CALL getenv
    BEQ A, ZERO, fail
    LDBU A, [A]
    BNE A, ZERO, fail

    LDW A, [I+4]
    LDBU A, [A]
    LI B, 121 ; 'y'
    BEQ A, B, register_handlers
    LI B, 120 ; 'x'
    BNE A, B, fail
    LA A, second_arg
    STW A, [I+4]
    LA A, binary_name
    SET B, I
    CALL execvp
    JMP fail

register_handlers:
    LA A, first_handler
    CALL atexit
    BNE A, ZERO, fail
    LA A, later_handler
    CALL atexit
    BNE A, ZERO, fail
    LI J, 30
fill:
    LA A, count_handler
    CALL atexit
    BNE A, ZERO, fail
    ADDI J, J, -1
    BNE J, ZERO, fill
    LA A, count_handler
    CALL atexit
    BEQ A, ZERO, fail
    LI A, 73
return_from_main:
    LDW J, [SP+52]
    LDW I, [SP+56]
    LDW L, [SP+60]
    ADDI SP, SP, 64
    RET
.size main, .-main

count_handler:
    LA B, callback_count
    LDW A, [B]
    ADDI A, A, 1
    STW A, [B]
    RET

later_handler:
    LA B, callback_count
    LDW A, [B]
    LI C, 30
    BNE A, C, fail
    LA A, count_handler
    ; Tail call atexit using the caller's argument home area.
    JMP atexit

first_handler:
    LA B, callback_count
    LDW A, [B]
    LI C, 31
    BNE A, C, fail
    LI A, 1
    LA B, callbacks_ok
    LI C, 13
    JMP write

boot_handler:
    LI A, 1
    LA B, boot_ok
    LI C, 7
    JMP write

fail:
    ADDI SP, SP, -16
    LI A, 79
    CALL _Exit

.section .rodata
path:          .asciz "/bin/crt-test"
binary_name:   .asciz "crt-test"
program_name:  .asciz "p"
first_arg:     .asciz "x"
second_arg:    .asciz "y"
path_name:     .asciz "PATH"
path_env:      .asciz "PATH=/bin"
marker:        .asciz "START"
marker_prefix: .asciz "STAR"
marker_env:    .asciz "START=guest"
empty_name:    .asciz "EMPTY"
empty_env:     .asciz "EMPTY="
callbacks_ok:  .ascii "callbacks ok\n"
boot_ok:       .ascii "crt ok\n"

.bss
.balign 4
callback_count: .zero 4

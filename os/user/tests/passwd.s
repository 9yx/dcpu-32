; Check the C ABI with caller-owned and library-owned records.
.text
.globl _start
_start:
    ADDI SP, SP, -32
    CALL __dcpu_errno_location
    SET I, A
    LI A, 33
    STW A, [I]
    LA R8, pwd
    LA R9, buffer
    LA R10, result
    STW R10, [SP+16] ; fifth argument for each reentrant lookup

    LA A, alice
    SET B, R8
    SET C, R9
    LI X, 34
    CALL getpwnam_r
    BNE A, ZERO, fail
    LDW A, [R10]
    BNE A, R8, fail
    LDW A, [R8]
    BNE A, R9, fail
    LA B, alice
    CALL check_string
    LDW A, [R8+4]
    LA B, password
    CALL check_string
    LDW A, [R8+8]
    LI B, 1000
    BNE A, B, fail
    LDW A, [R8+12]
    LI B, 10
    BNE A, B, fail
    LDW A, [R8+16]
    LA B, gecos
    CALL check_string
    LDW A, [R8+20]
    LA B, home
    CALL check_string
    LDW A, [R8+24]
    LA B, shell
    CALL check_string

    LI A, 1000
    SET B, R8
    SET C, R9
    LI X, 33
    CALL getpwuid_r
    LI B, 34 ; ERANGE
    BNE A, B, fail
    LDW A, [R10]
    BNE A, ZERO, fail
    LI A, 1000
    SET B, R8
    SET C, R9
    LI X, 34
    CALL getpwuid_r
    BNE A, ZERO, fail
    LDW A, [R10]
    BNE A, R8, fail

    LI A, 9999
    SET B, R8
    SET C, ZERO
    SET X, ZERO
    CALL getpwuid_r
    BNE A, ZERO, fail
    LDW A, [R10]
    BNE A, ZERO, fail
    LDW A, [I]
    LI B, 33
    BNE A, B, fail

    LI A, 2000 ; forces growth of the library buffer
    CALL getpwuid
    BEQ A, ZERO, fail
    LDW A, [A]
    CALL getpwnam ; the name points into the previous result
    BEQ A, ZERO, fail
    LDW A, [A+8]
    LI B, 2000
    BNE A, B, fail
    LI A, 9999
    CALL getpwuid
    BNE A, ZERO, fail
    LDW A, [I]
    LI B, 33
    BNE A, B, fail

    ; The first record crosses the reader's block and triggers buffer growth.
    CALL getpwent
    BEQ A, ZERO, fail
    LDW A, [A+8]
    LI B, 2000
    BNE A, B, fail

    LA A, alice
    CALL getpwnam
    BEQ A, ZERO, fail
    CALL getpwent
    BEQ A, ZERO, fail
    LDW A, [A+8]
    LI B, 1000
    BNE A, B, fail
    CALL getpwent
    BNE A, ZERO, fail
    CALL getpwent
    BNE A, ZERO, fail
    CALL setpwent
    LDW A, [I]
    LI B, 33
    BNE A, B, fail
    CALL getpwent
    BEQ A, ZERO, fail
    LDW A, [A+8]
    LI B, 2000
    BNE A, B, fail
    CALL endpwent
    LDW A, [I]
    LI B, 33
    BNE A, B, fail
    CALL getpwent
    BEQ A, ZERO, fail
    LDW A, [A+8]
    LI B, 2000
    BNE A, B, fail
    CALL endpwent

    LI A, 1000
    CALL setuid
    BNE A, ZERO, fail
    LA A, alice
    SET B, R8
    SET C, R9
    LI X, 34
    STW R8, [R10]
    CALL getpwnam_r
    LI B, 13 ; EACCES from the guest namespace
    BNE A, B, fail
    LDW A, [R10]
    BNE A, ZERO, fail
    LDW A, [I]
    LI B, 33
    BNE A, B, fail
    LA A, alice
    CALL getpwnam
    BNE A, ZERO, fail
    LDW A, [I]
    LI B, 13
    BNE A, B, fail
    LI A, 33
    STW A, [I]
    CALL setpwent
    LDW A, [I]
    LI B, 13
    BNE A, B, fail

    LI A, 1
    LA B, success
    LI C, 10
    CALL write
    SET A, ZERO
    CALL _Exit

check_string:
    ADDI SP, SP, -32
    STW L, [SP+28]
    CALL strcmp
    BNE A, ZERO, fail
    LDW L, [SP+28]
    ADDI SP, SP, 32
    RET
fail:
    LI A, 1
    CALL _Exit

.bss
.p2align 2
pwd: .space 28
result: .space 4
buffer: .space 34

.section .rodata
alice: .asciz "alice"
password: .asciz "x"
gecos: .asciz "Alice"
home: .asciz "/home/alice"
shell: .asciz "/bin/sh"
success: .ascii "passwd ok\n"

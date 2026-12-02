; Check member-table alignment and the public C calling convention.
.text
.globl _start
_start:
    ADDI SP, SP, -32
    LA R8, group
    LA R9, buffer
    ADDI R9, R9, 1
    LA R10, result
    STW R10, [SP+16] ; fifth argument
    CALL __dcpu_errno_location
    SET I, A
    LI A, 33
    STW A, [I]

    LA A, staff
    SET B, R8
    SET C, R9
    LI X, 31
    CALL getgrnam_r
    BNE A, ZERO, fail
    LDW A, [R10]
    BNE A, R8, fail
    LDW A, [R8]
    BNE A, R9, fail
    LA B, staff
    CALL check_string
    LDW A, [R8+4]
    LA B, password
    CALL check_string
    LDW A, [R8+8]
    LI B, 18
    BNE A, B, fail
    LDW J, [R8+12]
    ADDI A, R9, 19 ; 18 bytes of strings and one byte of padding
    BNE J, A, fail
    LDW A, [J]
    LA B, alice
    CALL check_string
    LDW A, [J+4]
    LA B, bob
    CALL check_string
    LDW A, [J+8]
    BNE A, ZERO, fail

    LI A, 18
    SET B, R8
    SET C, R9
    LI X, 30
    CALL getgrgid_r
    LI B, 34 ; ERANGE
    BNE A, B, fail
    LDW A, [R10]
    BNE A, ZERO, fail

    LI A, 21
    SET B, R8
    SET C, R9
    LI X, 11
    CALL getgrgid_r
    BNE A, ZERO, fail
    LDW A, [R10]
    BNE A, R8, fail
    LDW J, [R8+12]
    ADDI A, R9, 7
    BNE J, A, fail
    LDW A, [J]
    BNE A, ZERO, fail

    LI A, 9999
    SET B, R8
    SET C, ZERO
    SET X, ZERO
    CALL getgrgid_r
    BNE A, ZERO, fail
    LDW A, [R10]
    BNE A, ZERO, fail
    LDW A, [I]
    LI B, 33
    BNE A, B, fail

    LI A, 42 ; forces growth of the library-owned buffer
    CALL getgrgid
    BEQ A, ZERO, fail
    LDW A, [A]
    CALL getgrnam ; name belongs to previous result
    BEQ A, ZERO, fail
    LDW A, [A+8]
    LI B, 42
    BNE A, B, fail

    CALL setgrent
    LDW A, [I]
    LI B, 33
    BNE A, B, fail
    CALL getgrent
    BEQ A, ZERO, fail
    LDW A, [A+8]
    LI B, 42
    BNE A, B, fail
    CALL getgrent
    BEQ A, ZERO, fail
    LDW B, [A+8]
    LI C, 18
    BNE B, C, fail
    LDW J, [A+12]
    LDW A, [J]
    LA B, alice
    CALL check_string
    LDW A, [J+4]
    LA B, bob
    CALL check_string
    LDW A, [J+8]
    BNE A, ZERO, fail

    CALL getgrent
    BEQ A, ZERO, fail
    LDW B, [A+8]
    LI C, 21
    BNE B, C, fail
    LDW J, [A+12]
    LDW A, [J]
    BNE A, ZERO, fail
    CALL getgrent
    BNE A, ZERO, fail
    LDW A, [I]
    LI B, 33
    BNE A, B, fail
    CALL endgrent
    LDW A, [I]
    LI B, 33
    BNE A, B, fail
    CALL getgrent
    BEQ A, ZERO, fail
    LDW A, [A+8]
    LI B, 42
    BNE A, B, fail
    CALL endgrent

    LI A, 1000
    CALL setuid
    BNE A, ZERO, fail
    LA A, staff
    CALL getgrnam
    BNE A, ZERO, fail
    LDW A, [I]
    LI B, 13 ; EACCES
    BNE A, B, fail
    LI A, 33
    STW A, [I]
    CALL getgrent
    BNE A, ZERO, fail
    LDW A, [I]
    LI B, 13
    BNE A, B, fail

    LI A, 1
    LA B, success
    LI C, 9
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
group: .space 16
result: .space 4
buffer: .space 32

.section .rodata
staff: .asciz "staff"
password: .asciz "x"
alice: .asciz "alice"
bob: .asciz "bob"
success: .ascii "group ok\n"

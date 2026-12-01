; Independent C ABI caller for qsort, qsort_r and bsearch.
.text
.globl _start
_start:
    ADDI SP, SP, -32
    LA A, records
    SET B, ZERO
    LI C, 3
    LA X, fail
    CALL qsort

    LA A, records
    LI B, 6
    LI C, 3
    LA X, compare_records
    CALL qsort
    LA A, before
    LA B, expected
    LI C, 20
    CALL memcmp
    BNE A, ZERO, fail

    LA A, key
    LA B, records
    LI C, 6
    LI X, 3
    LA Y, compare_key
    STW Y, [SP+16]
    CALL bsearch
    LA B, records
    ADDI B, B, 9
    BEQ A, B, found
    ADDI B, B, 3
    BNE A, B, fail
found:
    LA A, missing
    LA B, records
    LI C, 6
    LI X, 3
    LA Y, compare_missing
    STW Y, [SP+16]
    CALL bsearch
    BNE A, ZERO, fail

    LA A, missing
    LA B, records
    SET C, ZERO
    LI X, 3
    LA Y, fail
    STW Y, [SP+16]
    CALL bsearch
    BNE A, ZERO, fail

    LA A, records
    SET B, ZERO
    LI C, 3
    LA X, fail
    LA Y, sort_context
    STW Y, [SP+16]
    CALL qsort_r

    LA A, records
    LI B, 6
    LI C, 3
    LA X, compare_records_context
    LA Y, sort_context
    STW Y, [SP+16]
    CALL qsort_r
    LA A, before
    LA B, descending
    LI C, 20
    CALL memcmp
    BNE A, ZERO, fail

    LI A, 1
    LA B, success
    LI C, 9
    CALL write
    SET A, ZERO
    CALL _Exit
fail:
    LI A, 1
    CALL _Exit

compare_key:
    LA C, key
    BNE A, C, fail
    JMP compare_right
compare_missing:
    LA C, missing
    BNE A, C, fail
    JMP compare_right
compare_records_context:
    LA X, sort_context
    BNE C, X, fail
    LDBU C, [C]
    BEQ C, ZERO, compare_records
    SET X, A
    SET A, B
    SET B, X
compare_records:
    LA C, records
    SUB X, A, C
    LI Y, 18
    BGEU X, Y, fail
    LI Y, 3
    REMU X, X, Y
    BNE X, ZERO, fail
compare_right:
    LA C, records
    SUB X, B, C
    LI Y, 18
    BGEU X, Y, fail
    LI Y, 3
    REMU X, X, Y
    BNE X, ZERO, fail
    LDBU A, [A]
    LDBU B, [B]
    SUB A, A, B
    RET

.section .rodata
key:
    .byte 7
missing:
    .byte 5
success:
    .ascii "array ok\n"
expected:
    .byte 254, 0,1,253, 2,21,252, 4,41,251, 7,71,250, 7,71,250, 9,91,249, 246
descending:
    .byte 254, 9,91,249, 7,71,250, 7,71,250, 4,41,251, 2,21,252, 0,1,253, 246
sort_context:
    .byte 1

.data
before:
    .byte 254
records:
    .byte 7,71,250, 4,41,251, 9,91,249, 0,1,253, 7,71,250, 2,21,252
    .byte 246

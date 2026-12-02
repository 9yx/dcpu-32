; Independent C ABI caller for sorting, searching and intrusive queues.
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

    ; Empty array. The comparator must not be called.
    LA A, entry
    LA B, table
    LA C, count
    LI X, 3
    LA Y, fail
    STW Y, [SP+16]
    CALL lfind
    BNE A, ZERO, fail

    LA A, entry
    LA B, table
    LA C, count
    LI X, 3
    LA Y, fail
    STW Y, [SP+16]
    CALL lsearch
    LA B, table
    BNE A, B, fail
    LA B, count
    LDW B, [B]
    LI C, 1
    BNE B, C, fail
    LA B, entry
    LI C, 3
    CALL memcmp
    BNE A, ZERO, fail

    ; A nonzero comparator result leaves the count and next slot untouched.
    LA A, other
    LA B, table
    LA C, count
    LI X, 3
    LA Y, compare_linear
    STW Y, [SP+16]
    CALL lfind
    BNE A, ZERO, fail
    LA B, count
    LDW B, [B]
    LI C, 1
    BNE B, C, fail
    LA B, table
    LDBU B, [B+3]
    LI C, 255
    BNE B, C, fail

    LA A, other
    LA B, table
    LA C, count
    LI X, 3
    LA Y, compare_linear
    STW Y, [SP+16]
    CALL lsearch
    LA B, table
    ADDI B, B, 3
    BNE A, B, fail
    LA B, other
    LI C, 3
    CALL memcmp
    BNE A, ZERO, fail

    LA A, other
    LA B, table
    LA C, count
    LI X, 3
    LA Y, compare_linear
    STW Y, [SP+16]
    CALL lsearch
    LA B, table
    ADDI B, B, 3
    BNE A, B, fail
    LA B, count
    LDW B, [B]
    LI C, 2
    BNE B, C, fail

    LA A, other
    LA B, table
    LA C, count
    LI X, 3
    LA Y, compare_linear
    STW Y, [SP+16]
    CALL lfind
    LA B, table
    ADDI B, B, 3
    BNE A, B, fail

    LA A, first
    SET B, ZERO
    CALL insque
    LA A, first
    LDW B, [A]
    BNE B, ZERO, fail
    LDW C, [A+4]
    BNE C, ZERO, fail
    LA A, last
    LA B, first
    CALL insque
    LA A, middle
    LA B, first
    CALL insque
    LA A, first
    LA B, linear
    LI C, 36
    CALL memcmp
    BNE A, ZERO, fail
    LA A, middle
    CALL remque
    LA A, first
    LDW B, [A]
    LA C, last
    BNE B, C, fail
    LDW B, [C+4]
    BNE B, A, fail
    CALL remque
    LA B, last
    LDW B, [B+4]
    BNE B, ZERO, fail

    ; Use the same detached element in a circular list.
    LA A, middle
    LA B, ring
    CALL insque
    LA A, ring
    LA B, middle
    LDW C, [A]
    BNE C, B, fail
    LDW C, [A+4]
    BNE C, B, fail
    LDW C, [B]
    BNE C, A, fail
    LDW C, [B+4]
    BNE C, A, fail
    SET A, B
    CALL remque
    LA A, ring
    LDW B, [A]
    BNE B, A, fail
    LDW B, [A+4]
    BNE B, A, fail
    CALL remque

    LI A, -1
    CALL hcreate
    BNE A, ZERO, fail
    CALL __dcpu_errno_location
    LDW A, [A]
    LI B, 12
    BNE A, B, fail

    LI A, 2
    CALL hcreate
    BEQ A, ZERO, fail
    LA A, hash_a
    SET B, ZERO
    SET C, ZERO
    CALL hash_call
    BNE A, ZERO, fail
    LA A, hash_a
    LI B, 121
    LI C, 1
    CALL hash_call
    BEQ A, ZERO, fail
    SET I, A
    LDW B, [A]
    LA C, hash_a
    BNE B, C, fail
    LDW B, [A+4]
    LI C, 121
    BNE B, C, fail

    ; "a" and "e" hash to the same initial slot in a four-slot table.
    LA A, hash_e
    SET B, ZERO
    LI C, 1
    CALL hash_call
    BEQ A, ZERO, fail
    BEQ A, I, fail
    SET J, A
    LA A, hash_e
    SET B, ZERO
    SET C, ZERO
    CALL hash_call
    BNE A, J, fail
    LDW B, [A+4]
    BNE B, ZERO, fail

    ; An equal key at a different address must find the original entry.
    LA A, hash_equal
    LI B, 122
    LI C, 1
    CALL hash_call
    BNE A, I, fail
    LDW B, [A+4]
    LI C, 121
    BNE B, C, fail

    CALL __dcpu_errno_location
    STW ZERO, [A]
    LA A, hash_missing
    SET B, ZERO
    LI C, 1
    CALL hash_call
    BNE A, ZERO, fail
    CALL __dcpu_errno_location
    LDW A, [A]
    LI B, 12
    BNE A, B, fail

    LI A, 1
    CALL hcreate
    BNE A, ZERO, fail
    LA A, hash_a
    SET B, ZERO
    SET C, ZERO
    CALL hash_call
    BNE A, I, fail

    CALL hdestroy
    LI A, 1
    CALL hcreate
    BEQ A, ZERO, fail
    LA A, hash_a
    SET B, ZERO
    SET C, ZERO
    CALL hash_call
    BNE A, ZERO, fail
    CALL hdestroy

    LI A, 1
    LA B, success
    LI C, 9
    CALL write
    SET A, ZERO
    CALL _Exit
fail:
    LI A, 1
    CALL _Exit

hash_call:
    ; ENTRY is passed by value through a copy in the caller's stack frame.
    STW A, [SP+16]
    STW B, [SP+20]
    ADDI A, SP, 16
    SET B, C
    JMP hsearch

compare_key:
    LA C, key
    BNE A, C, fail
    JMP compare_right
compare_linear:
    LA C, other
    BNE A, C, fail
    LDBU A, [A]
    LDBU B, [B]
    SUB A, A, B
    RET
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
entry:
    .byte 11,12,13
other:
    .byte 14,15,16
hash_a:
    .asciz "a"
hash_equal:
    .asciz "a"
hash_e:
    .asciz "e"
hash_missing:
    .asciz "i"

.data
before:
    .byte 254
records:
    .byte 7,71,250, 4,41,251, 9,91,249, 0,1,253, 7,71,250, 2,21,252
    .byte 246
table:
    .byte 255,255,255,255,255,255
.balign 4
count:
    .long 0
first:
    .long -1, -1, 21
middle:
    .long -1, -1, 22
last:
    .long -1, -1, 23
linear:
    .long middle, 0, 21
    .long last, first, 22
    .long 0, middle, 23
ring:
    .long ring, ring

; Independent C ABI caller for POSIX binary search trees.
.text
.globl _start
_start:
    ADDI SP, SP, -16
    LA A, keys
    SET B, ZERO
    LA C, fail
    CALL tsearch
    BNE A, ZERO, fail
    LA A, keys
    LA B, root
    LA C, fail
    CALL tfind
    BNE A, ZERO, fail
    SET A, ZERO
    LA B, fail
    CALL twalk

    LA I, keys
    LA J, keys_end
insert:
    SET A, I
    LA B, root
    LA C, compare
    CALL tsearch
    BEQ A, ZERO, fail
    LDW A, [A]
    BNE A, I, fail
    ADDI I, I, 4
    BNE I, J, insert

    LA A, duplicate
    LA B, root
    LA C, compare
    CALL tsearch
    BEQ A, ZERO, fail
    LDW B, [A]
    LA C, keys
    ADDI C, C, 12
    BNE B, C, fail
    SET I, A
    LA A, duplicate
    LA B, root
    LA C, compare
    CALL tfind
    BNE A, I, fail

    LA A, root
    LDW A, [A]
    LA B, original_visits
    LA C, original_visits_end
    CALL check_walk

    SET A, I
    LA B, subtree_visits
    LA C, subtree_visits_end
    CALL check_walk

    LA A, keys
    LA B, root
    LA C, compare
    CALL tdelete
    BEQ A, ZERO, fail
    LA A, keys
    LA B, root
    LA C, compare
    CALL tfind
    BNE A, ZERO, fail
    LA A, keys
    LA B, root
    LA C, compare
    CALL tdelete
    BNE A, ZERO, fail
    LA A, root
    LDW A, [A]
    LA B, promoted_visits
    LA C, promoted_visits_end
    CALL check_walk

    ; Deleting a non-root node with two children returns its parent.
    LA A, keys
    ADDI A, A, 8
    LA B, root
    LA C, compare
    CALL tdelete
    LA B, root
    LDW B, [B]
    BNE A, B, fail
    SET A, B
    LA B, left_child_visits
    LA C, left_child_visits_end
    CALL check_walk

    LA A, keys
    ADDI A, A, 20
    LA B, root
    LA C, compare
    CALL tdelete
    LA B, root
    LDW B, [B]
    BNE A, B, fail
    LA A, keys
    ADDI A, A, 4
    LA B, root
    LA C, compare
    CALL tdelete
    LA B, root
    LDW B, [B]
    BNE A, B, fail
    LA A, duplicate
    LA B, root
    LA C, compare
    CALL tdelete
    BEQ A, ZERO, fail
    LA A, root
    LDW A, [A]
    LA B, last_visit
    LA C, last_visit_end
    CALL check_walk
    LA A, keys
    ADDI A, A, 16
    LA B, root
    LA C, compare
    CALL tdelete
    BEQ A, ZERO, fail
    LA B, root
    LDW B, [B]
    BNE B, ZERO, fail

    LI A, 1
    LA B, success
    LI C, 15
    CALL write
    SET A, ZERO
    CALL _Exit
fail:
    LI A, 1
    CALL _Exit

compare:
    LDW A, [A]
    LDW B, [B]
    SUB A, A, B
    RET

check_walk:
    ADDI SP, SP, -32
    STW L, [SP+16]
    STW C, [SP+20]
    LA X, cursor
    STW B, [X]
    LA X, limit
    STW C, [X]
    LA B, visit
    CALL twalk
    LA X, cursor
    LDW B, [X]
    LDW C, [SP+20]
    BNE B, C, fail
    LDW L, [SP+16]
    ADDI SP, SP, 32
    RET

visit:
    LA X, cursor
    LDW Y, [X]
    LA Z, limit
    LDW Z, [Z]
    BEQ Y, Z, fail
    LDW A, [A]
    LDW A, [A]
    LDBU Z, [Y]
    BNE A, Z, fail
    LDBU Z, [Y+1]
    BNE B, Z, fail
    LDBU Z, [Y+2]
    BNE C, Z, fail
    ADDI Y, Y, 3
    STW Y, [X]
    RET

.section .rodata
.balign 4
keys:
    .long 4, 2, 7, 5, 6, 8
keys_end:
duplicate:
    .long 5
original_visits:
    .byte 4,0,0, 2,3,1, 4,1,0, 7,0,1, 5,0,2, 5,1,2
    .byte 6,3,3, 5,2,2, 7,1,1, 8,3,2, 7,2,1, 4,2,0
original_visits_end:
subtree_visits:
    .byte 5,0,0, 5,1,0, 6,3,1, 5,2,0
subtree_visits_end:
promoted_visits:
    .byte 5,0,0, 2,3,1, 5,1,0, 7,0,1, 6,3,2, 7,1,1, 8,3,2, 7,2,1, 5,2,0
promoted_visits_end:
left_child_visits:
    .byte 5,0,0, 2,3,1, 5,1,0, 8,0,1, 6,3,2, 8,1,1, 8,2,1, 5,2,0
left_child_visits_end:
last_visit:
    .byte 6,3,0
last_visit_end:
success:
    .ascii "tree search ok\n"

.data
.balign 4
root:
    .long 0
cursor:
    .long 0
limit:
    .long 0

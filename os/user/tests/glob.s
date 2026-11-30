; Exercise the public C ABI with a catalog stored in the mounted archive.
.text
.globl _start
_start:
    ADDI SP, SP, -16
    LI A, 1
    STW A, [SP+8] ; gl_offs
    LA A, item_pattern
    LI B, 8 ; GLOB_DOOFFS
    SET C, ZERO
    SET X, SP
    CALL glob
    BNE A, ZERO, fail
    LDW A, [SP]
    LI B, 3
    BNE A, B, fail
    LDW I, [SP+4]
    LDW A, [I]
    BNE A, ZERO, fail
    LDW A, [I+4]
    LA B, first_item
    CALL compare
    LDW A, [I+12]
    LA B, last_item
    CALL compare
    LDW A, [I+16]
    BNE A, ZERO, fail

    LA A, directory
    LI B, 42 ; GLOB_DOOFFS | GLOB_APPEND | GLOB_MARK
    SET C, ZERO
    SET X, SP
    CALL glob
    BNE A, ZERO, fail
    LDW A, [SP]
    LI B, 4
    BNE A, B, fail
    LDW I, [SP+4]
    LDW A, [I+4]
    LA B, first_item
    CALL compare
    LDW A, [I+16]
    LA B, marked_directory
    CALL compare
    LDW A, [I+20]
    BNE A, ZERO, fail

    LA A, missing_pattern
    LI B, 40 ; GLOB_DOOFFS | GLOB_APPEND
    LA C, stop_on_error
    SET X, SP
    CALL glob
    LI B, 2 ; GLOB_ABORTED
    BNE A, B, fail
    LDW A, [SP]
    LI B, 4
    BNE A, B, fail
    SET A, SP
    CALL globfree

    LI A, 1
    LA B, success
    LI C, 8
    CALL write
    SET A, ZERO
    CALL _exit

compare:
    BEQ A, ZERO, fail
compare_next:
    LDBU C, [A]
    LDBU X, [B]
    BNE C, X, fail
    BEQ C, ZERO, compare_done
    ADDI A, A, 1
    ADDI B, B, 1
    JMP compare_next
compare_done:
    RET

stop_on_error:
    LI C, 2 ; ENOENT
    BNE B, C, fail
    LA B, missing_directory
    ADDI SP, SP, -16
    STW L, [SP+12]
    CALL compare
    LDW L, [SP+12]
    ADDI SP, SP, 16
    LI A, 1
    RET

fail:
    LI A, 79
    CALL _exit

.section .rodata
item_pattern: .asciz "/cat*/item-0[0-2]"
first_item: .asciz "/catalog/item-00"
last_item: .asciz "/catalog/item-02"
directory: .asciz "/catalog"
marked_directory: .asciz "/catalog/"
missing_pattern: .asciz "/no-such-catalog/*"
missing_directory: .asciz "/no-such-catalog/"
success: .ascii "glob ok\n"

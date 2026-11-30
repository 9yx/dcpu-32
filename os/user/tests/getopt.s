; Exercise the public getopt ABI without sharing Rust calling code.
.text
.globl _start
_start:
    LA I, cases
    LA R8, optind
    LA R9, optarg
    LA R10, optopt
    LA J, opterr
    LI B, 1
    LDW A, [R8]
    BNE A, B, fail
    LDW A, [J]
    BNE A, B, fail

next:
    LDW A, [I+8] ; argc, zero marks the end of the table
    BEQ A, ZERO, done
    LDW B, [I] ; optional optind reset
    BEQ B, ZERO, no_reset
    STW B, [R8]
no_reset:
    LDW B, [I+4]
    STW B, [J]
    LDW B, [I+12]
    LDW C, [I+16]
    CALL getopt
    LDW B, [I+20]
    BNE A, B, fail
    LDW A, [R8]
    LDW B, [I+24]
    BNE A, B, fail
    LDW A, [R9]
    LDW B, [I+28]
    BNE A, B, fail
    LDW B, [I+32]
    BEQ B, ZERO, advance
    LDW A, [R10]
    BNE A, B, fail
advance:
    ADDI I, I, 36
    JMP next

done:
    LI A, 1
    LA B, success
    LI C, 10
    CALL write
    SET A, ZERO
    CALL _Exit
fail:
    LI A, 1
    CALL _Exit

.section .rodata
.p2align 2
cases:
    ; reset, opterr, argc, argv, options, result, index, argument, optopt
    .long 0, 1, 6, grouped, plus, 97, 1, 0, 0
    .long 0, 1, 6, grouped, plus, 98, 2, attached, 0
    .long 0, 1, 6, grouped, plus, 98, 4, empty, 0
    .long 0, 1, 6, grouped, plus, -1, 5, 0, 0
    .long 1, 1, 3, operand, normal, -1, 1, 0, 0
    .long 1, 1, 3, bare_dash, normal, -1, 1, 0, 0
    .long 1, 1, 1, no_options, normal, -1, 1, 0, 0
    .long 1, 1, 3, errors, silent, 63, 1, 0, 120
    .long 0, 1, 3, errors, silent, 97, 2, 0, 0
    .long 0, 1, 3, errors, silent, 58, 4, 0, 98
    .long 0, 1, 3, errors, silent, -1, 4, 0, 0
    .long 2, 0, 3, errors, normal, 63, 4, 0, 98
    .long 1, 1, 3, errors, normal, 63, 1, 0, 120
    .long 0, 1, 3, errors, normal, 97, 2, 0, 0
    .long 0, 1, 3, errors, normal, 63, 4, 0, 98
    .long 0, 0, 0
grouped:
    .long program, cluster, required, empty, delimiter, option_a, 0
operand:
    .long program, ordinary, option_a, 0
bare_dash:
    .long program, dash, option_a, 0
no_options:
    .long program, 0
errors:
    .long program, unknown, required, 0
program:
    .asciz "getopt-probe"
cluster:
    .ascii "-ab"
attached:
    .asciz "text"
required:
    .asciz "-b"
empty:
    .asciz ""
delimiter:
    .asciz "--"
dash:
    .asciz "-"
option_a:
    .asciz "-a"
ordinary:
    .asciz "operand"
unknown:
    .asciz "-xa"
normal:
    .asciz "ab:"
plus:
    .asciz "+ab:"
silent:
    .asciz "+:ab:"
success:
    .ascii "getopt ok\n"

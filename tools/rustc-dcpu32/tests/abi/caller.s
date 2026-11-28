.text
.globl _start
.type _start,@function
_start:
    ADDI SP, SP, -48
    LI A, 23
    STW A, [SP+28]
    ADDI A, SP, 32
    ADDI B, SP, 28
    LI C, 11
    LI X, 61
    LI Y, -17
    STW Y, [SP+16]
    CALL rust_take
    ADDI Y, SP, 32
    BNE A, Y, fail
    LDW C, [A]
    LI Y, 34
    BNE C, Y, fail
    LDW C, [A+4]
    LI Y, 44
    BNE C, Y, fail

    ; A one-word aggregate still uses sret. A C union uses byval, an enum is scalar.
    ADDI A, SP, 32
    ADDI B, SP, 28
    LI C, 1
    CALL rust_echo
    ADDI Y, SP, 32
    BNE A, Y, fail
    LDW C, [A]
    LI Y, 24
    BNE C, Y, fail

    ADDI A, SP, 28
    CALL rust_call
    SET B, A
    JMP finish
fail:
    LI B, 70
finish:
    LI EX, 1
    SYS
    LI EX, 0
    SYS
.size _start, .-_start

.globl asm_take
.type asm_take,@function
asm_take:
    ANDI Z, SP, 15
    BNE Z, ZERO, wrong
    LDW Z, [B]
    LI Y, 23
    BNE Z, Y, wrong
    LI Y, 0x1357
    BNE C, Y, wrong
    LDW Z, [SP+16]
    LI Y, 0x55667788
    BNE Z, Y, wrong
    LDW Z, [SP+20]
    LI Y, 0x11223344
    BNE Z, Y, wrong
    LDW Z, [SP+24]
    LI Y, -17
    BNE Z, Y, wrong
    LDW Z, [SP+28]
    LI Y, 0xfedc
    BNE Z, Y, wrong

    ; Mutating the byval object must leave the input to rust_call intact.
    STW ZERO, [B]
    LI Y, 0x76543210
    LI Z, 0xfedcba98
    STW Y, [A]
    STW Z, [A+4]
    RET
wrong:
    STW ZERO, [A]
    STW ZERO, [A+4]
    RET
.size asm_take, .-asm_take

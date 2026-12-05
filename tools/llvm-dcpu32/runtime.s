; C ABI: A points to the six request/reply words. SYS preserves Z and L.
.text
.globl __dcpu32_syscall
.type __dcpu32_syscall,@function
__dcpu32_syscall:
    SET Z, A
    LDW EX, [Z]
    LDW A, [Z+4]
    LDW B, [Z+8]
    LDW C, [Z+12]
    LDW X, [Z+16]
    LDW Y, [Z+20]
    SYS
    STW EX, [Z]
    STW A, [Z+4]
    STW B, [Z+8]
    STW C, [Z+12]
    STW X, [Z+16]
    STW Y, [Z+20]
    RET
.size __dcpu32_syscall, .-__dcpu32_syscall

; Freestanding memory operations accept unaligned guest addresses.
.section .text.memcmp,"ax",@progbits
.globl memcmp
.globl bcmp
.type memcmp,@function
.type bcmp,@function
memcmp:
bcmp:
    BEQ C, ZERO, .Lequal
    ADDI Z, ZERO, 16
    BLTU C, Z, .Lcompare
    XOR X, A, B
    ANDI X, X, 3
    BNE X, ZERO, .Lcompare
.Lcompare_align:
    ANDI X, A, 3
    BEQ X, ZERO, .Lcompare_block_check
    LDBU X, [A]
    LDBU Y, [B]
    BNE X, Y, .Ldifferent
    ADDI A, A, 1
    ADDI B, B, 1
    ADDI C, C, -1
    JMP .Lcompare_align
.Lcompare_block_check:
    BLTU C, Z, .Lcompare_word_check
.Lcompare_block:
    LDW X, [A]
    LDW Y, [B]
    BNE X, Y, .Ldifferent_word
    LDW X, [A+4]
    LDW Y, [B+4]
    BNE X, Y, .Ldifferent_word
    LDW X, [A+8]
    LDW Y, [B+8]
    BNE X, Y, .Ldifferent_word
    LDW X, [A+12]
    LDW Y, [B+12]
    BNE X, Y, .Ldifferent_word
    ADDI A, A, 16
    ADDI B, B, 16
    ADDI C, C, -16
    BGEU C, Z, .Lcompare_block
.Lcompare_word_check:
    ADDI Z, ZERO, 4
    BLTU C, Z, .Lcompare_tail
.Lcompare_word:
    LDW X, [A]
    LDW Y, [B]
    BNE X, Y, .Ldifferent_word
    ADDI A, A, 4
    ADDI B, B, 4
    ADDI C, C, -4
    BGEU C, Z, .Lcompare_word
.Lcompare_tail:
    BEQ C, ZERO, .Lequal
.Lcompare:
    LDBU X, [A]
    LDBU Y, [B]
    BNE X, Y, .Ldifferent
    ADDI A, A, 1
    ADDI B, B, 1
    ADDI C, C, -1
    BNE C, ZERO, .Lcompare
.Lequal:
    SET A, ZERO
    RET
.Ldifferent:
    SUB A, X, Y
    RET
.Ldifferent_word:
    ; Little-endian words are ordered by the first differing low byte.
    ADDI Z, ZERO, 8
.Lcompare_word_byte:
    ANDI A, X, 255
    ANDI B, Y, 255
    BNE A, B, .Lword_order
    SHR X, X, Z
    SHR Y, Y, Z
    JMP .Lcompare_word_byte
.Lword_order:
    SUB A, A, B
    RET
.size memcmp, .-memcmp
.size bcmp, .-bcmp

.section .text.memcpy,"ax",@progbits
.globl memmove
.globl memcpy
.type memmove,@function
.type memcpy,@function
memmove:
    BGEU B, A, memcpy
    SUB X, A, B
    BGEU X, C, memcpy
    ADD X, A, C
    ADD B, B, C
.Lback:
    ADDI X, X, -1
    ADDI B, B, -1
    LDBU Y, [B]
    STB Y, [X]
    ADDI C, C, -1
    BNE C, ZERO, .Lback
    RET
memcpy:
    SET X, A
    LI Z, 16
    BLTU C, Z, .Lbyte_check
    XOR Y, B, X
    ANDI Y, Y, 3
    BNE Y, ZERO, .Lbyte_check
    ANDI Y, X, 3
    BEQ Y, ZERO, .Lword_check

    ; Equal alignment residues let the same byte prefix align both pointers.
.Lalign_copy:
    LDBU Y, [B]
    STB Y, [X]
    ADDI B, B, 1
    ADDI X, X, 1
    ADDI C, C, -1
    ANDI Y, X, 3
    BNE Y, ZERO, .Lalign_copy
.Lword_check:
    BLTU C, Z, .Lword_tail_check
.Lword_block:
    LDW Y, [B]
    STW Y, [X]
    LDW Y, [B+4]
    STW Y, [X+4]
    LDW Y, [B+8]
    STW Y, [X+8]
    LDW Y, [B+12]
    STW Y, [X+12]
    ADDI B, B, 16
    ADDI X, X, 16
    ADDI C, C, -16
    BGEU C, Z, .Lword_block
.Lword_tail_check:
    LI Z, 4
    BLTU C, Z, .Lcopy_tail
.Lword_tail:
    LDW Y, [B]
    STW Y, [X]
    ADDI B, B, 4
    ADDI X, X, 4
    ADDI C, C, -4
    BGEU C, Z, .Lword_tail
    JMP .Lcopy_tail

.Lbyte_check:
    LI Z, 4
    BLTU C, Z, .Lcopy_tail
.Lbyte_block:
    LDBU Y, [B]
    STB Y, [X]
    LDBU Y, [B+1]
    STB Y, [X+1]
    LDBU Y, [B+2]
    STB Y, [X+2]
    LDBU Y, [B+3]
    STB Y, [X+3]
    ADDI B, B, 4
    ADDI X, X, 4
    ADDI C, C, -4
    BGEU C, Z, .Lbyte_block
.Lcopy_tail:
    BEQ C, ZERO, .Lcopy_done
.Lcopy:
    LDBU Y, [B]
    STB Y, [X]
    ADDI X, X, 1
    ADDI B, B, 1
    ADDI C, C, -1
    BNE C, ZERO, .Lcopy
.Lcopy_done:
    RET
.size memcpy, .-memcpy
.size memmove, .-memmove

.section .text.memset,"ax",@progbits
.globl memset
.type memset,@function
memset:
    BEQ C, ZERO, .Lset_done
    SET X, A
    ADDI Z, ZERO, 16
    BLTU C, Z, .Lset
    ANDI B, B, 255
    LI Y, 0x01010101
    MUL B, B, Y
    ANDI Y, X, 3
    BEQ Y, ZERO, .Lset_block_check
.Lset_align:
    STB B, [X]
    ADDI X, X, 1
    ADDI C, C, -1
    ANDI Y, X, 3
    BNE Y, ZERO, .Lset_align
.Lset_block_check:
    ADDI Z, ZERO, 32
    BLTU C, Z, .Lset_word_check
.Lset_block:
    STW B, [X]
    STW B, [X+4]
    STW B, [X+8]
    STW B, [X+12]
    STW B, [X+16]
    STW B, [X+20]
    STW B, [X+24]
    STW B, [X+28]
    ADDI X, X, 32
    ADDI C, C, -32
    BGEU C, Z, .Lset_block
.Lset_word_check:
    ADDI Z, ZERO, 4
    BLTU C, Z, .Lset_tail
.Lset_word:
    STW B, [X]
    ADDI X, X, 4
    ADDI C, C, -4
    BGEU C, Z, .Lset_word
.Lset_tail:
    BEQ C, ZERO, .Lset_done
.Lset:
    STB B, [X]
    ADDI X, X, 1
    ADDI C, C, -1
    BNE C, ZERO, .Lset
.Lset_done:
    RET
.size memset, .-memset

.text
.globl strlen
.type strlen,@function
strlen:
    SET B, A
.Lscan:
    LDBU C, [B]
    BEQ C, ZERO, .Llen
    ADDI B, B, 1
    JMP .Lscan
.Llen:
    SUB A, B, A
    RET

; LLVM lowers a fatal trap to abort. Use a reserved opcode so the kernel
; receives IllegalInstruction independently of its system-call numbering.
.section .text.abort,"ax",@progbits
.globl abort
.type abort,@function
abort:
    .long 0xffffffff
    JMP abort
.size abort, .-abort

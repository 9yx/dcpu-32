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

; Bytewise freestanding memory operations accept unaligned guest addresses.
.globl memcmp
.globl bcmp
.type memcmp,@function
.type bcmp,@function
memcmp:
bcmp:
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

.globl memset
.type memset,@function
memset:
    SET X, A
    BEQ C, ZERO, .Lset_done
.Lset:
    STB B, [X]
    ADDI X, X, 1
    ADDI C, C, -1
    BNE C, ZERO, .Lset
.Lset_done:
    RET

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

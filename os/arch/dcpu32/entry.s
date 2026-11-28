.text
.globl _start
.type _start,@function
_start:
    LI SP, 0x310000
    LA A, trap_entry
    CSRW TVEC,A
    ; The scheduler's quantum is 10 milliseconds. Only the timer can assert
    ; the external IRQ line until another device driver is installed.
    LI X, 0xffff1000
    LI A, 10000
    STW A,[X+8]
    STW ZERO,[X+12]
    ADDI A,ZERO,1
    STW A,[X+16]
    LI X, 0xffff0000
    STW A,[X+12]
    ADDI SP,SP,-16
    CALL kernel_boot
    ADDI SP,SP,16
    JMP dispatch

; Banked KSP is active. Save every writable user GPR before using scratch
; registers. The first 16 stack bytes belong to the Rust callee's ABI.
trap_entry:
    ADDI SP,SP,-96
    STW A,[SP+16]
    STW B,[SP+20]
    STW C,[SP+24]
    STW X,[SP+28]
    STW Y,[SP+32]
    STW Z,[SP+36]
    STW I,[SP+40]
    STW J,[SP+44]
    STW R8,[SP+48]
    STW R9,[SP+52]
    STW R10,[SP+56]
    STW EX,[SP+60]
    STW ZERO,[SP+64]
    STW TP,[SP+68]
    STW L,[SP+72]
    CSRR C,USP
    STW C,[SP+76]
    CSRR C,EPC
    STW C,[SP+80]
    CSRR C,PTBR
    STW C,[SP+84]
    ADDI A,SP,16
    CSRR B,CAUSE
    LI X, 0x80000000
    BNE B,X,handle_trap
    ; TIMER_CMD=1 acknowledges the expired quantum and arms the next one.
    LI X, 0xffff1000
    ADDI C,ZERO,1
    STW C,[X+16]
handle_trap:
    CALL kernel_trap
    ADDI SP,SP,96

; Contexts use distinct, immutable roots below 16 MiB. Root page number
; is a unique ASID for the lifetime of this boot image.
dispatch:
    BEQ A,ZERO,idle
    SET TP,A
    LDW A,[TP+68]
    CSRW PTBR,A
    ADDI B,ZERO,12
    SHR A,A,B
    CSRW ASID,A
    LDW A,[TP+60]
    CSRW USP,A
    LDW A,[TP+64]
    CSRW EPC,A
    CSRW ESTATUS,ZERO
    LDW A,[TP]
    LDW B,[TP+4]
    LDW C,[TP+8]
    LDW X,[TP+12]
    LDW Y,[TP+16]
    LDW Z,[TP+20]
    LDW I,[TP+24]
    LDW J,[TP+28]
    LDW R8,[TP+32]
    LDW R9,[TP+36]
    LDW R10,[TP+40]
    LDW EX,[TP+44]
    LDW L,[TP+56]
    LDW TP,[TP+52]
    ERET
idle:
    HALT

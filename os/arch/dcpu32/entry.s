.text
.globl _start
.type _start,@function
_start:
    LI SP, 0x310000
    LA A, trap_entry
    CSRW TVEC,A
    ; The scheduler's quantum is 10 milliseconds. The driver arms UART later.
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
    CSRR C,BADADDR
    CALL kernel_trap
    ADDI SP,SP,96

; Contexts use distinct roots below 256 MiB. Root page number
; is the ASID; fork invalidates it before a slot is reused.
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
    ; WFI wakes on a pending board interrupt even with STATUS.IE clear.
    ADDI SP,SP,-16
    CALL kernel_can_wait
    ADDI SP,SP,16
    BEQ A,ZERO,stop
    WFI
    ADDI SP,SP,-16
    CALL kernel_wake
    ADDI SP,SP,16
    JMP dispatch
stop:
    HALT

; A reaped child's root page can be reused for its successor. Flush that
; ASID's instruction/data translations before the scheduler publishes it.
.globl invalidate_child_asid
.type invalidate_child_asid,@function
invalidate_child_asid:
    CSRR C,ASID
    ADDI B,ZERO,12
    SHR A,A,B
    CSRW ASID,A
    TLBI
    FENCEI
    CSRW ASID,C
    RET

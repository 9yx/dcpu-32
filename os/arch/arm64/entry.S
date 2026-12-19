.section .text.boot, "ax"
.global _start
_start:
    // arm64 Image header. QEMU virt RAM starts at 0x40000000.
    b start
    .long 0
    .quad 0x80000
    .quad image_size
    .quad 0
    .zero 24
    .long 0x644d5241
    .long 0
start:
    mov x19, x0
    msr daifset, #15
    // Absolute linker symbols are usable only at the linked address.
    adr x1, _start
    ldr x2, =_start
    cmp x1, x2
    b.ne parked
    mrs x1, CurrentEL
    cmp x1, #4
    b.eq enter_el1
    cmp x1, #8
    b.ne parked
    // Enter EL1h with the MMU off and interrupts masked.
    mov x1, #0x80000000
    msr hcr_el2, x1
    // Non-VHE CPTR_EL2 RES1 bits, with FP traps to EL2 disabled.
    mov x1, #0x33ff
    msr cptr_el2, x1
    msr cntvoff_el2, xzr
    mov x1, #0x3c5
    msr spsr_el2, x1
    adr x1, enter_el1
    msr elr_el2, x1
    ldr x1, =0x30d00800
    msr sctlr_el1, x1
    eret
parked:
    wfe
    b parked
enter_el1:
    msr spsel, #1
    ldr x0, =kernel_sp
    cmp x19, x0
    b.lo parked
    mov x1, #2
    msr cntkctl_el1, x1
    // CPU-local access control is invariant across task switches.
    mov x1, #0x300000
    msr cpacr_el1, x1
    mov sp, x0
    adr x0, vectors
    msr vbar_el1, x0
    isb
    ldr x0, =bss_start
    ldr x1, =bss_end
1:
    cmp x0, x1
    b.hs 2f
    stp xzr, xzr, [x0], #16
    b 1b
2:
    mov x0, x19
    bl boot
    b restore

.balign 2048
.global vectors
vectors:
.irp slot, 0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15
    .if \slot == 5
    b {irq_handler}
    .elseif \slot == 8
    b sync_el0
    .elseif \slot == 9
    b {user_irq}
    .else
    .if \slot < 4
    msr spsel, #1 // Never run Rust on SP_EL0.
    .endif
    mov x0, #\slot
    b vector_fault
    .endif
    .balign 128
.endr

// Rejected IRQs bypass the normal return path. Preserve the vector identity.
.global local_irq_fault
local_irq_fault:
    mov x1, x0
    mov x0, #5
    b vector_fault
.global user_irq_fault
user_irq_fault:
    mov x1, x0
    mov x0, #9
    b vector_fault

// Rust stays soft-float. Every user return (including a worker round)
// installs the complete FP/Advanced SIMD bank before executing EL0.
.arch_extension fp
.macro vector_bank op, base
    \op q0, q1, [\base, #({vectors_offset} + 0)]
    \op q2, q3, [\base, #({vectors_offset} + 32)]
    \op q4, q5, [\base, #({vectors_offset} + 64)]
    \op q6, q7, [\base, #({vectors_offset} + 96)]
    \op q8, q9, [\base, #({vectors_offset} + 128)]
    \op q10, q11, [\base, #({vectors_offset} + 160)]
    \op q12, q13, [\base, #({vectors_offset} + 192)]
    \op q14, q15, [\base, #({vectors_offset} + 224)]
    \op q16, q17, [\base, #({vectors_offset} + 256)]
    \op q18, q19, [\base, #({vectors_offset} + 288)]
    \op q20, q21, [\base, #({vectors_offset} + 320)]
    \op q22, q23, [\base, #({vectors_offset} + 352)]
    \op q24, q25, [\base, #({vectors_offset} + 384)]
    \op q26, q27, [\base, #({vectors_offset} + 416)]
    \op q28, q29, [\base, #({vectors_offset} + 448)]
    \op q30, q31, [\base, #({vectors_offset} + 480)]
.endm

// Save the integer context before using scratch registers.
sync_el0:
    stp x0, x1, [sp, #-16]!
    mrs x1, esr_el1
.global save_el0
save_el0:
    // The only writer is this CPU. The privileged stack holds the target
    // installed by restore, never an address taken from the user registers.
    ldr x0, [sp, #16]
    stp x2, x3, [x0, #16]
    stp x4, x5, [x0, #32]
    stp x6, x7, [x0, #48]
    stp x8, x9, [x0, #64]
    stp x10, x11, [x0, #80]
    stp x12, x13, [x0, #96]
    stp x14, x15, [x0, #112]
    stp x16, x17, [x0, #128]
    stp x18, x19, [x0, #144]
    stp x20, x21, [x0, #160]
    stp x22, x23, [x0, #176]
    stp x24, x25, [x0, #192]
    stp x26, x27, [x0, #208]
    stp x28, x29, [x0, #224]
    ldp x2, x3, [sp]
    add sp, sp, #32
    stp x2, x3, [x0]
    mrs x3, sp_el0
    stp x30, x3, [x0, #240]
    mrs x3, elr_el1
    mrs x2, spsr_el1
    stp x3, x2, [x0, #256]
    vector_bank stp, x0
    mrs x4, fpcr
    mrs x2, fpsr
    add x3, x0, #{control_offset}
    stp x4, x2, [x3]
    .if {round}
    ldr x2, =ROUND_ACTIVE
    ldar w2, [x2]
    cbnz w2, round_return
    .endif
    bl trap
.global restore
restore:
    // Keep the frame pointer live only for this EL0 excursion. Nested EL1
    // exceptions grow downwards and cannot consume the return slot.
    stp x0, xzr, [sp, #-16]!
    mov x30, x0
    vector_bank ldp, x30
    add x2, x30, #{control_offset}
    ldp x0, x1, [x2]
    msr fpcr, x0
    msr fpsr, x1
    ldp x0, x1, [x30, #256]
    msr elr_el1, x0
    msr spsr_el1, x1
    ldr x0, [x30, #248]
    msr sp_el0, x0
    ldp x0, x1, [x30, #0]
    ldp x2, x3, [x30, #16]
    ldp x4, x5, [x30, #32]
    ldp x6, x7, [x30, #48]
    ldp x8, x9, [x30, #64]
    ldp x10, x11, [x30, #80]
    ldp x12, x13, [x30, #96]
    ldp x14, x15, [x30, #112]
    ldp x16, x17, [x30, #128]
    ldp x18, x19, [x30, #144]
    ldp x20, x21, [x30, #160]
    ldp x22, x23, [x30, #176]
    ldp x24, x25, [x30, #192]
    ldp x26, x27, [x30, #208]
    ldp x28, x29, [x30, #224]
    ldr x30, [x30, #240]
    eret

.ltorg
.section .fixture, "ax"
// Trusted EL0 fixtures. x8 = operation, x0 = peer, x1..x4 = payload.
.global client, server
client:
    mov x19, #41
    mov x0, #2
    mov x1, x19
    mov x8, #1
    svc #0
    add x19, x19, #1
    cmp x1, x19
    b.ne failed
    svc #1
    ldr x0, =0x40500000
    br x0
failed:
    svc #2
server:
    mov x8, #2
    svc #0
    cmp x0, #1
    b.ne failed
    cmp x1, #41
    b.ne failed
    add x1, x1, #1
    mov x8, #3
    svc #0
    mov x0, x19 // FDT validated the observer mapping
    ldr x9, =0x40500004
    br x9
.ltorg

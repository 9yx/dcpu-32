.text
.globl program_hook
.type program_hook,@function
program_hook:
    ADDI A, ZERO, 102
    RET
.size program_hook, .-program_hook

.section .rodata
.globl program_hook_slot
.type program_hook_slot,@object
program_hook_slot:
    .long program_hook
.size program_hook_slot, .-program_hook_slot

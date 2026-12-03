.section .rodata
.globl program_hook_slot
.type program_hook_slot,@object
program_hook_slot:
    .long program_hook
.size program_hook_slot, .-program_hook_slot

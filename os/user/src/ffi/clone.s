; Fork child only. A holds the stack top, B the entry point, C its argument.
.section .text.__dcpu_clone_child,"ax",@progbits
.globl __dcpu_clone_child
.type __dcpu_clone_child,@function
__dcpu_clone_child:
    ADDI SP, A, -16
    SET A, C
    JALR L, B, 0
    JMP _exit
.size __dcpu_clone_child, .-__dcpu_clone_child

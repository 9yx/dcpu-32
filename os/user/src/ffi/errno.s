; The first word of the thread control block is the C errno cell.
.section .text.__dcpu_errno_location,"ax",@progbits
.globl __dcpu_errno_location
.type __dcpu_errno_location,@function
__dcpu_errno_location:
    SET A, TP
    BNE A, ZERO, errno_return
    LA A, __dcpu_errno_legacy
errno_return:
    RET
.size __dcpu_errno_location, .-__dcpu_errno_location

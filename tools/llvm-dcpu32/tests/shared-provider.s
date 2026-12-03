.text
.globl library_hook
.type library_hook,@function
library_hook:
    ADDI A, ZERO, 93
    RET
.size library_hook, .-library_hook

.data
.p2align 2
.globl counter
.type counter,@object
counter:
    .long 37
.size counter, .-counter

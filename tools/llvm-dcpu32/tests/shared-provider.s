.text
.globl library_hook
.type library_hook,@function
library_hook:
    ADDI A, ZERO, 93
    RET
.size library_hook, .-library_hook

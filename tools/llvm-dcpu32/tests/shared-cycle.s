.text
.globl library_hook
.type library_hook,@function
library_hook:
    ADDI A, ZERO, 93
    RET
.size library_hook, .-library_hook

.data
.globl counter_alias
.type counter_alias,@object
counter_alias:
    .long counter
.size counter_alias, .-counter_alias

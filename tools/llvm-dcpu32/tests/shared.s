.text
.globl address
.type address,@function
address:
    LA A, counter
    RET
.size address, .-address

.hidden private_function
.globl private_function
.type private_function,@function
private_function:
    RET
.size private_function, .-private_function

.data
.globl function_table
.type function_table,@object
function_table:
    .long address
    .long library_hook
.size function_table, .-function_table

.bss
.p2align 2
.globl counter
.type counter,@object
counter:
    .space 4
.size counter, .-counter

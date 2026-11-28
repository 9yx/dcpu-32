; Read argv[1] from the ELF launch block and send its first byte to the guest kernel.
LDW B,[A+4]
ADDI C,ZERO,2
BLTU B,C,exit
LDW I,[A+8]
LDW I,[I+4]
LDBU B,[I]
LI EX,1
SYS
exit:
LI EX,0
SYS

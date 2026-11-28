; Supervisor writes "Hi" and a newline to UART TX_DATA.
LUI B,0x3fffc8
ADDI A,ZERO,72
STW A,[B+4]
ADDI A,ZERO,105
STW A,[B+4]
ADDI A,ZERO,10
STW A,[B+4]
HALT

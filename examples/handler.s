; Development supervisor for argv.s: service EX=1 writes B to UART, EX=0 halts.
CSRR X,CAUSE
ADDI Y,ZERO,1
BNE X,Y,stop
BNE EX,Y,stop
LI X,0xffff2004
STW B,[X]
SET A,ZERO
SET B,ZERO
SET C,ZERO
SET X,ZERO
SET Y,ZERO
SET EX,ZERO
ERET
stop:
HALT

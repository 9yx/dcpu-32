; Development supervisor. EX=0 stops, EX=1 writes B, EX=2 reads one byte into B.
CSRR X,CAUSE
ADDI Y,ZERO,1
BNE X,Y,stop
BEQ EX,Y,write
ADDI Y,ZERO,2
BNE EX,Y,stop

; UART RX may wake WFI with kernel IE=0. No nested trap frame is needed.
LI X,0xffff0000
LDW A,[X+12]
ORI C,A,2
STW C,[X+12]
LI X,0xffff2000
LDW EX,[X+12]
ADDI C,ZERO,1
STW C,[X+12]
wait_rx:
LDW C,[X+8]
ANDI B,C,1
BNE B,ZERO,read
; Clear a sticky overrun so that an empty FIFO can sleep again.
ADDI B,ZERO,1
STW B,[X+16]
WFI
JMP wait_rx
read:
LDW B,[X]
STW EX,[X+12]
LI X,0xffff0000
STW A,[X+12]
JMP reply
write:
LI X,0xffff2004
STW B,[X]
SET B,ZERO
reply:
SET A,ZERO
SET C,ZERO
SET X,ZERO
SET Y,ZERO
SET EX,ZERO
ERET
stop:
HALT

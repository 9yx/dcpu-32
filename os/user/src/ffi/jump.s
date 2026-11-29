; DCPU-32 ILP32 jmp_buf words: I,J,R8,R9,R10,TP,L,SP,depth,mask,savemask.
.text
.globl setjmp, _setjmp, sigsetjmp
.type setjmp,@function
.type _setjmp,@function
.type sigsetjmp,@function
setjmp:
_setjmp:
    SET B, ZERO
sigsetjmp:
    STW I, [A]
    STW J, [A+4]
    STW R8, [A+8]
    STW R9, [A+12]
    STW R10, [A+16]
    STW TP, [A+20]
    STW L, [A+24]
    STW SP, [A+28]
    STW B, [A+40]
    SET Z, A
    LI EX, 57 ; JUMP_STATE
    SYS
    STW B, [Z+32]
    STW C, [Z+36]
    SET A, ZERO
    RET
.size sigsetjmp, .-sigsetjmp
.size _setjmp, .-_setjmp
.size setjmp, .-setjmp

.globl longjmp, _longjmp, siglongjmp
.type longjmp,@function
.type _longjmp,@function
.type siglongjmp,@function
longjmp:
_longjmp:
siglongjmp:
    LI EX, 58 ; JUMP_RESTORE. Success resumes at the original call site.
    SYS
    LI A, 127
    SET EX, ZERO
    SYS
.size siglongjmp, .-siglongjmp
.size _longjmp, .-_longjmp
.size longjmp, .-longjmp

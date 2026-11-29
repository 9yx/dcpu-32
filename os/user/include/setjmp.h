#ifndef _DCPU32_SETJMP_H
#define _DCPU32_SETJMP_H

typedef unsigned int jmp_buf[11];
typedef unsigned int sigjmp_buf[11];

#ifdef __cplusplus
extern "C" {
#endif

int setjmp(jmp_buf env) __attribute__((__returns_twice__));
int _setjmp(jmp_buf env) __attribute__((__returns_twice__));
int sigsetjmp(sigjmp_buf env, int savemask) __attribute__((__returns_twice__));
void longjmp(jmp_buf env, int value) __attribute__((__noreturn__));
void _longjmp(jmp_buf env, int value) __attribute__((__noreturn__));
void siglongjmp(sigjmp_buf env, int value) __attribute__((__noreturn__));

#ifdef __cplusplus
}
#endif
#endif

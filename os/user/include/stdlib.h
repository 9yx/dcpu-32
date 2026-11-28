#ifndef _DCPU32_STDLIB_H
#define _DCPU32_STDLIB_H

#define EXIT_SUCCESS 0
#define EXIT_FAILURE 1

#ifdef __cplusplus
extern "C" {
#endif
char *getenv(const char *name);
int atexit(void (*function)(void));
void exit(int status) __attribute__((__noreturn__));
void _Exit(int status) __attribute__((__noreturn__));
#ifdef __cplusplus
}
#endif

#endif

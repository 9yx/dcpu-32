#ifndef _DCPU32_TERM_H
#define _DCPU32_TERM_H

#ifdef __cplusplus
extern "C" {
#endif

typedef struct dcpu32_curses_terminal TERMINAL;

extern TERMINAL *cur_term;

int setupterm(const char *term, int filedes, int *errret);
int restartterm(const char *term, int filedes, int *errret);
TERMINAL *set_curterm(TERMINAL *terminal);
int del_curterm(TERMINAL *terminal);
int tigetflag(const char *code);
int tigetnum(const char *code);
char *tigetstr(const char *code);
char *tparm(const char *format, long p1, long p2, long p3, long p4,
            long p5, long p6, long p7, long p8, long p9);
char *tiparm(const char *format, ...);
int tputs(const char *string, int affected_lines, int (*output)(int));
int putp(const char *string);

#ifdef __cplusplus
}
#endif

#endif

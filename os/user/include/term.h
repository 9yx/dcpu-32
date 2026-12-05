#ifndef _DCPU32_TERM_H
#define _DCPU32_TERM_H

#ifdef __cplusplus
extern "C" {
#endif

typedef struct dcpu32_curses_terminal TERMINAL;

extern TERMINAL *cur_term;

int setupterm(const char *term, int filedes, int *errret);
TERMINAL *set_curterm(TERMINAL *terminal);
int del_curterm(TERMINAL *terminal);
int tigetflag(const char *code);
int tigetnum(const char *code);
char *tigetstr(const char *code);

#ifdef __cplusplus
}
#endif

#endif

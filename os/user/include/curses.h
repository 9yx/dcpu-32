#ifndef _DCPU32_CURSES_H
#define _DCPU32_CURSES_H

#include <stdbool.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct dcpu32_curses_window WINDOW;
typedef uint32_t chtype;

#define OK 0
#define ERR (-1)
#define A_NORMAL 0
#define A_BOLD (1U << 8)
#define A_REVERSE (1U << 9)
#define A_UNDERLINE (1U << 10)

extern WINDOW *stdscr;
extern int LINES;
extern int COLS;

WINDOW *initscr(void);
int endwin(void);
bool isendwin(void);
WINDOW *newwin(int rows, int cols, int row, int col);
int delwin(WINDOW *window);
int wmove(WINDOW *window, int row, int col);
int waddch(WINDOW *window, chtype cell);
int waddnstr(WINDOW *window, const char *text, int count);
int wattrset(WINDOW *window, int attributes);
int werase(WINDOW *window);
int wnoutrefresh(WINDOW *window);
int doupdate(void);
int wrefresh(WINDOW *window);
int cbreak(void);
int nocbreak(void);
int echo(void);
int noecho(void);
void wtimeout(WINDOW *window, int timeout);
int nodelay(WINDOW *window, bool enabled);
int wgetch(WINDOW *window);

#define move(row, col) wmove(stdscr, (row), (col))
#define addch(cell) waddch(stdscr, (cell))
#define waddstr(window, text) waddnstr((window), (text), -1)
#define addstr(text) waddstr(stdscr, (text))
#define addnstr(text, count) waddnstr(stdscr, (text), (count))
#define attrset(attributes) wattrset(stdscr, (attributes))
#define erase() werase(stdscr)
#define refresh() wrefresh(stdscr)
#define timeout(delay) wtimeout(stdscr, (delay))
#define getch() wgetch(stdscr)

#ifdef __cplusplus
}
#endif

#endif

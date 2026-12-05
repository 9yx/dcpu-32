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

#define KEY_DOWN 0x102
#define KEY_UP 0x103
#define KEY_LEFT 0x104
#define KEY_RIGHT 0x105
#define KEY_HOME 0x106
#define KEY_BACKSPACE 0x107
#define KEY_F0 0x108
#define KEY_F(number) (KEY_F0 + (number))
#define KEY_DC 0x14a
#define KEY_IC 0x14b
#define KEY_NPAGE 0x152
#define KEY_PPAGE 0x153
#define KEY_ENTER 0x157
#define KEY_BTAB 0x161
#define KEY_END 0x168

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
int scrollok(WINDOW *window, bool enabled);
int wsetscrreg(WINDOW *window, int top, int bottom);
int setscrreg(int top, int bottom);
int wscrl(WINDOW *window, int lines);
int scrl(int lines);
int scroll(WINDOW *window);
int wnoutrefresh(WINDOW *window);
int doupdate(void);
int wrefresh(WINDOW *window);
int cbreak(void);
int nocbreak(void);
int echo(void);
int noecho(void);
void wtimeout(WINDOW *window, int timeout);
int nodelay(WINDOW *window, bool enabled);
int keypad(WINDOW *window, bool enabled);
int notimeout(WINDOW *window, bool enabled);
int ungetch(int value);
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

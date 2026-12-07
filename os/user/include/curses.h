#ifndef _DCPU32_CURSES_H
#define _DCPU32_CURSES_H

#include <stdbool.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdint.h>
#include <wchar.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct dcpu32_curses_window WINDOW;
typedef struct dcpu32_curses_screen SCREEN;
typedef uint32_t chtype;
typedef uint32_t attr_t;
typedef struct {
    wchar_t _characters[6];
    attr_t _attributes;
    short _pair;
} cchar_t;

#define OK 0
#define ERR (-1)
#define A_NORMAL 0
#define A_BOLD (1U << 8)
#define A_REVERSE (1U << 9)
#define A_UNDERLINE (1U << 10)
#define A_STANDOUT (1U << 11)
#define A_ALTCHARSET (1U << 12)
#define A_CHARTEXT 0xffU
#define A_COLOR 0x7fff0000U
#define A_ATTRIBUTES (A_BOLD | A_REVERSE | A_UNDERLINE | A_STANDOUT | A_ALTCHARSET | A_COLOR)
#define COLOR_PAIR(pair) (((chtype)(pair) << 16) & A_COLOR)
#define PAIR_NUMBER(cell) ((int)(((chtype)(cell) & A_COLOR) >> 16))
#define COLOR_BLACK 0
#define COLOR_RED 1
#define COLOR_GREEN 2
#define COLOR_YELLOW 3
#define COLOR_BLUE 4
#define COLOR_MAGENTA 5
#define COLOR_CYAN 6
#define COLOR_WHITE 7
#define WA_NORMAL A_NORMAL
#define WA_BOLD A_BOLD
#define WA_REVERSE A_REVERSE
#define WA_UNDERLINE A_UNDERLINE
#define WA_STANDOUT A_STANDOUT
#define WA_ALTCHARSET A_ALTCHARSET

#define ACS_ULCORNER ((chtype)'l' | A_ALTCHARSET)
#define WACS_ULCORNER (__dcpu32_wacs('l'))
#define ACS_LLCORNER ((chtype)'m' | A_ALTCHARSET)
#define WACS_LLCORNER (__dcpu32_wacs('m'))
#define ACS_URCORNER ((chtype)'k' | A_ALTCHARSET)
#define WACS_URCORNER (__dcpu32_wacs('k'))
#define ACS_LRCORNER ((chtype)'j' | A_ALTCHARSET)
#define WACS_LRCORNER (__dcpu32_wacs('j'))
#define ACS_RTEE ((chtype)'u' | A_ALTCHARSET)
#define WACS_RTEE (__dcpu32_wacs('u'))
#define ACS_LTEE ((chtype)'t' | A_ALTCHARSET)
#define WACS_LTEE (__dcpu32_wacs('t'))
#define ACS_BTEE ((chtype)'v' | A_ALTCHARSET)
#define WACS_BTEE (__dcpu32_wacs('v'))
#define ACS_TTEE ((chtype)'w' | A_ALTCHARSET)
#define WACS_TTEE (__dcpu32_wacs('w'))
#define ACS_HLINE ((chtype)'q' | A_ALTCHARSET)
#define WACS_HLINE (__dcpu32_wacs('q'))
#define ACS_VLINE ((chtype)'x' | A_ALTCHARSET)
#define WACS_VLINE (__dcpu32_wacs('x'))
#define ACS_PLUS ((chtype)'n' | A_ALTCHARSET)
#define WACS_PLUS (__dcpu32_wacs('n'))
#define ACS_S1 ((chtype)'o' | A_ALTCHARSET)
#define WACS_S1 (__dcpu32_wacs('o'))
#define ACS_S9 ((chtype)'s' | A_ALTCHARSET)
#define WACS_S9 (__dcpu32_wacs('s'))
#define ACS_DIAMOND ((chtype)'`' | A_ALTCHARSET)
#define WACS_DIAMOND (__dcpu32_wacs('`'))
#define ACS_CKBOARD ((chtype)'a' | A_ALTCHARSET)
#define WACS_CKBOARD (__dcpu32_wacs('a'))
#define ACS_DEGREE ((chtype)'f' | A_ALTCHARSET)
#define WACS_DEGREE (__dcpu32_wacs('f'))
#define ACS_PLMINUS ((chtype)'g' | A_ALTCHARSET)
#define WACS_PLMINUS (__dcpu32_wacs('g'))
#define ACS_BULLET ((chtype)'~' | A_ALTCHARSET)
#define WACS_BULLET (__dcpu32_wacs('~'))
#define ACS_LARROW ((chtype)',' | A_ALTCHARSET)
#define WACS_LARROW (__dcpu32_wacs(','))
#define ACS_RARROW ((chtype)'+' | A_ALTCHARSET)
#define WACS_RARROW (__dcpu32_wacs('+'))
#define ACS_DARROW ((chtype)'.' | A_ALTCHARSET)
#define WACS_DARROW (__dcpu32_wacs('.'))
#define ACS_UARROW ((chtype)'-' | A_ALTCHARSET)
#define WACS_UARROW (__dcpu32_wacs('-'))
#define ACS_BOARD ((chtype)'h' | A_ALTCHARSET)
#define WACS_BOARD (__dcpu32_wacs('h'))
#define ACS_LANTERN ((chtype)'i' | A_ALTCHARSET)
#define WACS_LANTERN (__dcpu32_wacs('i'))
#define ACS_BLOCK ((chtype)'0' | A_ALTCHARSET)
#define WACS_BLOCK (__dcpu32_wacs('0'))

#define KEY_CODE_YES 0x100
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
extern WINDOW *curscr;
extern int LINES;
extern int COLS;
extern int COLORS;
extern int COLOR_PAIRS;

WINDOW *initscr(void);
SCREEN *newterm(const char *type, FILE *outfile, FILE *infile);
SCREEN *set_term(SCREEN *screen);
void delscreen(SCREEN *screen);
void use_env(bool enabled);
void filter(void);
void nofilter(void);
int ripoffline(int line, int (*init)(WINDOW *, int));
int slk_init(int format);
int slk_set(int number, const char *label, int justify);
int slk_wset(int number, const wchar_t *label, int justify);
char *slk_label(int number);
int slk_noutrefresh(void);
int slk_refresh(void);
int slk_clear(void);
int slk_restore(void);
int slk_touch(void);
int slk_attroff(chtype attrs);
int slk_attron(chtype attrs);
int slk_attrset(chtype attrs);
int slk_attr_off(attr_t attrs, void *opts);
int slk_attr_on(attr_t attrs, void *opts);
int slk_attr_set(attr_t attrs, short pair, void *opts);
int slk_color(short pair);
int endwin(void);
bool isendwin(void);
WINDOW *newwin(int rows, int cols, int row, int col);
WINDOW *subwin(WINDOW *parent, int rows, int cols, int row, int col);
WINDOW *derwin(WINDOW *parent, int rows, int cols, int row, int col);
WINDOW *dupwin(WINDOW *window);
int putwin(WINDOW *window, FILE *stream);
WINDOW *getwin(FILE *stream);
int scr_dump(const char *filename);
int scr_restore(const char *filename);
int scr_init(const char *filename);
int scr_set(const char *filename);
int mvwin(WINDOW *window, int row, int col);
int mvderwin(WINDOW *window, int row, int col);
int getbegy(const WINDOW *window);
int getbegx(const WINDOW *window);
int getcury(const WINDOW *window);
int getcurx(const WINDOW *window);
int getmaxy(const WINDOW *window);
int getmaxx(const WINDOW *window);
int getpary(const WINDOW *window);
int getparx(const WINDOW *window);
int touchwin(WINDOW *window);
int touchline(WINDOW *window, int start, int count);
int untouchwin(WINDOW *window);
int wtouchln(WINDOW *window, int start, int count, int changed);
bool is_linetouched(WINDOW *window, int line);
bool is_wintouched(WINDOW *window);
int syncok(WINDOW *window, bool enabled);
void wsyncup(WINDOW *window);
void wsyncdown(WINDOW *window);
void wcursyncup(WINDOW *window);
WINDOW *newpad(int rows, int cols);
WINDOW *subpad(WINDOW *parent, int rows, int cols, int row, int col);
int pnoutrefresh(WINDOW *pad, int pad_row, int pad_col,
                 int top, int left, int bottom, int right);
int prefresh(WINDOW *pad, int pad_row, int pad_col,
             int top, int left, int bottom, int right);
int pechochar(WINDOW *pad, chtype cell);
int pecho_wchar(WINDOW *pad, const cchar_t *cell);
int delwin(WINDOW *window);
int copywin(const WINDOW *source, WINDOW *destination, int source_row, int source_col,
            int top, int left, int bottom, int right, int overlay);
int overlay(const WINDOW *source, WINDOW *destination);
int overwrite(const WINDOW *source, WINDOW *destination);
int wmove(WINDOW *window, int row, int col);
int wdelch(WINDOW *window);
int mvwdelch(WINDOW *window, int row, int col);
int winsch(WINDOW *window, chtype cell);
int mvwinsch(WINDOW *window, int row, int col, chtype cell);
int winsnstr(WINDOW *window, const char *text, int count);
int mvwinsnstr(WINDOW *window, int row, int col, const char *text, int count);
int winsdelln(WINDOW *window, int lines);
int wdeleteln(WINDOW *window);
int winsertln(WINDOW *window);
int waddch(WINDOW *window, chtype cell);
int mvwaddch(WINDOW *window, int row, int col, chtype cell);
int waddchnstr(WINDOW *window, const chtype *cells, int count);
int mvwaddchnstr(WINDOW *window, int row, int col, const chtype *cells, int count);
int waddnstr(WINDOW *window, const char *text, int count);
int mvwaddnstr(WINDOW *window, int row, int col, const char *text, int count);
int wattrset(WINDOW *window, int attributes);
int wattron(WINDOW *window, int attributes);
int wattroff(WINDOW *window, int attributes);
int wattr_set(WINDOW *window, attr_t attributes, short pair, void *options);
int wattr_get(WINDOW *window, attr_t *attributes, short *pair, void *options);
int wattr_on(WINDOW *window, attr_t attributes, void *options);
int wattr_off(WINDOW *window, attr_t attributes, void *options);
int wcolor_set(WINDOW *window, short pair, void *options);
int wstandout(WINDOW *window);
int wstandend(WINDOW *window);
int wchgat(WINDOW *window, int count, attr_t attributes, short pair, const void *options);
int mvwchgat(WINDOW *window, int row, int col, int count, attr_t attributes, short pair,
             const void *options);
chtype termattrs(void);
attr_t term_attrs(void);
char *termname(void);
char *longname(void);
int baudrate(void);
bool has_ic(void);
bool has_il(void);
int beep(void);
int flash(void);
int napms(int milliseconds);
int delay_output(int milliseconds);
bool has_colors(void);
bool can_change_color(void);
int start_color(void);
int init_pair(short pair, short foreground, short background);
int pair_content(short pair, short *foreground, short *background);
const cchar_t *__dcpu32_wacs(int symbol);
int wborder(WINDOW *win, chtype left, chtype right, chtype top, chtype bottom,
            chtype tl, chtype tr, chtype bl, chtype br);
int wborder_set(WINDOW *win, const cchar_t *left, const cchar_t *right, const cchar_t *top,
                const cchar_t *bottom, const cchar_t *tl, const cchar_t *tr,
                const cchar_t *bl, const cchar_t *br);
int box(WINDOW *win, chtype vertical, chtype horizontal);
int box_set(WINDOW *win, const cchar_t *vertical, const cchar_t *horizontal);
int whline(WINDOW *win, chtype cell, int count);
int wvline(WINDOW *win, chtype cell, int count);
int mvwhline(WINDOW *win, int row, int col, chtype cell, int count);
int mvwvline(WINDOW *win, int row, int col, chtype cell, int count);
int whline_set(WINDOW *win, const cchar_t *cell, int count);
int wvline_set(WINDOW *win, const cchar_t *cell, int count);
int mvwhline_set(WINDOW *win, int row, int col, const cchar_t *cell, int count);
int mvwvline_set(WINDOW *win, int row, int col, const cchar_t *cell, int count);
int init_color(short color, short red, short green, short blue);
int color_content(short color, short *red, short *green, short *blue);
void wbkgdset(WINDOW *window, chtype background);
int wbkgd(WINDOW *window, chtype background);
chtype getbkgd(WINDOW *window);
void wbkgrndset(WINDOW *window, const cchar_t *background);
int wbkgrnd(WINDOW *window, const cchar_t *background);
int wgetbkgrnd(WINDOW *window, cchar_t *background);
int werase(WINDOW *window);
int wclear(WINDOW *window);
int wclrtoeol(WINDOW *window);
int wclrtobot(WINDOW *window);
int clearok(WINDOW *window, bool enabled);
int idlok(WINDOW *window, bool enabled);
void idcok(WINDOW *window, bool enabled);
void immedok(WINDOW *window, bool enabled);
int leaveok(WINDOW *window, bool enabled);
int def_prog_mode(void);
int def_shell_mode(void);
int reset_prog_mode(void);
int reset_shell_mode(void);
int savetty(void);
int resetty(void);
int mvcur(int old_row, int old_col, int row, int col);
void setsyx(int row, int col);
void __dcpu32_getsyx(int *row, int *col);
int curs_set(int visibility);
int scrollok(WINDOW *window, bool enabled);
int wsetscrreg(WINDOW *window, int top, int bottom);
int setscrreg(int top, int bottom);
int wscrl(WINDOW *window, int lines);
int scrl(int lines);
int scroll(WINDOW *window);
int wnoutrefresh(WINDOW *window);
int doupdate(void);
int wrefresh(WINDOW *window);
int wredrawln(WINDOW *window, int start, int count);
int redrawwin(WINDOW *window);
int typeahead(int fd);
int cbreak(void);
int nocbreak(void);
int raw(void);
int noraw(void);
int nl(void);
int nonl(void);
int halfdelay(int tenths);
int intrflush(WINDOW *window, bool enabled);
void qiflush(void);
void noqiflush(void);
int echo(void);
int noecho(void);
void wtimeout(WINDOW *window, int timeout);
int nodelay(WINDOW *window, bool enabled);
int meta(WINDOW *window, bool enabled);
int keypad(WINDOW *window, bool enabled);
int notimeout(WINDOW *window, bool enabled);
int ungetch(int value);
int flushinp(void);
int wgetch(WINDOW *window);
int mvwgetch(WINDOW *window, int row, int col);
char *keyname(int key);
char *key_name(wchar_t character);
char *unctrl(chtype cell);
wchar_t *wunctrl(const cchar_t *cell);
int printw(const char *format, ...);
int wprintw(WINDOW *window, const char *format, ...);
int mvprintw(int row, int col, const char *format, ...);
int mvwprintw(WINDOW *window, int row, int col, const char *format, ...);
int vw_printw(WINDOW *window, const char *format, va_list args);
int scanw(const char *format, ...);
int wscanw(WINDOW *window, const char *format, ...);
int mvscanw(int row, int col, const char *format, ...);
int mvwscanw(WINDOW *window, int row, int col, const char *format, ...);
int vw_scanw(WINDOW *window, const char *format, va_list args);
char erasechar(void);
char killchar(void);
int erasewchar(wchar_t *output);
int killwchar(wchar_t *output);
int wgetnstr(WINDOW *window, char *output, int count);
int wgetstr(WINDOW *window, char *output);
int mvwgetnstr(WINDOW *window, int row, int col, char *output, int count);
int mvwgetstr(WINDOW *window, int row, int col, char *output);
int wgetn_wstr(WINDOW *window, wint_t *output, int count);
int wget_wstr(WINDOW *window, wint_t *output);
int mvwgetn_wstr(WINDOW *window, int row, int col, wint_t *output, int count);
int mvwget_wstr(WINDOW *window, int row, int col, wint_t *output);
chtype winch(WINDOW *window);
chtype mvwinch(WINDOW *window, int row, int col);
/* Extraction buffers need one additional element for the terminating zero. */
int winchnstr(WINDOW *window, chtype *output, int count);
int mvwinchnstr(WINDOW *window, int row, int col, chtype *output, int count);
int winnstr(WINDOW *window, char *output, int count);
int mvwinnstr(WINDOW *window, int row, int col, char *output, int count);
int winnwstr(WINDOW *window, wchar_t *output, int count);
int mvwinnwstr(WINDOW *window, int row, int col, wchar_t *output, int count);
int win_wchnstr(WINDOW *window, cchar_t *output, int count);
int mvwin_wchnstr(WINDOW *window, int row, int col, cchar_t *output, int count);
int setcchar(cchar_t *cell, const wchar_t *characters, attr_t attributes, short pair,
             const void *options);
int getcchar(const cchar_t *cell, wchar_t *characters, attr_t *attributes, short *pair,
             void *options);
int wadd_wch(WINDOW *window, const cchar_t *cell);
int wadd_wchnstr(WINDOW *window, const cchar_t *cells, int count);
int mvwadd_wchnstr(WINDOW *window, int row, int col, const cchar_t *cells, int count);
int wins_wch(WINDOW *window, const cchar_t *cell);
int mvwins_wch(WINDOW *window, int row, int col, const cchar_t *cell);
int wins_nwstr(WINDOW *window, const wchar_t *text, int count);
int mvwins_nwstr(WINDOW *window, int row, int col, const wchar_t *text, int count);
int waddnwstr(WINDOW *window, const wchar_t *text, int count);
int win_wch(WINDOW *window, cchar_t *cell);
int wget_wch(WINDOW *window, wint_t *key);
int unget_wch(const wchar_t character);
int mvwadd_wch(WINDOW *window, int row, int col, const cchar_t *cell);
int mvwaddnwstr(WINDOW *window, int row, int col, const wchar_t *text, int count);
int mvwin_wch(WINDOW *window, int row, int col, cchar_t *cell);
int mvwget_wch(WINDOW *window, int row, int col, wint_t *key);
int wecho_wchar(WINDOW *window, const cchar_t *cell);
int wechochar(WINDOW *window, chtype cell);
int vidattr(chtype attributes);
int vidputs(chtype attributes, int (*output)(int));
int vid_attr(attr_t attributes, short pair, void *options);
int vid_puts(attr_t attributes, short pair, void *options, int (*output)(int));

#define __dcpu32_curses_coords(win, row, col, getrow, getcol) do { \
    const WINDOW *const __dcpu32_window = (win); \
    (row) = getrow(__dcpu32_window); \
    (col) = getcol(__dcpu32_window); \
} while (0)
#define getbegyx(win, row, col) __dcpu32_curses_coords(win, row, col, getbegy, getbegx)
#define getyx(win, row, col) __dcpu32_curses_coords(win, row, col, getcury, getcurx)
#define getmaxyx(win, row, col) __dcpu32_curses_coords(win, row, col, getmaxy, getmaxx)
#define getparyx(win, row, col) __dcpu32_curses_coords(win, row, col, getpary, getparx)
#define getsyx(row, col) do { \
    int __dcpu32_sy, __dcpu32_sx; \
    __dcpu32_getsyx(&__dcpu32_sy, &__dcpu32_sx); \
    (row) = __dcpu32_sy; \
    (col) = __dcpu32_sx; \
} while (0)

#define move(row, col) wmove(stdscr, (row), (col))
#define border(ls, rs, ts, bs, tl, tr, bl, br) wborder(stdscr, (ls), (rs), (ts), (bs), (tl), (tr), (bl), (br))
#define border_set(ls, rs, ts, bs, tl, tr, bl, br) wborder_set(stdscr, (ls), (rs), (ts), (bs), (tl), (tr), (bl), (br))
#define hline(cell, count) whline(stdscr, (cell), (count))
#define vline(cell, count) wvline(stdscr, (cell), (count))
#define mvhline(row, col, cell, count) mvwhline(stdscr, (row), (col), (cell), (count))
#define mvvline(row, col, cell, count) mvwvline(stdscr, (row), (col), (cell), (count))
#define hline_set(cell, count) whline_set(stdscr, (cell), (count))
#define vline_set(cell, count) wvline_set(stdscr, (cell), (count))
#define mvhline_set(row, col, cell, count) mvwhline_set(stdscr, (row), (col), (cell), (count))
#define mvvline_set(row, col, cell, count) mvwvline_set(stdscr, (row), (col), (cell), (count))
#define delch() wdelch(stdscr)
#define mvdelch(row, col) mvwdelch(stdscr, (row), (col))
#define insch(cell) winsch(stdscr, (cell))
#define mvinsch(row, col, cell) mvwinsch(stdscr, (row), (col), (cell))
#define ins_wch(cell) wins_wch(stdscr, (cell))
#define mvins_wch(row, col, cell) mvwins_wch(stdscr, (row), (col), (cell))
#define winsstr(win, text) winsnstr((win), (text), -1)
#define mvwinsstr(win, row, col, text) mvwinsnstr((win), (row), (col), (text), -1)
#define insnstr(text, count) winsnstr(stdscr, (text), (count))
#define insstr(text) winsstr(stdscr, (text))
#define mvinsnstr(row, col, text, count) mvwinsnstr(stdscr, (row), (col), (text), (count))
#define mvinsstr(row, col, text) mvwinsstr(stdscr, (row), (col), (text))
#define wins_wstr(win, text) wins_nwstr((win), (text), -1)
#define mvwins_wstr(win, row, col, text) mvwins_nwstr((win), (row), (col), (text), -1)
#define ins_nwstr(text, count) wins_nwstr(stdscr, (text), (count))
#define ins_wstr(text) wins_wstr(stdscr, (text))
#define mvins_nwstr(row, col, text, count) mvwins_nwstr(stdscr, (row), (col), (text), (count))
#define mvins_wstr(row, col, text) mvwins_wstr(stdscr, (row), (col), (text))
#define insdelln(lines) winsdelln(stdscr, (lines))
#define deleteln() wdeleteln(stdscr)
#define insertln() winsertln(stdscr)
#define addch(cell) waddch(stdscr, (cell))
#define mvaddch(row, col, cell) mvwaddch(stdscr, (row), (col), (cell))
#define waddchstr(win, cells) waddchnstr((win), (cells), -1)
#define mvwaddchstr(win, row, col, cells) mvwaddchnstr((win), (row), (col), (cells), -1)
#define addchstr(cells) waddchstr(stdscr, (cells))
#define addchnstr(cells, count) waddchnstr(stdscr, (cells), (count))
#define mvaddchstr(row, col, cells) mvwaddchstr(stdscr, (row), (col), (cells))
#define mvaddchnstr(row, col, cells, count) mvwaddchnstr(stdscr, (row), (col), (cells), (count))
#define waddstr(window, text) waddnstr((window), (text), -1)
#define addstr(text) waddstr(stdscr, (text))
#define addnstr(text, count) waddnstr(stdscr, (text), (count))
#define mvwaddstr(win, row, col, text) mvwaddnstr((win), (row), (col), (text), -1)
#define mvaddnstr(row, col, text, count) mvwaddnstr(stdscr, (row), (col), (text), (count))
#define mvaddstr(row, col, text) mvwaddstr(stdscr, (row), (col), (text))
#define attrset(attributes) wattrset(stdscr, (attributes))
#define attron(attributes) wattron(stdscr, (attributes))
#define attroff(attributes) wattroff(stdscr, (attributes))
#define attr_set(attributes, pair, options) wattr_set(stdscr, (attributes), (pair), (options))
#define attr_get(attributes, pair, options) wattr_get(stdscr, (attributes), (pair), (options))
#define attr_on(attributes, options) wattr_on(stdscr, (attributes), (options))
#define attr_off(attributes, options) wattr_off(stdscr, (attributes), (options))
#define color_set(pair, options) wcolor_set(stdscr, (pair), (options))
#define standout() wstandout(stdscr)
#define standend() wstandend(stdscr)
#define chgat(count, attributes, pair, options) wchgat(stdscr, (count), (attributes), (pair), (options))
#define mvchgat(row, col, count, attributes, pair, options) \
    mvwchgat(stdscr, (row), (col), (count), (attributes), (pair), (options))
#define bkgdset(background) wbkgdset(stdscr, (background))
#define bkgd(background) wbkgd(stdscr, (background))
#define bkgrndset(background) wbkgrndset(stdscr, (background))
#define bkgrnd(background) wbkgrnd(stdscr, (background))
#define getbkgrnd(background) wgetbkgrnd(stdscr, (background))
#define erase() werase(stdscr)
#define clear() wclear(stdscr)
#define clrtoeol() wclrtoeol(stdscr)
#define clrtobot() wclrtobot(stdscr)
#define refresh() wrefresh(stdscr)
#define timeout(delay) wtimeout(stdscr, (delay))
#define getch() wgetch(stdscr)
#define mvgetch(row, col) mvwgetch(stdscr, (row), (col))
#define inch() winch(stdscr)
#define mvinch(row, col) mvwinch(stdscr, (row), (col))
#define inchnstr(output, count) winchnstr(stdscr, (output), (count))
#define mvinchnstr(row, col, output, count) mvwinchnstr(stdscr, (row), (col), (output), (count))
#define winchstr(win, output) winchnstr((win), (output), -1)
#define mvwinchstr(win, row, col, output) mvwinchnstr((win), (row), (col), (output), -1)
#define inchstr(output) winchstr(stdscr, (output))
#define mvinchstr(row, col, output) mvwinchstr(stdscr, (row), (col), (output))
#define innstr(output, count) winnstr(stdscr, (output), (count))
#define mvinnstr(row, col, output, count) mvwinnstr(stdscr, (row), (col), (output), (count))
#define winstr(win, output) (winnstr((win), (output), -1) == ERR ? ERR : OK)
#define mvwinstr(win, row, col, output) (mvwinnstr((win), (row), (col), (output), -1) == ERR ? ERR : OK)
#define instr(output) winstr(stdscr, (output))
#define mvinstr(row, col, output) mvwinstr(stdscr, (row), (col), (output))
#define innwstr(output, count) winnwstr(stdscr, (output), (count))
#define mvinnwstr(row, col, output, count) mvwinnwstr(stdscr, (row), (col), (output), (count))
#define winwstr(win, output) (winnwstr((win), (output), -1) == ERR ? ERR : OK)
#define mvwinwstr(win, row, col, output) (mvwinnwstr((win), (row), (col), (output), -1) == ERR ? ERR : OK)
#define inwstr(output) winwstr(stdscr, (output))
#define mvinwstr(row, col, output) mvwinwstr(stdscr, (row), (col), (output))
#define add_wch(cell) wadd_wch(stdscr, (cell))
#define wadd_wchstr(win, cells) wadd_wchnstr((win), (cells), -1)
#define mvwadd_wchstr(win, row, col, cells) mvwadd_wchnstr((win), (row), (col), (cells), -1)
#define add_wchstr(cells) wadd_wchstr(stdscr, (cells))
#define add_wchnstr(cells, count) wadd_wchnstr(stdscr, (cells), (count))
#define mvadd_wchstr(row, col, cells) mvwadd_wchstr(stdscr, (row), (col), (cells))
#define mvadd_wchnstr(row, col, cells, count) mvwadd_wchnstr(stdscr, (row), (col), (cells), (count))
#define mvadd_wch(row, col, cell) mvwadd_wch(stdscr, (row), (col), (cell))
#define waddwstr(window, text) waddnwstr((window), (text), -1)
#define addnwstr(text, count) waddnwstr(stdscr, (text), (count))
#define addwstr(text) addnwstr((text), -1)
#define mvaddnwstr(row, col, text, count) mvwaddnwstr(stdscr, (row), (col), (text), (count))
#define mvwaddwstr(window, row, col, text) mvwaddnwstr((window), (row), (col), (text), -1)
#define mvaddwstr(row, col, text) mvaddnwstr((row), (col), (text), -1)
#define in_wch(cell) win_wch(stdscr, (cell))
#define mvin_wch(row, col, cell) mvwin_wch(stdscr, (row), (col), (cell))
#define in_wchnstr(output, count) win_wchnstr(stdscr, (output), (count))
#define mvin_wchnstr(row, col, output, count) mvwin_wchnstr(stdscr, (row), (col), (output), (count))
#define win_wchstr(win, output) win_wchnstr((win), (output), -1)
#define mvwin_wchstr(win, row, col, output) mvwin_wchnstr((win), (row), (col), (output), -1)
#define in_wchstr(output) win_wchstr(stdscr, (output))
#define mvin_wchstr(row, col, output) mvwin_wchstr(stdscr, (row), (col), (output))
#define get_wch(key) wget_wch(stdscr, (key))
#define mvget_wch(row, col, key) mvwget_wch(stdscr, (row), (col), (key))
#define getnstr(output, count) wgetnstr(stdscr, (output), (count))
#define getstr(output) wgetstr(stdscr, (output))
#define mvgetnstr(row, col, output, count) mvwgetnstr(stdscr, (row), (col), (output), (count))
#define mvgetstr(row, col, output) mvwgetstr(stdscr, (row), (col), (output))
#define getn_wstr(output, count) wgetn_wstr(stdscr, (output), (count))
#define get_wstr(output) wget_wstr(stdscr, (output))
#define mvgetn_wstr(row, col, output, count) mvwgetn_wstr(stdscr, (row), (col), (output), (count))
#define mvget_wstr(row, col, output) mvwget_wstr(stdscr, (row), (col), (output))
#define echo_wchar(cell) wecho_wchar(stdscr, (cell))
#define echochar(cell) wechochar(stdscr, (cell))

#ifdef __cplusplus
}
#endif

#endif

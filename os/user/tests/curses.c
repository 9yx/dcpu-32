#include <curses.h>
#include <stdlib.h>
#include <termios.h>
#include <unistd.h>

static void check(int condition) {
    if (!condition) {
        endwin();
        _Exit(1);
    }
}

void _start(void) {
    struct termios before, during, after;
    check(tcgetattr(0, &before) == 0);
    WINDOW *main_window = initscr();
    check(main_window != NULL && main_window == stdscr && LINES >= 5 && COLS >= 24);
    check(cbreak() == OK && noecho() == OK);
    check(tcgetattr(0, &during) == 0 && !(during.c_lflag & (ICANON | ECHO)));
    check(move(-1, 0) == ERR);
    check(addstr("Curses on DCPU-32") == OK);
    check(wnoutrefresh(stdscr) == OK);

    WINDOW *window = newwin(2, 20, 2, 3);
    check(window != NULL);
    check(wattrset(window, A_REVERSE) == OK && waddstr(window, "Press q") == OK);
    check(wnoutrefresh(window) == OK);
    check(doupdate() == OK);

    check(wmove(window, 0, 0) == OK && waddch(window, 'T') == OK);
    check(wrefresh(window) == OK);
    check(delwin(window) == OK);
    check(nodelay(stdscr, true) == OK);
    check(getch() == ERR);
    check(nodelay(stdscr, false) == OK);
    check(move(4, 0) == OK && addstr("READY") == OK && refresh() == OK);
    check(getch() == 'q');
    check(endwin() == OK && isendwin());
    check(tcgetattr(0, &after) == 0 && after.c_lflag == before.c_lflag);
    for (unsigned int i = 0; i < NCCS; i++) check(after.c_cc[i] == before.c_cc[i]);
    check(write(1, "curses ok\n", 10) == 10);
    _Exit(0);
}

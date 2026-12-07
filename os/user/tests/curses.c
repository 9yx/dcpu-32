#include <curses.h>
#include <fcntl.h>
#include <limits.h>
#include <locale.h>
#include <poll.h>
#include <stdlib.h>
#include <stdio.h>
#include <string.h>
#include <sys/wait.h>
#include <term.h>
#include <termios.h>
#include <time.h>
#include <unctrl.h>
#include <unistd.h>

static void check(int condition) {
    if (!condition) {
        endwin();
        _Exit(1);
    }
}

static FILE *open_terminal(int *master, unsigned short rows, unsigned short cols) {
    *master = posix_openpt(O_RDWR | O_NOCTTY);
    check(*master >= 0 && grantpt(*master) == 0 && unlockpt(*master) == 0);
    char path[32];
    check(ptsname_r(*master, path, sizeof(path)) == 0);
    int slave = open(path, O_RDWR | O_NOCTTY);
    struct winsize size = { .ws_row = rows, .ws_col = cols };
    check(slave >= 0 && tcsetwinsize(*master, &size) == 0);
    FILE *stream = fdopen(slave, "r+");
    check(stream != NULL);
    return stream;
}

static void check_terminal_output(int master, const char *expected) {
    char output[512];
    ssize_t count = read(master, output, sizeof(output) - 1);
    check(count > 0);
    output[count] = 0;
    check(strstr(output, expected) != NULL);
}

static WINDOW *reserved_lines[5];
static int reserved_count;

static int tiny_reservations;

static int initialize_tiny_line(WINDOW *window, int columns) {
    check(tiny_reservations < 2 && columns == 25);
    check(tiny_reservations == 0 ? window != NULL && getmaxy(window) == 1 : window == NULL);
    tiny_reservations++;
    return OK;
}

static int initialize_reserved_line(WINDOW *window, int columns) {
    const int rows[] = {0, 8, 1, 7, 2};
    check(reserved_count < 5 && window != NULL && columns == 35);
    check(getmaxy(window) == 1 && getmaxx(window) == columns);
    check(getbegy(window) == rows[reserved_count]);
    check(waddch(window, 'A' + reserved_count) == OK && wnoutrefresh(window) == OK);
    reserved_lines[reserved_count++] = window;
    return OK;
}

static void check_multiple_screens(void) {
    int master_a, master_b;
    FILE *a = open_terminal(&master_a, 9, 35);
    FILE *b = open_terminal(&master_b, 6, 25);
    check(ripoffline(0, initialize_reserved_line) == OK);
    for (int i = 0; i < 6; i++)
        check(ripoffline(i % 2 ? -7 : 7, initialize_reserved_line) == OK);
    check(newterm("v-invalid", a, a) == NULL && stdscr == NULL && reserved_count == 0);
    SCREEN *first = newterm("vt510-test", a, a);
    check(first != NULL && LINES == 4 && COLS == 35 && cur_term != NULL && reserved_count == 5);
    check(getbegy(stdscr) == 0 && getmaxy(stdscr) == 4 && getmaxy(curscr) == 9);
    check(newwin(1, 1, LINES, 0) == NULL);
    TERMINAL *term_a = cur_term;
    WINDOW *window_a = stdscr;
    check(start_color() == OK && COLORS == 8);
    check(addstr("FIRST-PTY") == OK && refresh() == OK);
    check_terminal_output(master_a, "FIRST-PTY");
    int row, col;
    getsyx(row, col);
    check(row == 3 && col == 9);
    check((mvwinch(curscr, 0, 0) & A_CHARTEXT) == 'A');
    check((mvwinch(curscr, 3, 0) & A_CHARTEXT) == 'F');
    check((mvwinch(curscr, 8, 0) & A_CHARTEXT) == 'B');

    WINDOW *pad = newpad(1, 2);
    check(pad != NULL && waddch(pad, 'P') == OK);
    check(pnoutrefresh(pad, 0, 0, 4, 0, 4, 1) == ERR);
    check(prefresh(pad, 0, 0, 3, 0, 3, 1) == OK);
    check((mvwinch(curscr, 6, 0) & A_CHARTEXT) == 'P');
    check((mvwinch(curscr, 7, 0) & A_CHARTEXT) == 'D');
    check(delwin(pad) == OK);

    FILE *snapshot = tmpfile();
    check(snapshot != NULL && putwin(reserved_lines[1], snapshot) == OK);
    rewind(snapshot);
    WINDOW *restored = getwin(snapshot);
    check(restored != NULL && fclose(snapshot) == 0 && getbegy(restored) == 8);
    check(wmove(restored, 0, 0) == OK && waddch(restored, 'R') == OK && wrefresh(restored) == OK);
    check((mvwinch(curscr, 8, 0) & A_CHARTEXT) == 'R' && delwin(restored) == OK);

    check(ungetch('A') == OK);
    WINDOW *parent = newwin(2, 4, 2, 31);
    check(parent != NULL && derwin(parent, 1, 2, 1, 1) != NULL);

    SCREEN *second = newterm("vt510-test", b, b);
    check(second != NULL && second != first && LINES == 6 && COLS == 25 && reserved_count == 5);
    check(stdscr != window_a && cur_term != term_a && COLORS == 0);
    WINDOW *window_b = stdscr;
    check(wrefresh(window_a) == ERR && delwin(window_a) == ERR);
    check(addstr("SECOND-PTY") == OK && refresh() == OK);
    check_terminal_output(master_b, "SECOND-PTY");
    check(nodelay(window_b, true) == OK && getch() == ERR);
    check(write(master_b, "b", 1) == 1 && getch() == 'b');

    check(set_term(first) == second && stdscr == window_a && cur_term == term_a);
    check(LINES == 4 && COLS == 35 && COLORS == 8 && getch() == 'A');
    check(write(master_a, "a", 1) == 1 && getch() == 'a');
    check((mvwinch(window_a, 0, 0) & A_CHARTEXT) == 'F');
    check(endwin() == OK && set_term(second) == first);
    delscreen(first);
    check(stdscr == window_b && (mvwinch(window_b, 0, 0) & A_CHARTEXT) == 'S');
    check(write(fileno(a), "z", 1) == 1 && fclose(a) == 0 && close(master_a) == 0);
    check(endwin() == OK);
    delscreen(second);
    check(stdscr == NULL && curscr == NULL && cur_term == NULL && LINES == 0 && COLS == 0);

    struct winsize tiny = { .ws_row = 2, .ws_col = 25 };
    check(tcsetwinsize(master_b, &tiny) == 0);
    check(ripoffline(1, initialize_tiny_line) == OK && ripoffline(-1, initialize_tiny_line) == OK);
    SCREEN *third = newterm("vt510-test", b, b);
    check(third != NULL && tiny_reservations == 2 && LINES == 1 && getmaxy(curscr) == 2);
    check(endwin() == OK);
    delscreen(third);
    check(write(fileno(b), "z", 1) == 1 && fclose(b) == 0 && close(master_b) == 0);
}

static int initialize_label_neighbor(WINDOW *window, int columns) {
    check(window != NULL && columns == 80 && getbegy(window) == 6);
    check(waddch(window, 'R') == OK && wnoutrefresh(window) == OK);
    return OK;
}

static void check_soft_labels(void) {
    int master;
    FILE *terminal = open_terminal(&master, 8, 80);
    check(slk_init(-1) == ERR && slk_set(1, "off", 0) == ERR);
    check(slk_init(0) == OK && ripoffline(-1, initialize_label_neighbor) == OK);
    SCREEN *emulated = newterm("vt510-test", terminal, terminal);
    check(emulated != NULL && LINES == 6);
    check(slk_set(0, "bad", 0) == ERR && slk_set(1, "bad", 3) == ERR);
    check(slk_set(1, "  Left  ", 0) == OK && strcmp(slk_label(1), "Left") == 0);
    check(slk_wset(4, L"Mid", 1) == OK && slk_set(6, "Right", 2) == OK);
    check(slk_set(8, "abcdefghijk", 0) == OK && strcmp(slk_label(8), "abcdefgh") == 0);
    check(slk_set(8, NULL, 0) == OK && strcmp(slk_label(8), "") == 0);
    check(start_color() == OK && init_pair(1, COLOR_GREEN, COLOR_BLACK) == OK);
    check(slk_attr_set(WA_BOLD, 0, NULL) == OK && slk_color(1) == OK);
    check(slk_attr_on(WA_UNDERLINE, NULL) == OK && slk_attroff(A_UNDERLINE) == OK);
    check(slk_attr_off(WA_BOLD, &master) == ERR);
    check(slk_noutrefresh() == OK);
    check((mvwinch(curscr, 7, 0) & A_CHARTEXT) == ' ');
    check(doupdate() == OK);
    chtype cell = mvwinch(curscr, 7, 0);
    check((cell & (A_CHARTEXT | A_BOLD | A_UNDERLINE)) == ('L' | A_BOLD) && PAIR_NUMBER(cell) == 1);
    check((mvwinch(curscr, 7, 34) & A_CHARTEXT) == 'M');
    check((mvwinch(curscr, 7, 59) & A_CHARTEXT) == 'R');
    check((mvwinch(curscr, 6, 0) & A_CHARTEXT) == 'R');
    check(setlocale(LC_CTYPE, "ru_RU.CP1251") != NULL);
    check(slk_set(2, " \xc6\xff ", 2) == OK && strcmp(slk_label(2), "\xc6\xff") == 0);
    check(setlocale(LC_CTYPE, "C.UTF-8") != NULL);
    check(strcmp(slk_label(2), "\xd0\x96\xd1\x8f") == 0);
    check(slk_wset(3, L" \u754c\u0301 ", 2) == OK);
    check(strcmp(slk_label(3), "\xe7\x95\x8c\xcc\x81") == 0);
    check(slk_set(8, "abcdefg\xe7\x95\x8c", 0) == OK && strcmp(slk_label(8), "abcdefg") == 0);
    check(slk_set(8, "\xff", 0) == ERR && strcmp(slk_label(8), "abcdefg") == 0);
    check(slk_refresh() == OK);
    cchar_t label_cell;
    wchar_t label_text[8];
    attr_t label_attributes;
    short label_pair;
    check(mvwin_wch(curscr, 7, 22, &label_cell) == OK);
    check(getcchar(&label_cell, label_text, &label_attributes, &label_pair, NULL) == OK);
    check(wcscmp(label_text, L"\u754c\u0301") == 0 && label_pair == 1);
    check(setlocale(LC_CTYPE, "C") != NULL);
    check(slk_clear() == OK && (mvwinch(curscr, 7, 0) & A_CHARTEXT) == ' ');
    check(strcmp(slk_label(1), "Left") == 0);
    check(slk_restore() == OK && (mvwinch(curscr, 7, 0) & A_CHARTEXT) == 'L');
    check(slk_touch() == OK && slk_refresh() == OK);
    check(endwin() == OK);
    delscreen(emulated);

    check(slk_init(1) == OK);
    emulated = newterm("vt510-test", terminal, terminal);
    check(emulated != NULL && LINES == 7);
    check(slk_set(5, "Z", 2) == OK && slk_refresh() == OK);
    check((mvwinch(curscr, 7, 55) & A_CHARTEXT) == 'Z');
    check(endwin() == OK);
    delscreen(emulated);
    check(fclose(terminal) == 0 && close(master) == 0);

    terminal = open_terminal(&master, 8, 80);
    check(slk_init(1) == OK);
    SCREEN *hardware = newterm("v-label", terminal, terminal);
    check(hardware != NULL && LINES == 8);
    check(slk_set(1, "F1", 1) == OK && slk_noutrefresh() == OK);
    struct pollfd ready = { .fd = master, .events = POLLIN };
    check(poll(&ready, 1, 0) == 0);
    check(doupdate() == OK);
    check_terminal_output(master, "H1[   F1   ]");
    check(slk_clear() == OK);
    check_terminal_output(master, "HIDE-LABELS");
    check(slk_restore() == OK);
    check_terminal_output(master, "SHOW-LABELS");
    check(slk_touch() == OK && slk_refresh() == OK);
    check_terminal_output(master, "H1[   F1   ]");
    check(setlocale(LC_CTYPE, "C.UTF-8") != NULL);
    check(slk_wset(2, L"\u754c\u0301!", 1) == OK && slk_refresh() == OK);
    check_terminal_output(master, "H2[  \xe7\x95\x8c\xcc\x81!   ]");
    check(setlocale(LC_CTYPE, "C") != NULL);
    check(endwin() == OK);
    delscreen(hardware);
    check(fclose(terminal) == 0 && close(master) == 0);
}

static char captured[32];
static unsigned int received;

static int capture(int byte) {
    check(received < sizeof(captured) - 1);
    captured[received++] = (char)byte;
    captured[received] = 0;
    return -1; /* tputs() ignores the callback return value. */
}

static int capture_replacing_terminal(int byte) {
    if (received == 0) {
        int status;
        check(del_curterm(cur_term) == OK);
        check(setupterm("dumb", 1, &status) == OK && status == 1);
    }
    return capture(byte);
}

static void check_video_attributes(void) {
    int status;
    check(setupterm("vt510-test", 2, &status) == OK && status == 1);
    received = 0;
    check(vidputs(A_BOLD | A_UNDERLINE, capture) == OK);
    check(strcmp(captured, "\033(B\033[00m\033[01m\033[04m\033[39;49m") == 0);
    check(vid_puts(WA_BOLD, 0, (void *)1, capture) == ERR);
    check(vid_puts(WA_BOLD, -1, NULL, capture) == ERR && vidputs(A_NORMAL, NULL) == ERR);
    check(del_curterm(cur_term) == OK);

    check(setupterm("term-wide", 2, &status) == OK && status == 1);
    struct timespec begin, finish;
    received = 0;
    check(clock_gettime(CLOCK_MONOTONIC, &begin) == 0);
    check(vid_puts(WA_BOLD | WA_UNDERLINE, 2, NULL, capture_replacing_terminal) == OK);
    check(clock_gettime(CLOCK_MONOTONIC, &finish) == 0);
    check((finish.tv_sec - begin.tv_sec) * 1000000000L + finish.tv_nsec - begin.tv_nsec >= 2000000);
    check(strcmp(captured, "\033[0;1;4mP(2)") == 0 && strcmp(termname(), "dumb") == 0);
    check(del_curterm(cur_term) == OK);

    int output[2], saved = dup(1);
    check(saved >= 0 && pipe(output) == 0 && fflush(stdout) == 0 && dup2(output[1], 1) == 1);
    check(close(output[1]) == 0 && setupterm("term-wide", 2, &status) == OK);
    check(vidattr(A_BOLD) == OK && vid_attr(WA_UNDERLINE, 3, NULL) == OK);
    check(fflush(stdout) == 0 && dup2(saved, 1) == 1 && close(saved) == 0);
    char commands[64] = {0};
    check(read(output[0], commands, sizeof(commands) - 1) > 0);
    check(strcmp(commands, "\033[0;1;24m\033[0;22;4mP(3)") == 0);
    check(close(output[0]) == 0 && del_curterm(cur_term) == OK);

    int master;
    FILE *terminal = open_terminal(&master, 9, 35);
    SCREEN *active = newterm("vt510-test", terminal, terminal);
    check(active != NULL && start_color() == OK && init_pair(1, COLOR_RED, COLOR_BLUE) == OK);
    received = 0;
    check(vidputs(A_BOLD | COLOR_PAIR(1), capture) == OK);
    check(strcmp(captured, "\033(B\033[00m\033[01m\033[31m\033[44m") == 0);
    unsigned int emitted = received;
    check(vid_puts(WA_BOLD, 2, NULL, capture) == ERR && received == emitted);
    attr_t attributes;
    short pair;
    check(wattr_get(stdscr, &attributes, &pair, NULL) == OK && attributes == WA_NORMAL && pair == 0);
    check(endwin() == OK);
    delscreen(active);
    check(fclose(terminal) == 0 && close(master) == 0);
}

static void check_capability_output(void) {
    const char *cup = tigetstr("cup");
    check(cup != NULL && cup != (char *)-1);
    const char *move_cursor = tparm(cup, 4L, 17L, 0, 0, 0, 0, 0, 0, 0);
    check(move_cursor != NULL && strcmp(move_cursor, "\033[05;18H$<1/>") == 0);
    struct timespec before, after;
    check(clock_gettime(CLOCK_MONOTONIC, &before) == 0);
    check(tputs(move_cursor, 1, capture) == OK);
    check(clock_gettime(CLOCK_MONOTONIC, &after) == 0);
    long elapsed = after.tv_nsec - before.tv_nsec;
    if (after.tv_sec > before.tv_sec) elapsed += 1000000000;
    check(elapsed >= 1000000);
    check(strcmp(captured, "\033[05;18H") == 0);
    check(putp(move_cursor) == OK && fflush(stdout) == 0);

    const char *choice = tiparm("%?%p1%{8}%<%tlow%e%p1%{16}%<%tmid%ehigh%;", 9);
    check(choice != NULL && strcmp(choice, "mid") == 0);
    const char *last = tparm("%p9%d", 0, 0, 0, 0, 0, 0, 0, 0, 29L);
    check(last != NULL && strcmp(last, "29") == 0);
    last = tiparm("%p9%d", 0, 0, 0, 0, 0, 0, 0, 0, 31);
    check(last != NULL && strcmp(last, "31") == 0);
    check(tiparm("%s") == NULL);
    check(tparm("%d", 0, 0, 0, 0, 0, 0, 0, 0, 0) == NULL);
}

static void check_string_parameters(void) {
    const char *format = tigetstr("pfx");
    check(format != NULL && format != (char *)-1);
    const char *text = tparm(format, 7L, (long)(uintptr_t)"abcdef", 0, 0, 0, 0, 0, 0, 0);
    check(text != NULL && strcmp(text, "[7:6:abc  ]") == 0);
    text = tiparm(format, 2, "abc");
    check(text != NULL && strcmp(text, "[2:3:abc  ]") == 0);
    text = tiparm(tigetstr("pfxl"), 3, "left", "right");
    check(text != NULL && strcmp(text, "left:right") == 0);
    text = tiparm("%p1%l%d:%p1%5.2s", "abcd");
    check(text != NULL && strcmp(text, "4:   ab") == 0);
    text = tiparm("%p1%l%d", (const char *)NULL);
    check(text != NULL && strcmp(text, "0") == 0);
    check(tiparm(tigetstr("vpa"), 1) == NULL);
    check(tiparm(tigetstr("hpa"), 1) == NULL);
    check(tiparm(tigetstr("pfkey"), 1, "key") == NULL);
}

static size_t read_terminal_output(int master, char *bytes, size_t capacity) {
    struct pollfd input = { .fd = master, .events = POLLIN };
    size_t length = 0;
    for (;;) {
        int ready = poll(&input, 1, 0);
        check(ready >= 0);
        if (ready == 0)
            break;
        check((input.revents & POLLIN) != 0 && length < capacity - 1);
        ssize_t count = read(master, bytes + length, capacity - 1 - length);
        check(count > 0);
        length += (size_t)count;
    }
    bytes[length] = 0;
    return length;
}

static void check_immediate_refresh(void) {
    int master;
    FILE *terminal = open_terminal(&master, 9, 35);
    SCREEN *active = newterm("vt510-test", terminal, terminal);
    check(active != NULL);
    WINDOW *window = newwin(2, 9, 1, 2);
    check(window != NULL && wrefresh(window) == OK);
    char output[512];
    check(read_terminal_output(master, output, sizeof(output)) > 0);
    check(waddstr(window, "hidden") == OK);
    check(read_terminal_output(master, output, sizeof(output)) == 0);

    immedok(window, true);
    check(wmove(window, 0, 0) == OK);
    check(read_terminal_output(master, output, sizeof(output)) == 0);
    check(waddstr(window, "BATCH") == OK);
    check(read_terminal_output(master, output, sizeof(output)) > 0 && strstr(output, "BATCH") != NULL);
    check(wclrtoeol(window) == OK);
    check(read_terminal_output(master, output, sizeof(output)) > 0);
    check((mvwinch(curscr, 1, 7) & A_CHARTEXT) == ' ');
    check(wmove(window, 1, 7) == OK && waddwstr(window, L"R!") == ERR);
    check(read_terminal_output(master, output, sizeof(output)) > 0 && strstr(output, "R!") != NULL);

    WINDOW *clone = dupwin(window);
    check(clone != NULL && wmove(clone, 0, 0) == OK && winsstr(clone, "INS") == OK);
    check(read_terminal_output(master, output, sizeof(output)) > 0 && strstr(output, "INS") != NULL);
    FILE *saved = tmpfile();
    check(saved != NULL && putwin(clone, saved) == OK && fseek(saved, 0, SEEK_SET) == 0);
    WINDOW *restored = getwin(saved);
    check(restored != NULL && wmove(restored, 0, 0) == OK && waddstr(restored, "RESTORE") == OK);
    check(read_terminal_output(master, output, sizeof(output)) > 0 && strstr(output, "TORE") != NULL);
    check((mvwinch(curscr, 1, 2) & A_CHARTEXT) == 'R');
    check(fclose(saved) == 0 && delwin(restored) == OK && delwin(clone) == OK);

    check(wclear(window) == OK);
    check(read_terminal_output(master, output, sizeof(output)) > 0 && strstr(output, "\033[02J") != NULL);
    immedok(window, false);
    check(waddch(window, 'L') == OK);
    check(read_terminal_output(master, output, sizeof(output)) == 0);
    check(wechochar(window, 'E' | A_BOLD) == OK);
    check(read_terminal_output(master, output, sizeof(output)) > 0 && strstr(output, "\033[01mE") != NULL);
    check((mvwinch(curscr, 1, 2) & A_CHARTEXT) == 'L');
    check((mvwinch(curscr, 1, 3) & (A_CHARTEXT | A_BOLD)) == ('E' | A_BOLD));
    check(endwin() == OK);
    delscreen(active);
    check(fclose(terminal) == 0 && close(master) == 0);
}

static void check_terminal_character_editing(void) {
    int master;
    FILE *terminal = open_terminal(&master, 7, 48);
    SCREEN *active = newterm("vt510-test", terminal, terminal);
    check(active != NULL && COLS == 48 && has_ic());
    const char text[] = "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdef";
    WINDOW *window = newwin(1, COLS, 2, 0);
    check(window != NULL && waddstr(window, text) == OK && wrefresh(window) == OK);
    char output[512], row[49];
    check(read_terminal_output(master, output, sizeof(output)) > 0);

    check(mvwinsch(window, 0, 3, 'X' | A_BOLD) == OK && wrefresh(window) == OK);
    check(read_terminal_output(master, output, sizeof(output)) > 0);
    check(strstr(output, "\033[@") != NULL && strstr(output, "\033[01mX") != NULL);
    check(strstr(output, "456789ABC") == NULL);
    check((mvwinch(curscr, 2, 3) & (A_CHARTEXT | A_BOLD)) == ('X' | A_BOLD));
    check((mvwinch(curscr, 2, 4) & A_CHARTEXT) == '3');

    check(mvwdelch(window, 0, 3) == OK && wrefresh(window) == OK);
    check(read_terminal_output(master, output, sizeof(output)) > 0);
    check(strstr(output, "\033[1P") != NULL && strstr(output, "\033[K") != NULL);
    check(wmove(curscr, 2, 0) == OK && winnstr(curscr, row, sizeof(text) - 1) == sizeof(text) - 1);
    check(strcmp(row, text) == 0);

    check(mvwinsch(window, 0, 3, 'Y') == OK && wnoutrefresh(window) == OK);
    idcok(window, false);
    check(doupdate() == OK && read_terminal_output(master, output, sizeof(output)) > 0);
    check(strstr(output, "\033[@") == NULL && strstr(output, "456789ABC") != NULL);
    check(mvwdelch(window, 0, 3) == OK && wrefresh(window) == OK);
    check(read_terminal_output(master, output, sizeof(output)) > 0 && strstr(output, "\033[1P") == NULL);
    idcok(window, true);
    check(mvwinsch(window, 0, 3, 'Z') == OK && wrefresh(window) == OK);
    check(read_terminal_output(master, output, sizeof(output)) > 0 && strstr(output, "\033[@") != NULL);

    WINDOW *partial = newwin(1, COLS - 1, 3, 0);
    check(partial != NULL && waddstr(partial, text) == OK && wrefresh(partial) == OK);
    check(read_terminal_output(master, output, sizeof(output)) > 0);
    check(mvwinsch(partial, 0, 3, 'P') == OK && wrefresh(partial) == OK);
    check(read_terminal_output(master, output, sizeof(output)) > 0 && strstr(output, "\033[@") == NULL);
    check((mvwinch(curscr, 3, 3) & A_CHARTEXT) == 'P');
    check(endwin() == OK);
    delscreen(active);
    check(fclose(terminal) == 0 && close(master) == 0);
}

static void check_terminal_line_editing(void) {
    int master;
    FILE *terminal = open_terminal(&master, 6, 20);
    SCREEN *active = newterm("vt510-test", terminal, terminal);
    check(active != NULL && LINES == 6 && COLS == 20 && scrollok(stdscr, true) == OK);
    for (int row = 0; row < 6; ++row) {
        char text[12];
        memset(text, 'A' + row, sizeof(text) - 1);
        text[sizeof(text) - 1] = '\0';
        check(mvaddstr(row, 0, text) == OK);
    }
    char output[512];
    check(refresh() == OK && read_terminal_output(master, output, sizeof(output)) > 0);

    check(wscrl(stdscr, 1) == OK && refresh() == OK);
    check(read_terminal_output(master, output, sizeof(output)) > 0 && strstr(output, "\033D") == NULL);
    check((mvwinch(curscr, 0, 0) & A_CHARTEXT) == 'B');

    check(idlok(stdscr, true) == OK && wscrl(stdscr, 1) == OK && refresh() == OK);
    check(read_terminal_output(master, output, sizeof(output)) > 0);
    check(strstr(output, "\033[1;6r") != NULL && strstr(output, "\033[06;1H\033D") != NULL);
    check(strstr(output, "CCCC") == NULL && strstr(output, "\033[K") != NULL);
    check((mvwinch(curscr, 0, 0) & A_CHARTEXT) == 'C' && (mvwinch(curscr, 5, 0) & A_CHARTEXT) == ' ');

    check(wscrl(stdscr, -1) == OK && refresh() == OK);
    check(read_terminal_output(master, output, sizeof(output)) > 0);
    check(strstr(output, "\033[01;1H\033[01L") != NULL && strstr(output, "CCCC") == NULL);
    check((mvwinch(curscr, 0, 0) & A_CHARTEXT) == ' ' && (mvwinch(curscr, 1, 0) & A_CHARTEXT) == 'C');

    check(wscrl(stdscr, -1) == OK && wnoutrefresh(stdscr) == OK);
    check(idlok(stdscr, false) == OK && doupdate() == OK);
    check(read_terminal_output(master, output, sizeof(output)) > 0 && strstr(output, "\033[01L") == NULL);
    check((mvwinch(curscr, 2, 0) & A_CHARTEXT) == 'C');
    check(idlok(NULL, true) == ERR);

    check(idlok(stdscr, true) == OK && write(fileno(terminal), "external", 8) == 8);
    check(wscrl(stdscr, 1) == OK && refresh() == OK);
    check(read_terminal_output(master, output, sizeof(output)) > 0 && strstr(output, "external") != NULL);
    check(strstr(output, "\033D") == NULL && (mvwinch(curscr, 1, 0) & A_CHARTEXT) == 'C');
    check(endwin() == OK);
    delscreen(active);
    check(fclose(terminal) == 0 && close(master) == 0);
}

static void check_redraw(void) {
    int master, gate[2];
    FILE *terminal = open_terminal(&master, 9, 35);
    SCREEN *active = newterm("vt510-test", terminal, terminal);
    check(active != NULL);
    WINDOW *window = newwin(3, 8, 2, 4);
    WINDOW *neighbor = newwin(1, 10, 3, 16);
    check(window != NULL && neighbor != NULL);
    for (int row = 0; row < 3; ++row)
        check(wmove(window, row, 0) == OK && waddstr(window, "REDRAW") == OK && waddch(window, '1' + row) == OK);
    check(waddstr(neighbor, "NEIGHBOR") == OK);
    check(wnoutrefresh(window) == OK && wnoutrefresh(neighbor) == OK && doupdate() == OK);
    char output[512], byte;
    check(read_terminal_output(master, output, sizeof(output)) > 0 && strstr(output, "REDRAW2") != NULL);

    const char damage[] = "\033[04;5Hbroken";
    check(write(fileno(terminal), damage, sizeof(damage) - 1) == sizeof(damage) - 1);
    check(read_terminal_output(master, output, sizeof(output)) > 0 && strstr(output, "broken") != NULL);
    check(wredrawln(window, 1, 1) == OK && is_linetouched(window, 1) && !is_linetouched(window, 0));
    check((mvwinch(curscr, 3, 4) & A_CHARTEXT) == 'R');
    check(pipe(gate) == 0 && typeahead(gate[0]) == OK && write(gate[1], "p", 1) == 1);
    check(wnoutrefresh(window) == OK && doupdate() == OK);
    check(read_terminal_output(master, output, sizeof(output)) == 0);
    check(read(gate[0], &byte, 1) == 1 && byte == 'p');
    check(doupdate() == OK);
    check(read_terminal_output(master, output, sizeof(output)) > 0 && strstr(output, "REDRAW2") != NULL);
    check(strstr(output, "REDRAW1") == NULL && strstr(output, "REDRAW3") == NULL);
    check(strstr(output, "NEIGHBOR") == NULL && strstr(output, "\033[02J") == NULL);
    check(doupdate() == OK);
    check(read_terminal_output(master, output, sizeof(output)) > 0 && strstr(output, "REDRAW") == NULL);
    check(close(gate[0]) == 0 && close(gate[1]) == 0 && typeahead(-1) == OK);

    check(redrawwin(window) == OK && wrefresh(window) == OK);
    check(read_terminal_output(master, output, sizeof(output)) > 0);
    check(strstr(output, "REDRAW1") != NULL && strstr(output, "REDRAW2") != NULL && strstr(output, "REDRAW3") != NULL);
    check(strstr(output, "NEIGHBOR") == NULL && strstr(output, "\033[02J") == NULL);
    check(wredrawln(window, 3, 1) == ERR && wredrawln(window, 0, -1) == ERR);

    WINDOW *pad = newpad(4, 10);
    check(pad != NULL && wmove(pad, 1, 0) == OK && waddstr(pad, "XPA-111Z") == OK);
    check(wmove(pad, 2, 0) == OK && waddstr(pad, "XPA-222Z") == OK);
    check(prefresh(pad, 1, 1, 6, 8, 7, 13) == OK);
    check(read_terminal_output(master, output, sizeof(output)) > 0 && strstr(output, "PA-111") != NULL);
    check(wredrawln(pad, 0, 2) == OK && prefresh(pad, 1, 1, 6, 8, 7, 13) == OK);
    check(read_terminal_output(master, output, sizeof(output)) > 0);
    check(strstr(output, "PA-111") != NULL && strstr(output, "PA-222") == NULL);
    check(endwin() == OK);
    delscreen(active);
    check(fclose(terminal) == 0 && close(master) == 0);
}

static void check_erase_echo(void) {
    int master;
    FILE *terminal = open_terminal(&master, 9, 35);
    SCREEN *active = newterm("vt510", terminal, terminal);
    check(active != NULL);
    WINDOW *window = newwin(1, 9, 1, 2);
    check(window != NULL && nodelay(window, true) == OK && waddstr(window, "ABCDE") == OK);
    check(wmove(window, 0, 3) == OK && write(master, "\b", 1) == 1);
    check(wgetch(window) == '\b' && getcurx(window) == 2);
    char row[10];
    check(wmove(window, 0, 0) == OK && winnstr(window, row, 9) == 9 && strcmp(row, "ABDE     ") == 0);

    struct termios mode;
    check(tcgetattr(fileno(terminal), &mode) == 0);
    mode.c_cc[VERASE] = '#';
    check(tcsetattr(fileno(terminal), TCSANOW, &mode) == 0);
    check(wmove(window, 0, 2) == OK && write(master, "#", 1) == 1);
    wint_t key;
    check(wget_wch(window, &key) == OK && key == L'#' && getcurx(window) == 1);
    check(wmove(window, 0, 0) == OK && winnstr(window, row, 9) == 9 && strcmp(row, "ADE      ") == 0);

    check(keypad(window, true) == OK && wmove(window, 0, 3) == OK);
    check(write(master, "\033OD", 3) == 3 && wget_wch(window, &key) == KEY_CODE_YES && key == KEY_LEFT);
    check(getcurx(window) == 2);
    check(write(master, "\b", 1) == 1 && wgetch(window) == KEY_BACKSPACE && getcurx(window) == 1);
    check(wmove(window, 0, 0) == OK && winnstr(window, row, 9) == 9 && strcmp(row, "A        ") == 0);

    char output[512];
    read_terminal_output(master, output, sizeof(output));
    check(write(master, "\b", 1) == 1 && wgetch(window) == KEY_BACKSPACE && getcurx(window) == 0);
    check(read_terminal_output(master, output, sizeof(output)) > 0 && strchr(output, '\a') != NULL);
    check(noecho() == OK && wmove(window, 0, 1) == OK);
    check(write(master, "\033OD", 3) == 3 && wgetch(window) == KEY_LEFT && getcurx(window) == 1);
    check((mvwinch(window, 0, 0) & A_CHARTEXT) == 'A');

    check(echo() == OK && setlocale(LC_CTYPE, "C.UTF-8") != NULL);
    check(wmove(window, 0, 1) == OK && unget_wch(L'\u0104') == OK);
    check(wget_wch(window, &key) == OK && key == 0x0104 && getcurx(window) == 2);
    check((mvwinch(window, 0, 0) & A_CHARTEXT) == 'A');

    check(noecho() == OK);
    check(write(master, "\xd0\x9b" "A\xd0\x8f" "D", 6) == 6);
    check(wget_wch(window, &key) == OK && key == 0x041b);
    check(wget_wch(window, &key) == OK && key == L'A');
    check(wget_wch(window, &key) == OK && key == 0x040f);
    check(wget_wch(window, &key) == OK && key == L'D');
    check(write(master, "\xd0\033OD", 4) == 4);
    check(wget_wch(window, &key) == ERR && key == L'D');
    check(wget_wch(window, &key) == KEY_CODE_YES && key == KEY_LEFT);
    check(ungetch(KEY_UP) == OK && ungetch(0xd0) == OK);
    check(wget_wch(window, &key) == ERR && key == KEY_LEFT);
    check(wget_wch(window, &key) == KEY_CODE_YES && key == KEY_UP);
    read_terminal_output(master, output, sizeof(output));
    cchar_t glyph;
    check(setcchar(&glyph, L"\u0416\u0301", WA_BOLD, 0, NULL) == OK);
    check(mvwadd_wch(window, 0, 3, &glyph) == OK && getcurx(window) == 4);
    check(wrefresh(window) == OK && read_terminal_output(master, output, sizeof(output)) > 0);
    check(strstr(output, "\xd0\x96\xcc\x81") != NULL);
    check(wmove(window, 0, 4) == OK && wrefresh(window) == OK);
    read_terminal_output(master, output, sizeof(output));
    check(wrefresh(window) == OK);
    read_terminal_output(master, output, sizeof(output));
    check(strstr(output, "\xd0\x96\xcc\x81") == NULL);
    check(setcchar(&glyph, L"\u754c", WA_NORMAL, 0, NULL) == OK);
    check(mvwadd_wch(window, 0, 4, &glyph) == OK && getcurx(window) == 6);
    check(wrefresh(window) == OK && read_terminal_output(master, output, sizeof(output)) > 0);
    check(strstr(output, "\xe7\x95\x8c") != NULL);
    WINDOW *pad = newpad(1, 4);
    check(pad != NULL && mvwadd_wch(pad, 0, 1, &glyph) == OK);
    check(prefresh(pad, 0, 1, 3, 10, 3, 11) == OK);
    check(read_terminal_output(master, output, sizeof(output)) > 0 && strstr(output, "\xe7\x95\x8c") != NULL);
    check(prefresh(pad, 0, 2, 3, 10, 3, 10) == OK);
    check(read_terminal_output(master, output, sizeof(output)) > 0 && strstr(output, "\xe7\x95\x8c") == NULL);
    check(mvwinch(curscr, 3, 10) == ' ' && mvwinch(curscr, 3, 11) == ' ');
    check(delwin(pad) == OK);
    check(setlocale(LC_CTYPE, "C") != NULL);
    check(endwin() == OK);
    delscreen(active);
    check(fclose(terminal) == 0 && close(master) == 0);
}

static void check_positioned_byte_io(void) {
    int master;
    FILE *terminal = open_terminal(&master, 9, 35);
    SCREEN *active = newterm("vt510-test", terminal, terminal);
    check(active != NULL);
    WINDOW *window = newwin(2, 8, 1, 2);
    check(window != NULL && nodelay(window, true) == OK && nodelay(stdscr, true) == OK);
    check(mvwaddch(window, 0, 0, 'A' | A_BOLD) == OK);
    check(mvwaddnstr(window, 0, 1, "BCD", 2) == OK);
    check(mvwaddstr(window, 0, 3, "EF") == OK);
    check(getcury(window) == 0 && getcurx(window) == 5);
    check(mvwaddch(window, -1, 0, 'Z') == ERR && mvwaddnstr(window, 0, 8, "Z", 1) == ERR);
    check(getcury(window) == 0 && getcurx(window) == 5);
    char row[9];
    check(wmove(window, 0, 0) == OK && winnstr(window, row, 8) == 8);
    check(strcmp(row, "ABCEF   ") == 0 && (winch(window) & A_BOLD) != 0);

    check(write(master, "K", 1) == 1 && mvwgetch(window, 2, 0) == ERR);
    check(getcury(window) == 0 && getcurx(window) == 0);
    check(mvwgetch(window, 1, 3) == 'K');
    check(getcury(window) == 1 && getcurx(window) == 4 && (mvwinch(window, 1, 3) & A_CHARTEXT) == 'K');
    check(noecho() == OK && ungetch('L') == OK && mvgetch(4, 5) == 'L');
    check(getcury(stdscr) == 4 && getcurx(stdscr) == 5 && (winch(stdscr) & A_CHARTEXT) == ' ');
    check(mvaddch(4, 5, 'M') == OK && mvaddnstr(4, 6, "NOZ", 2) == OK && mvaddstr(4, 8, "PQ") == OK);
    check(wmove(stdscr, 4, 5) == OK && winnstr(stdscr, row, 5) == 5 && strcmp(row, "MNOPQ") == 0);
    check(endwin() == OK);
    delscreen(active);
    check(fclose(terminal) == 0 && close(master) == 0);
}

static void check_typeahead(void) {
    int master, signal_pipe[2], status;
    FILE *terminal = open_terminal(&master, 24, 25);
    SCREEN *active = newterm("vt510-test", terminal, terminal);
    check(active != NULL && noecho() == OK && nodelay(stdscr, true) == OK);
    struct pollfd output = { .fd = master, .events = POLLIN };
    check(write(master, "k", 1) == 1);
    check(move(0, 0) == OK && addstr("FIRST") == OK && refresh() == OK);
    check(poll(&output, 1, 0) == 0 && getch() == 'k');
    check(doupdate() == OK);
    check_terminal_output(master, "FIRST");

    check(pipe(signal_pipe) == 0);
    check(typeahead(signal_pipe[0]) == OK && typeahead(-2) == ERR);
    check(write(signal_pipe[1], "p", 1) == 1);
    check(move(0, 0) == OK && addstr("ALT") == OK && refresh() == OK);
    check(poll(&output, 1, 0) == 0);
    char pending;
    check(read(signal_pipe[0], &pending, 1) == 1 && pending == 'p');
    check(doupdate() == OK);
    check_terminal_output(master, "ALT");

    /* Supply input when the first row starts reaching the terminal. */
    pid_t writer = fork();
    check(writer >= 0);
    if (writer == 0) {
        char byte;
        _Exit(read(master, &byte, 1) == 1 && write(signal_pipe[1], "m", 1) == 1 ? 0 : 1);
    }
    for (int row = 0; row < 24; ++row)
        check(move(row, 0) == OK && addstr("MIDFRAME") == OK);
    check(refresh() == OK);
    check(waitpid(writer, &status, 0) == writer && WIFEXITED(status) && WEXITSTATUS(status) == 0);
    check((mvwinch(curscr, 0, 0) & A_CHARTEXT) == 'M');
    check((mvwinch(curscr, 23, 0) & A_CHARTEXT) == ' ');
    check(read(signal_pipe[0], &pending, 1) == 1 && pending == 'm');
    check(doupdate() == OK && getcury(curscr) == 23 && getcurx(curscr) == 8);
    check((mvwinch(curscr, 23, 0) & A_CHARTEXT) == 'M');

    check(write(signal_pipe[1], "x", 1) == 1 && typeahead(-1) == OK && write(master, "d", 1) == 1);
    check(move(0, 0) == OK && addstr("DISABLED") == OK && refresh() == OK);
    check((mvwinch(curscr, 0, 0) & A_CHARTEXT) == 'D' && getch() == 'd');
    check(read(signal_pipe[0], &pending, 1) == 1 && pending == 'x');
    check(endwin() == OK);
    delscreen(active);
    check(close(signal_pipe[0]) == 0 && close(signal_pipe[1]) == 0);
    check(fclose(terminal) == 0 && close(master) == 0);
}

static void check_filter(void) {
    int master, status;
    FILE *terminal = open_terminal(&master, 9, 11);
    check(setenv("LINES", "7", 1) == 0);
    filter();
    check(setupterm("vt510-test", fileno(terminal), &status) == OK && status == 1);
    check(tigetnum("lines") == 7 && tigetstr("cup") != NULL);
    check(del_curterm(cur_term) == OK);

    SCREEN *filtered = newterm("vt510-test", terminal, terminal);
    check(filtered != NULL && LINES == 1 && COLS == 11 && tigetnum("lines") == 1);
    check(strcmp(tigetstr("home"), "\r") == 0);
    check(tigetstr("clear") == NULL && tigetstr("cup") == NULL && tigetstr("vpa") == NULL);
    check(mvcur(0, 0, 1, 0) == ERR);
    check(move(0, 3) == OK && addstr("cat") == OK && move(0, 4) == OK && refresh() == OK);
    check(getcury(curscr) == 0 && getcurx(curscr) == 4);
    char output[128];
    ssize_t count = read(master, output, sizeof(output) - 1);
    check(count > 0);
    output[count] = 0;
    check(strstr(output, "\r\033[K") != NULL && strstr(output, "   cat\r   c") != NULL);
    check(strchr(output, '\n') == NULL && strchr(output, 'H') == NULL && strchr(output, 'J') == NULL);
    check(endwin() == OK);
    delscreen(filtered);
    check(fclose(terminal) == 0 && close(master) == 0);

    terminal = open_terminal(&master, 9, 11);
    SCREEN *dumb = newterm("dumb", terminal, terminal);
    check(dumb != NULL && LINES == 1 && COLS == 11);
    check(move(0, 3) == OK && addstr("cat") == OK && move(0, 4) == OK && refresh() == OK);
    check_terminal_output(master, "\r   cat     \r   c");
    check(clrtoeol() == OK && refresh() == OK);
    check_terminal_output(master, "\r   c  \r   c");
    check(endwin() == OK);
    delscreen(dumb);
    check(fclose(terminal) == 0 && close(master) == 0);

    nofilter();
    check(unsetenv("LINES") == 0);
    terminal = open_terminal(&master, 9, 11);
    SCREEN *normal = newterm("vt510-test", terminal, terminal);
    check(normal != NULL && LINES == 9 && COLS == 11 && tigetstr("cup") != NULL);
    check(endwin() == OK);
    delscreen(normal);
    check(fclose(terminal) == 0 && close(master) == 0);
}

static void check_screen_size(void) {
    int master, status;
    FILE *terminal = open_terminal(&master, 9, 35);
    check(setenv("LINES", "7", 1) == 0 && setenv("COLUMNS", "43", 1) == 0);
    check(setupterm("vt510-test", fileno(terminal), &status) == OK && status == 1);
    check(tigetnum("lines") == 7 && tigetnum("cols") == 43);
    check(mvcur(0, 0, 7, 0) == ERR);
    check(mvcur(0, 0, 0, 42) == OK);
    check(del_curterm(cur_term) == OK);

    check(setenv("COLUMNS", "65536", 1) == 0);
    SCREEN *environment = newterm("vt510-test", terminal, terminal);
    check(environment != NULL && LINES == 7 && COLS == 35);
    check(tigetnum("lines") == LINES && tigetnum("cols") == COLS);
    delscreen(environment);

    use_env(false);
    check(setupterm("vt510-test", fileno(terminal), &status) == OK && status == 1);
    check(tigetnum("lines") == 24 && tigetnum("cols") == 93);
    check(del_curterm(cur_term) == OK);
    SCREEN *database = newterm("vt510-test", terminal, terminal);
    check(database != NULL && LINES == 24 && COLS == 93);
    delscreen(database);
    use_env(true);
    check(unsetenv("LINES") == 0 && unsetenv("COLUMNS") == 0);
    check(fclose(terminal) == 0 && close(master) == 0);
}

static void check_terminfo(void) {
    int status;
    check(termname() == NULL && longname() == NULL);
    check(!has_ic() && !has_il());
    check(setenv("TERM", "vt510-test", 1) == 0);
    check(setenv("TERMINFO", "/usr/share/terminfo", 1) == 0);
    check(setupterm(NULL, 1, &status) == OK && status == 1);
    TERMINAL *file = cur_term;
    check(strcmp(termname(), "vt510-test") == 0 && longname() == NULL);
    check(has_ic() && has_il());
    check(file != NULL && tigetflag("am") == 1 && tigetflag("bw") == 0);
    check(tigetnum("cols") == 80 && tigetnum("colors") == 8);
    check(tigetflag("clear") == -1 && tigetnum("clear") == -2);
    const char *clear = tigetstr("clear");
    check(clear != NULL && clear != (char *)-1 && strcmp(clear, "\033[H\033[02J") == 0);
    check(tigetstr("sgr") == NULL && tigetstr("cols") == (char *)-1);
    check_capability_output();
    check_string_parameters();

    check(setupterm("v-invalid", 1, &status) == ERR && status == 0);
    check(cur_term == file && strcmp(tigetstr("clear"), "\033[H\033[02J") == 0);
    check(strcmp(termname(), "vt510-test") == 0);
    check(setupterm("../vt510-test", 1, &status) == ERR && status == 0);
    const char *old_pfx = tigetstr("pfx");
    const char *old_vpa = tigetstr("vpa");
    check(setupterm("term-wide", 1, &status) == OK && status == 1);
    TERMINAL *wide = cur_term;
    check(wide != file && tigetnum("colors") == 65536);
    check(strcmp(termname(), "term-wide") == 0 && !has_ic() && has_il());
    const char *text = tiparm(old_pfx, 5, "old");
    check(text != NULL && strcmp(text, "[5:3:old  ]") == 0);
    check(tiparm(old_vpa, 1) == NULL);
    check(set_curterm(file) == wide);
    check(strcmp(termname(), "vt510-test") == 0 && has_ic() && has_il());
    check(del_curterm(wide) == OK && cur_term == file);
    check(del_curterm(file) == OK && cur_term == NULL);
    check(termname() == NULL && !has_ic() && !has_il());

    check(setupterm("v-region", 1, &status) == OK && status == 1);
    check(has_ic() && !has_il());
    check(del_curterm(cur_term) == OK);

    check(setupterm("vt510", 1, &status) == OK && status == 1);
    check(strcmp(termname(), "vt510") == 0 && !has_ic() && !has_il());
    check(tigetnum("cols") == 80 && strcmp(tigetstr("smkx"), "\033[?1h\033=") == 0);
    check(del_curterm(cur_term) == OK);
}

static void check_terminal_alerts(void) {
    int status;
    check(setupterm("dumb", 1, &status) == OK);
    check(write(1, "ALERT-NONE", 10) == 10);
    check(beep() == OK && flash() == OK);
    check(del_curterm(cur_term) == OK);

    check(setupterm("v-region", 1, &status) == OK);
    check(write(1, "ALERT-VISUAL", 12) == 12);
    check(beep() == OK && flash() == OK);
    check(del_curterm(cur_term) == OK);

    check(setupterm("vt510", 1, &status) == OK);
    check(write(1, "ALERT-AUDIBLE", 13) == 13);
    check(beep() == OK && flash() == OK);
    check(del_curterm(cur_term) == OK);

    check(setupterm("vt510-test", 1, &status) == OK);
    check(write(1, "ALERT-BOTH", 10) == 10);
    check(beep() == OK);
    struct timespec start, finish;
    check(clock_gettime(CLOCK_MONOTONIC, &start) == 0);
    check(flash() == OK && clock_gettime(CLOCK_MONOTONIC, &finish) == 0);
    check((finish.tv_sec - start.tv_sec) * 1000000000L + finish.tv_nsec - start.tv_nsec >= 2000000);
    check(write(1, "ALERT-END", 9) == 9);
    check(clock_gettime(CLOCK_MONOTONIC, &start) == 0);
    check(delay_output(7) == OK && clock_gettime(CLOCK_MONOTONIC, &finish) == 0);
    check((finish.tv_sec - start.tv_sec) * 1000000000L + finish.tv_nsec - start.tv_nsec >= 7000000);
    check(del_curterm(cur_term) == OK);

    int ends[2];
    check(pipe(ends) == 0 && setupterm("vt510-test", ends[1], &status) == OK);
    check(beep() == OK);
    struct pollfd input = { .fd = ends[0], .events = POLLIN };
    char bell;
    check(poll(&input, 1, 0) == 1 && read(ends[0], &bell, 1) == 1 && bell == '\a');
    check(del_curterm(cur_term) == OK && close(ends[0]) == 0 && close(ends[1]) == 0);

    check(clock_gettime(CLOCK_MONOTONIC, &start) == 0);
    check(napms(9) == OK && clock_gettime(CLOCK_MONOTONIC, &finish) == 0);
    check((finish.tv_sec - start.tv_sec) * 1000000000L + finish.tv_nsec - start.tv_nsec >= 9000000);
}

static void check_relative_cursor(void) {
    int ends[2], status;
    check(pipe(ends) == 0 && setupterm("term-wide", ends[1], &status) == OK);
    check(mvcur(4, 5, 2, 8) == OK);
    char bytes[16] = {0};
    struct pollfd input = { .fd = ends[0], .events = POLLIN };
    check(poll(&input, 1, 0) == 1 && read(ends[0], bytes, sizeof(bytes)) == 10);
    check(strcmp(bytes, "\033[A\033[A\033[3C") == 0);
    /* Up is available, but left is missing. Neither command may be sent. */
    check(mvcur(4, 8, 2, 5) == ERR && poll(&input, 1, 0) == 0);
    check(mvcur(4, 5, 24, 5) == ERR && poll(&input, 1, 0) == 0);
    check(del_curterm(cur_term) == OK && close(ends[0]) == 0 && close(ends[1]) == 0);
}

static void check_virtual_cursor(void) {
    WINDOW *window = newwin(2, 5, 20, 33);
    check(window != NULL && wmove(window, 1, 1) == OK && wrefresh(window) == OK);
    int row, col;
    getsyx(row, col);
    check(row == 21 && col == 34);
    check(write(1, "CURSOR-LOW-START", 16) == 16);
    check(mvcur(21, 34, 24, 1) == ERR && mvcur(21, 34, 21, 34) == OK);
    check(mvcur(-1, -1, 18, 33) == OK);
    check(getcury(curscr) == 18 && getcurx(curscr) == 33);
    getsyx(row, col);
    check(row == 21 && col == 34);

    setsyx(-1, -1);
    getsyx(row, col);
    check(row == -1 && col == -1 && doupdate() == OK);
    check(getcury(curscr) == 18 && getcurx(curscr) == 33);
    setsyx(19, 31);
    setsyx(0, -1);
    getsyx(row, col);
    check(row == 19 && col == 31 && doupdate() == OK);
    check(getcury(curscr) == 19 && getcurx(curscr) == 31);
    check(write(1, "CURSOR-LOW-END", 14) == 14);
    check(delwin(window) == OK);
}

static void check_scrolling(void) {
    WINDOW *window = newwin(4, 8, 8, 3);
    check(window != NULL);
    check(wscrl(window, 1) == ERR);
    check(wsetscrreg(window, -1, 2) == ERR && wsetscrreg(window, 1, 4) == ERR);
    check(wsetscrreg(window, 1, 2) == OK && scrollok(window, true) == OK);
    const char *rows[] = {"TOP", "aaa", "bbb", "BOT"};
    for (int row = 0; row < 4; ++row) {
        check(wmove(window, row, 0) == OK && waddstr(window, rows[row]) == OK);
    }
    check(wrefresh(window) == OK);
    check(wmove(window, 2, 7) == OK && waddch(window, '!') == OK);
    check(wrefresh(window) == OK);
    check(wmove(window, 1, 2) == OK && wscrl(window, -1) == OK);
    check(wrefresh(window) == OK);
    check(wscrl(window, 0) == OK && scroll(window) == OK && wrefresh(window) == OK);
    check(scrollok(window, false) == OK && scroll(window) == ERR);
    check(setscrreg(0, LINES - 1) == OK && scrl(1) == ERR);
    check(delwin(window) == OK);
}

static void check_wide_characters(void) {
    WINDOW *window = newwin(2, 14, 14, 2);
    check(window != NULL);
    cchar_t cell, read;
    wchar_t text[2] = {L'X', L'X'};
    attr_t attributes = WA_NORMAL;
    short pair = -1;
    check(setcchar(&cell, L"W", WA_BOLD, 0, NULL) == OK);
    check(setcchar(&cell, L"WW", WA_BOLD, 0, NULL) == ERR);
    check(getcchar(&cell, NULL, NULL, NULL, NULL) == 2);
    check(wadd_wch(window, &cell) == OK);
    check(waddnwstr(window, L"IDEhidden", 3) == OK);
    check(mvwin_wch(window, 0, 0, &read) == OK);
    check(getcchar(&read, text, &attributes, &pair, NULL) == OK);
    check(text[0] == L'W' && text[1] == L'\0' && attributes == WA_BOLD && pair == 0);
    check(mvwin_wch(window, 0, 4, &read) == OK);
    check(getcchar(&read, text, &attributes, &pair, NULL) == OK && text[0] == L' ');
    check(setcchar(&cell, L"\1", WA_NORMAL, 0, NULL) == OK);
    check(mvwadd_wch(window, 1, 0, &cell) == OK);

    wint_t key = WEOF;
    check(ungetch(KEY_UP) == OK && unget_wch(L'q') == OK);
    check(wget_wch(window, &key) == OK && key == L'q');
    check(wget_wch(window, &key) == KEY_CODE_YES && key == KEY_UP);
    check(unget_wch((wchar_t)0x20ac) == ERR);
    check(nodelay(window, true) == OK);
    key = WEOF;
    check(wget_wch(window, &key) == ERR && key == WEOF);

    check(setlocale(LC_CTYPE, "C.UTF-8") != NULL);
    const wchar_t cluster[] = L"\u754c\u0300\u0301\u0302\u0303\u0304";
    wchar_t result[8] = { [7] = L'!' };
    attributes = WA_BOLD;
    pair = -1;
    check(setcchar(&cell, cluster, WA_UNDERLINE, 7, NULL) == OK);
    check(getcchar(&cell, NULL, &attributes, &pair, NULL) == 7);
    check(attributes == WA_BOLD && pair == -1);
    check(getcchar(&cell, result, &attributes, &pair, NULL) == OK);
    check(wcscmp(result, cluster) == 0 && result[7] == L'!');
    check(attributes == WA_UNDERLINE && pair == 7);
    check(wcscmp(wunctrl(&cell), cluster) == 0);
    check(setcchar(&cell, L"\u754c\u0300\u0301\u0302\u0303\u0304\u0305", WA_NORMAL, 0, NULL) == OK);
    check(getcchar(&cell, result, &attributes, &pair, NULL) == OK && wcscmp(result, cluster) == 0);
    check(setcchar(&cell, L"\1\u0301", WA_NORMAL, 0, NULL) == ERR);
    check(setcchar(&cell, L"X\u0301Y", WA_NORMAL, 0, NULL) == ERR);
    check(getcchar(&cell, result, &attributes, &pair, NULL) == OK && wcscmp(result, cluster) == 0);
    check(setcchar(&cell, L"X\u0301", WA_NORMAL, 0, NULL) == OK);
    check(wmove(window, 0, 0) == OK);
    check(wadd_wch(window, &cell) == OK && getcurx(window) == 1);
    check(mvwin_wch(window, 0, 0, &read) == OK);
    check(getcchar(&read, result, &attributes, &pair, NULL) == OK && wcscmp(result, L"X\u0301") == 0);
    check(wmove(window, 0, 1) == OK && wins_wch(window, &cell) == OK && getcurx(window) == 1);
    check(getbkgd(window) == ' ');
    check(setcchar(&cell, L"\u0301", WA_NORMAL, 0, NULL) == OK);
    check(getcchar(&cell, result, &attributes, &pair, NULL) == OK && wcscmp(result, L"\u0301") == 0);
    check(wadd_wch(window, &cell) == OK && getcurx(window) == 1);
    check(mvwinnwstr(window, 0, 0, result, 4) == 4 && wcscmp(result, L"X\u0301\u0301X") == 0);
    check(mvwaddstr(window, 1, 0, "\xd0\x96\xcc\x81") == OK && getcurx(window) == 1);
    char encoded[5] = { '#', '#', '#', '#', '#' };
    check(mvwinnstr(window, 1, 0, encoded, 1) == ERR && encoded[0] == '\0' && encoded[1] == '#');
    check(mvwinnstr(window, 1, 0, encoded, 4) == 4 && strcmp(encoded, "\xd0\x96\xcc\x81") == 0);
    FILE *snapshot = tmpfile();
    check(snapshot != NULL && putwin(window, snapshot) == OK && fseek(snapshot, 0, SEEK_SET) == 0);
    WINDOW *restored = getwin(snapshot);
    check(restored != NULL && fclose(snapshot) == 0);
    check(mvwin_wch(restored, 1, 0, &read) == OK);
    check(getcchar(&read, result, &attributes, &pair, NULL) == OK && wcscmp(result, L"\u0416\u0301") == 0);
    check(copywin(restored, window, 1, 0, 0, 0, 0, 0, false) == OK);
    check(mvwin_wch(window, 0, 0, &read) == OK);
    check(getcchar(&read, result, &attributes, &pair, NULL) == OK && wcscmp(result, L"\u0416\u0301") == 0);
    check(delwin(restored) == OK);

    check(setlocale(LC_CTYPE, "ru_RU.CP1251") != NULL);
    check(mvwaddnwstr(window, 1, 2, L"\u0416\u044f", 2) == OK);
    check(mvwinnstr(window, 1, 2, encoded, 2) == 2 && strcmp(encoded, "\xc6\xff") == 0);
    check(setlocale(LC_CTYPE, "C") != NULL);
    check(mvwinnstr(window, 1, 2, encoded, 2) == ERR && encoded[0] == '\0');
    check(setlocale(LC_CTYPE, "C.UTF-8") != NULL);

    check(werase(window) == OK && setcchar(&cell, L"\u754c\u0301", WA_BOLD, 0, NULL) == OK);
    check(mvwadd_wch(window, 0, 0, &cell) == OK && getcurx(window) == 2);
    check(waddch(window, 'z') == OK && getcurx(window) == 3);
    check(mvwin_wch(window, 0, 1, &read) == OK);
    check(getcchar(&read, result, &attributes, &pair, NULL) == OK && wcscmp(result, L"\u754c\u0301") == 0);
    check(attributes == WA_BOLD);
    check(mvwinnwstr(window, 0, 0, result, 3) == 3 && wcscmp(result, L"\u754c\u0301z") == 0);
    snapshot = tmpfile();
    check(snapshot != NULL && putwin(window, snapshot) == OK && ftell(snapshot) == 72 + 28 * 4 + 24);
    check(fseek(snapshot, 0, SEEK_SET) == 0);
    restored = getwin(snapshot);
    check(restored != NULL && fclose(snapshot) == 0);
    check(mvwin_wch(restored, 0, 1, &read) == OK);
    check(getcchar(&read, result, &attributes, &pair, NULL) == OK && wcscmp(result, L"\u754c\u0301") == 0);
    check(mvwinsch(restored, 0, 1, 'v') == OK && mvwinch(restored, 0, 0) == 'v');
    check(mvwdelch(restored, 0, 2) == OK && mvwinch(restored, 0, 1) == 'z');
    check(delwin(restored) == OK);
    check(mvwaddch(window, 0, 1, 'q') == OK && mvwinch(window, 0, 0) == ' ');
    check(mvwins_wch(window, 0, 1, &cell) == OK && mvwinch(window, 0, 3) == 'q' && mvwinch(window, 0, 4) == 'z');
    check(mvwadd_wch(window, 0, 13, &cell) == OK && getcury(window) == 1 && getcurx(window) == 2);
    check(mvwinch(window, 0, 13) == ' ');
    WINDOW *child = derwin(window, 1, 2, 1, 1);
    check(child != NULL && mvwinch(child, 0, 0) == ' ');
    check(mvwaddch(child, 0, 0, 'r') == OK && mvwinch(window, 1, 0) == ' ');
    check(delwin(child) == OK);

    const uint32_t previous_header[16] = {1, 2, 0, 0, ' ', 0, 0, 0, UINT32_MAX, 1U << 12};
    const uint32_t previous_cells[14] = {1U << 13, 0x754c, 0x0301, 0, 0, 0, 0, 1U << 14};
    snapshot = tmpfile();
    check(snapshot != NULL && fwrite("DC32WIN1", 1, 8, snapshot) == 8);
    check(fwrite(previous_header, sizeof(previous_header), 1, snapshot) == 1);
    check(fwrite(previous_cells, sizeof(previous_cells), 1, snapshot) == 1 && fseek(snapshot, 0, SEEK_SET) == 0);
    restored = getwin(snapshot);
    check(restored != NULL && fclose(snapshot) == 0 && mvwin_wch(restored, 0, 1, &read) == OK);
    check(getcchar(&read, result, &attributes, &pair, NULL) == OK && wcscmp(result, L"\u754c\u0301") == 0);
    check(delwin(restored) == OK);

    WINDOW *payloads = newpad(1, 131);
    check(payloads != NULL);
    for (int i = 0; i < 65; i++) check(wadd_wch(payloads, &cell) == OK);
    snapshot = tmpfile();
    check(snapshot != NULL && putwin(payloads, snapshot) == OK && fseek(snapshot, 0, SEEK_SET) == 0);
    restored = getwin(snapshot);
    check(restored != NULL && fclose(snapshot) == 0 && mvwin_wch(restored, 0, 129, &read) == OK);
    check(getcchar(&read, result, &attributes, &pair, NULL) == OK && wcscmp(result, L"\u754c\u0301") == 0);
    check(delwin(restored) == OK && delwin(payloads) == OK);
    check(setlocale(LC_CTYPE, "C") != NULL);
    check(delwin(window) == OK);
}

static void check_window_erasure(void) {
    WINDOW *window = newwin(3, 5, 17, 7);
    check(window != NULL);
    check(wclrtoeol(NULL) == ERR && wclrtobot(NULL) == ERR);
    check(wclear(NULL) == ERR && clearok(NULL, true) == ERR);

    check(waddstr(window, "ABCD\nEFGH\nIJKL") == OK);
    check(wrefresh(window) == OK);
    check(wmove(window, 0, 2) == OK && wclrtoeol(window) == OK);
    check(waddch(window, 'x') == OK);
    check(wmove(window, 1, 1) == OK && wclrtobot(window) == OK);
    check(waddch(window, 'y') == OK);
    check(wrefresh(window) == OK);

    check(write(1, "ERASE-BEGIN", 11) == 11);
    check(clearok(window, true) == OK && clearok(window, false) == OK);
    check(wrefresh(window) == OK);
    check(write(1, "ERASE-QUEUED", 12) == 12);
    check(wclear(window) == OK && waddch(window, 'z') == OK);
    check(wnoutrefresh(window) == OK);
    check(write(1, "ERASE-UPDATE", 12) == 12);
    check(doupdate() == OK && wrefresh(window) == OK);
    check(write(1, "ERASE-END", 9) == 9);
    check(delwin(window) == OK);
}

static void check_current_cell(WINDOW *window, wchar_t expected, attr_t rendition) {
    cchar_t cell;
    wchar_t text[2];
    attr_t attributes;
    short pair;
    check(win_wch(window, &cell) == OK);
    check(getcchar(&cell, text, &attributes, &pair, NULL) == OK);
    check(text[0] == expected && text[1] == L'\0' && attributes == rendition && pair == 0);
}

static void check_cell(WINDOW *window, int row, int col, wchar_t expected, attr_t rendition) {
    check(wmove(window, row, col) == OK);
    check_current_cell(window, expected, rendition);
}

static void check_complex_glyph(const cchar_t *cell, const wchar_t *expected, attr_t rendition) {
    wchar_t text[7];
    attr_t attributes;
    short pair;
    check(getcchar(cell, text, &attributes, &pair, NULL) == OK);
    check(wcscmp(text, expected) == 0 && attributes == rendition && pair == 0);
}

static void check_background(void) {
    WINDOW *window = newwin(2, 8, 20, 2);
    check(window != NULL && getbkgd(window) == ' ');
    check(getbkgd(NULL) == (chtype)ERR && wbkgd(NULL, ' ') == ERR);
    check(waddstr(window, "A") == OK);
    wbkgdset(window, '.' | A_REVERSE);
    check(getbkgd(window) == ('.' | A_REVERSE));
    check_cell(window, 0, 0, L'A', WA_NORMAL);
    check_cell(window, 0, 1, L' ', WA_NORMAL);
    check(wmove(window, 0, 1) == OK && waddch(window, ' ') == OK);
    check(waddch(window, 'B' | A_BOLD) == OK);
    check(waddch(window, '\n') == OK);
    check_cell(window, 0, 1, L'.', WA_REVERSE);
    check_cell(window, 0, 2, L'B', WA_BOLD | WA_REVERSE);
    check_cell(window, 0, 7, L'.', WA_REVERSE);

    cchar_t background, result;
    wchar_t text[2];
    attr_t attributes;
    short pair;
    check(setcchar(&background, L"-", WA_UNDERLINE, 0, NULL) == OK);
    check(wbkgrnd(window, &background) == OK && wgetbkgrnd(window, &result) == OK);
    check(wgetbkgrnd(window, NULL) == ERR && wbkgrnd(window, NULL) == ERR);
    check(getcchar(&result, text, &attributes, &pair, NULL) == OK);
    check(text[0] == L'-' && attributes == WA_UNDERLINE && pair == 0);
    check_cell(window, 0, 0, L'A', WA_UNDERLINE);
    check_cell(window, 0, 1, L'-', WA_UNDERLINE);
    check_cell(window, 0, 2, L'B', WA_BOLD | WA_UNDERLINE);
    check(scrollok(window, true) == OK && wscrl(window, -1) == OK);
    check_cell(window, 0, 0, L'-', WA_UNDERLINE);
    check_cell(window, 1, 0, L'A', WA_UNDERLINE);
    check(wmove(window, 1, 1) == OK && wclrtobot(window) == OK);
    check(wrefresh(window) == OK);

    check(setcchar(&background, L"+", WA_REVERSE, 0, NULL) == OK);
    wbkgrndset(window, &background);
    check_cell(window, 0, 0, L'-', WA_UNDERLINE);
    check(werase(window) == OK);
    check_cell(window, 0, 0, L'+', WA_REVERSE);
    check(wbkgd(window, A_BOLD) == OK && getbkgd(window) == (' ' | A_BOLD));
    check_cell(window, 1, 7, L' ', WA_BOLD);

    check(setlocale(LC_CTYPE, "C.UTF-8") != NULL);
    check(setcchar(&background, L"\u00e9\u0301", WA_UNDERLINE, 0, NULL) == OK);
    wbkgrndset(window, &background);
    check(wgetbkgrnd(window, &result) == OK);
    check_complex_glyph(&result, L"\u00e9\u0301", WA_UNDERLINE);
    check_cell(window, 0, 0, L' ', WA_BOLD);
    check(mvwaddch(window, 0, 0, ' ') == OK && mvwin_wch(window, 0, 0, &result) == OK);
    check_complex_glyph(&result, L"\u00e9\u0301", WA_UNDERLINE);
    check(mvwaddch(window, 0, 1, 'A' | A_REVERSE) == OK);

    check(setcchar(&background, L"\u0302", WA_BOLD, 0, NULL) == OK);
    check(wbkgrnd(window, &background) == OK && wgetbkgrnd(window, &result) == OK);
    check_complex_glyph(&result, L"\u00e9\u0301\u0302", WA_BOLD);
    check(mvwin_wch(window, 0, 0, &result) == OK);
    check_complex_glyph(&result, L"\u00e9\u0301\u0302", WA_BOLD);
    check_cell(window, 0, 1, L'A', WA_REVERSE | WA_BOLD);
    check(setcchar(&background, L"\u754c", WA_NORMAL, 0, NULL) == OK);
    check(wbkgrnd(window, &background) == ERR && wgetbkgrnd(window, &result) == OK);
    check_complex_glyph(&result, L"\u00e9\u0301\u0302", WA_BOLD);
    check(mvwdelch(window, 0, 1) == OK && mvwin_wch(window, 0, 7, &result) == OK);
    check_complex_glyph(&result, L"\u00e9\u0301\u0302", WA_BOLD);
    check(wscrl(window, -1) == OK && mvwin_wch(window, 0, 0, &result) == OK);
    check_complex_glyph(&result, L"\u00e9\u0301\u0302", WA_BOLD);

    WINDOW *plain = newwin(2, 8, 20, 2);
    check(plain != NULL && mvwaddch(plain, 0, 0, 'Q') == OK);
    check(overlay(window, plain) == OK && mvwinch(plain, 0, 0) == 'Q');
    check(delwin(plain) == OK);
    FILE *saved = tmpfile();
    check(saved != NULL && putwin(window, saved) == OK && fseek(saved, 0, SEEK_SET) == 0);
    WINDOW *restored = getwin(saved);
    check(restored != NULL && fclose(saved) == 0 && wgetbkgrnd(restored, &result) == OK);
    check_complex_glyph(&result, L"\u00e9\u0301\u0302", WA_BOLD);
    check(werase(restored) == OK && mvwin_wch(restored, 1, 7, &result) == OK);
    check_complex_glyph(&result, L"\u00e9\u0301\u0302", WA_BOLD);
    check(delwin(restored) == OK && setlocale(LC_CTYPE, "C") != NULL);
    check(delwin(window) == OK);
}

static void check_physical_screen(void) {
    WINDOW *window = newwin(1, 8, 22, 5);
    check(window != NULL && curscr != NULL && curscr != stdscr);
    WINDOW *physical = curscr;
    check(delwin(physical) == ERR);
    check(initscr() == stdscr && curscr == physical);

    check(waddstr(window, "PREV") == OK);
    check(wmove(window, 0, 0) == OK && wrefresh(window) == OK);
    check_current_cell(physical, L'P', WA_NORMAL);
    check(waddstr(window, "NEXT") == OK);
    check(wmove(window, 0, 1) == OK && wnoutrefresh(window) == OK);
    check_current_cell(physical, L'P', WA_NORMAL);

    check(write(1, "PHYSICAL-BEGIN", 14) == 14);
    check(clearok(physical, false) == OK && wrefresh(physical) == OK);
    check_current_cell(physical, L'E', WA_NORMAL);
    check(write(1, "PHYSICAL-FLAG", 13) == 13);
    check(clearok(physical, true) == OK && wrefresh(window) == OK);
    check(write(1, "PHYSICAL-ONCE", 13) == 13);
    check(wrefresh(window) == OK && doupdate() == OK);
    check(clearok(physical, true) == OK && clearok(physical, false) == OK);
    check(wrefresh(window) == OK);
    check(write(1, "PHYSICAL-END", 12) == 12);
    check(delwin(window) == OK);
}

static void check_cursor_options(void) {
    WINDOW *window = newwin(1, 8, 2, 35);
    check(window != NULL && leaveok(NULL, true) == ERR);
    check(waddstr(window, "abc") == OK && wmove(window, 0, 0) == OK);
    check(leaveok(window, true) == OK);
    check(write(1, "CURSOR-LEAVE", 12) == 12);
    check(wrefresh(window) == OK);
    check_current_cell(curscr, L' ', WA_NORMAL);
    check(write(1, "CURSOR-MOVE", 11) == 11);
    check(leaveok(window, false) == OK && wrefresh(window) == OK);
    check_current_cell(curscr, L'a', WA_NORMAL);
    check(delwin(window) == OK);

    check(write(1, "CURSOR-MODE", 11) == 11);
    check(curs_set(-1) == ERR && curs_set(3) == ERR);
    check(curs_set(1) == 1 && curs_set(0) == 1 && curs_set(0) == 0);
    check(curs_set(2) == 0 && curs_set(0) == 2);
    check(endwin() == OK && isendwin());
    check(write(1, "CURSOR-PARKED", 13) == 13);
    check(initscr() == stdscr);
    check(write(1, "CURSOR-RESUMED", 14) == 14);
    check(curs_set(1) == 0);
    check(write(1, "CURSOR-END", 10) == 10);
}

static void check_pads(void) {
    WINDOW *pad = newpad(30, 100);
    check(pad != NULL && newpad(0, 100) == NULL && newpad(INT_MAX, INT_MAX) == NULL);
    check(wrefresh(pad) == ERR && wnoutrefresh(pad) == ERR);
    check(pnoutrefresh(stdscr, 0, 0, 0, 0, 0, 0) == ERR);
    check(pechochar(pad, 'x') == ERR);
    check(wmove(pad, 27, 80) == OK && waddstr(pad, "HIJKLM") == OK);
    check(wmove(pad, 28, 80) == OK && waddstr(pad, "UVWXYZ") == OK);
    check(wmove(pad, 27, 82) == OK);
    check(endwin() == OK && isendwin());
    check(ungetch('z') == OK && wgetch(pad) == 'z' && !isendwin());
    check(doupdate() == OK);

    check(write(1, "PAD-BEGIN", 9) == 9);
    check(pnoutrefresh(pad, 27, 81, 12, 20, 13, 22) == OK);
    check(ungetch('z') == OK && wgetch(pad) == 'z');
    check(write(1, "PAD-UPDATE", 10) == 10);
    check(doupdate() == OK);
    check_current_cell(curscr, L'J', WA_NORMAL);
    check(write(1, "PAD-ECHO", 8) == 8);
    check(pnoutrefresh(pad, INT_MAX, 81, 12, 20, 13, 22) == ERR);
    check(pnoutrefresh(pad, 27, 81, 12, 20, LINES, 22) == ERR);
    check(pnoutrefresh(pad, 27, 99, 12, 20, 13, 22) == ERR);
    check(pnoutrefresh(pad, 27, 81, 13, 20, 12, 22) == ERR);
    check(pechochar(pad, '!') == OK);
    cchar_t cell;
    check(setcchar(&cell, L"?", WA_BOLD, 0, NULL) == OK);
    check(pecho_wchar(pad, &cell) == OK);
    check_cell(curscr, 12, 22, L'?', WA_BOLD);
    check(write(1, "PAD-SLIDE", 9) == 9);
    check(wmove(pad, 0, 0) == OK && waddstr(pad, "CLIP") == OK);
    check(prefresh(pad, -1, -3, 18, -2, 18, 3) == OK);
    check(write(1, "PAD-END", 7) == 7);
    check(delwin(pad) == OK);
}

static void check_subpads(void) {
    WINDOW *pad = newpad(4, 8);
    check(pad != NULL);
    check(subpad(NULL, 1, 1, 0, 0) == NULL && subpad(stdscr, 1, 1, 0, 0) == NULL);
    check(subpad(pad, 1, 1, -1, 0) == NULL && subpad(pad, 2, 1, 3, 0) == NULL);
    check(subpad(pad, 0, 0, 0, 8) == NULL);
    check(wmove(pad, 1, 0) == OK && waddstr(pad, "L12345R") == OK);
    check(wmove(pad, 2, 0) == OK && waddstr(pad, "LuVWxyR") == OK);
    WINDOW *child = subpad(pad, 2, 3, 1, 2);
    check(child != NULL && delwin(pad) == ERR);
    check_cell(child, 0, 0, L'2', WA_NORMAL);
    check(wmove(pad, 1, 2) == OK && waddch(pad, 'A') == OK);
    check_cell(child, 0, 0, L'A', WA_NORMAL);

    WINDOW *nested = subpad(child, 0, 0, 1, 1);
    check(nested != NULL && delwin(child) == ERR);
    check(wmove(nested, 0, 2) == ERR);
    check_cell(nested, 0, 0, L'W', WA_NORMAL);
    check(waddch(nested, 'Q') == OK);
    check_cell(pad, 2, 3, L'Q', WA_NORMAL);
    check(delwin(nested) == OK);

    check(scrollok(child, true) == OK && wscrl(child, 1) == OK);
    check(wbkgd(child, '.' | A_BOLD) == OK);
    check(wmove(child, 0, 2) == OK && wclrtobot(child) == OK);
    check_cell(pad, 1, 1, L'1', WA_NORMAL);
    check_cell(pad, 1, 2, L'V', WA_BOLD);
    check_cell(pad, 1, 3, L'Q', WA_BOLD);
    check_cell(pad, 1, 5, L'5', WA_NORMAL);
    check_cell(pad, 2, 1, L'u', WA_NORMAL);
    check_cell(pad, 2, 5, L'y', WA_NORMAL);
    check(wmove(child, 0, 0) == OK);
    check(write(1, "SUBPAD-START", 12) == 12);
    check(prefresh(child, 0, 0, 6, 30, 7, 32) == OK);
    check(write(1, "SUBPAD-END", 10) == 10);
    check(delwin(child) == OK && delwin(pad) == OK);
}

static void check_subwindows(void) {
    WINDOW *parent = newwin(4, 8, 14, 40);
    check(parent != NULL);
    check(subwin(parent, 1, 1, 13, 40) == NULL);
    check(subwin(parent, 2, 1, 17, 40) == NULL);
    check(derwin(parent, 1, 1, 1, INT_MAX) == NULL);
    WINDOW *child = subwin(parent, 2, 4, 15, 42);
    check(child != NULL && delwin(parent) == ERR);
    WINDOW *leaf = derwin(child, 0, 0, 1, 1);
    check(leaf != NULL && delwin(child) == ERR);
    check(wmove(leaf, 0, 3) == ERR);
    check(touchwin(parent) == OK && wrefresh(parent) == OK);
    check(wrefresh(child) == OK && wrefresh(leaf) == OK);

    check(wmove(leaf, 0, 0) == OK && waddch(leaf, 'N') == OK);
    check(wmove(leaf, 0, 0) == OK);
    wcursyncup(leaf);
    check_current_cell(child, L'N', WA_NORMAL);
    check_current_cell(parent, L'N', WA_NORMAL);
    check(wrefresh(parent) == OK);
    check_cell(curscr, 16, 43, L' ', WA_NORMAL);
    wsyncup(leaf);
    check(wrefresh(parent) == OK);
    check_cell(curscr, 16, 43, L'N', WA_NORMAL);

    check(syncok(leaf, true) == OK && waddch(leaf, 'S') == OK);
    check(wrefresh(parent) == OK);
    check_cell(curscr, 16, 43, L'S', WA_NORMAL);
    check(wrefresh(child) == OK && wrefresh(leaf) == OK);
    check(wmove(parent, 2, 3) == OK && waddch(parent, 'D') == OK);
    check(wnoutrefresh(leaf) == OK && doupdate() == OK);
    check_cell(curscr, 16, 43, L'D', WA_NORMAL);
    wsyncdown(leaf);
    check(wrefresh(parent) == OK);
    WINDOW *cover = newwin(1, 1, 16, 43);
    check(cover != NULL && wrefresh(cover) == OK);
    check_cell(curscr, 16, 43, L' ', WA_NORMAL);
    check(wrefresh(leaf) == OK);
    check_cell(curscr, 16, 43, L'D', WA_NORMAL);
    check(delwin(cover) == OK);
    check(delwin(leaf) == OK && delwin(child) == OK && delwin(parent) == OK);
}

static void check_touched_lines(void) {
    WINDOW *window = newwin(3, 4, 9, 40);
    check(window != NULL && is_wintouched(window));
    check(wrefresh(window) == OK && !is_wintouched(window));
    check(waddch(window, 'T') == OK);
    check(wmove(window, 2, 0) == OK && waddch(window, 'B') == OK);
    check(is_linetouched(window, 0) && !is_linetouched(window, 1) && is_linetouched(window, 2));
    check(wmove(window, 1, 0) == OK && waddch(window, 'M') == OK);
    check(wtouchln(window, 1, 1, 0) == OK && !is_linetouched(window, 1));
    check(wtouchln(window, 2, 2, 0) == ERR && is_linetouched(window, 2));
    check(wtouchln(window, -1, 1, 1) == ERR && wtouchln(window, 0, -1, 0) == ERR);
    check(wnoutrefresh(window) == OK && !is_wintouched(window) && doupdate() == OK);
    check_cell(curscr, 9, 40, L'T', WA_NORMAL);
    check_cell(curscr, 10, 40, L' ', WA_NORMAL);
    check_cell(curscr, 11, 40, L'B', WA_NORMAL);
    check(touchline(window, 1, 1) == OK && is_linetouched(window, 1));
    check(!is_linetouched(window, 0) && !is_linetouched(window, 2));
    check(wrefresh(window) == OK && !is_wintouched(window));
    check_cell(curscr, 10, 40, L'M', WA_NORMAL);

    WINDOW *child = derwin(window, 1, 2, 1, 0);
    check(child != NULL && is_wintouched(child));
    check(untouchwin(child) == OK && !is_wintouched(child));
    check(touchwin(window) == OK && !is_wintouched(child));
    wsyncdown(child);
    check(is_wintouched(child) && untouchwin(window) == OK && !is_wintouched(window));
    check(is_wintouched(child) && delwin(child) == OK && delwin(window) == OK);

    WINDOW *pad = newpad(3, 4);
    check(pad != NULL && untouchwin(pad) == OK);
    check(touchwin(pad) == OK && pnoutrefresh(pad, 1, 0, 9, 40, 9, 43) == OK);
    check(is_linetouched(pad, 0) && !is_linetouched(pad, 1) && is_linetouched(pad, 2));
    check(delwin(pad) == OK);
}

static void check_window_copy(void) {
    WINDOW *source = newwin(2, 4, 7, 40);
    WINDOW *target = newwin(3, 4, 8, 42);
    check(source != NULL && target != NULL);
    wbkgdset(source, '.' | A_BOLD);
    check(wmove(source, 1, 2) == OK && waddch(source, ' ') == OK);
    check(waddch(source, 'Z' | A_UNDERLINE) == ERR);
    check(waddstr(target, "xy") == OK);
    check(wmove(target, 2, 1) == OK && waddch(target, 'C') == OK);
    check(wmove(target, 2, 1) == OK);
    wbkgdset(target, '-' | A_REVERSE);
    check(wattrset(target, A_REVERSE) == OK && untouchwin(target) == OK);
    check(overlay(source, target) == OK);
    check_current_cell(target, L'C', WA_NORMAL);
    check(is_linetouched(target, 0) && !is_linetouched(target, 1));
    check_cell(target, 0, 0, L'x', WA_NORMAL);
    check_cell(target, 0, 1, L'Z', WA_BOLD | WA_UNDERLINE);
    check(overwrite(source, target) == OK);
    check_cell(target, 0, 0, L'.', WA_BOLD);
    check(copywin(source, target, 0, 0, 1, 0, 1, 0, 0) == OK);
    check(copywin(source, target, 1, 3, 1, 0, 1, 1, 0) == ERR);
    check(copywin(source, target, 0, 0, 0, 0, INT_MAX, 0, 0) == ERR);
    check(copywin(source, target, -1, 0, 0, 0, 0, 0, 0) == ERR);
    check(wrefresh(target) == OK);
    check_cell(curscr, 8, 42, L'.', WA_BOLD);
    check_cell(curscr, 9, 42, L'-', WA_NORMAL);
    check(delwin(source) == OK && delwin(target) == OK);

    WINDOW *parent = newpad(3, 6);
    check(parent != NULL && waddstr(parent, "ABCDEFGHIJKL") == OK);
    WINDOW *child = subpad(parent, 2, 4, 1, 1);
    check(child != NULL && syncok(child, true) == OK && untouchwin(parent) == OK);
    check(copywin(parent, child, 0, 0, 0, 0, 1, 3, 0) == OK);
    check(is_wintouched(parent));
    check_cell(parent, 1, 0, L'G', WA_NORMAL);
    check_cell(parent, 1, 1, L'A', WA_NORMAL);
    check_cell(parent, 1, 4, L'D', WA_NORMAL);
    check_cell(parent, 1, 5, L'L', WA_NORMAL);
    check_cell(parent, 2, 1, L'G', WA_NORMAL);
    check_cell(parent, 2, 4, L'J', WA_NORMAL);
    check(copywin(child, parent, 0, 0, 0, 0, 1, 3, 0) == OK);
    check_cell(parent, 0, 0, L'A', WA_NORMAL);
    check_cell(parent, 1, 3, L'J', WA_NORMAL);
    check(copywin(parent, parent, 0, 0, 0, 1, 0, 4, 0) == OK);
    check_cell(parent, 0, 1, L'A', WA_NORMAL);
    check_cell(parent, 0, 4, L'D', WA_NORMAL);
    check(delwin(child) == OK && delwin(parent) == OK);

    check(setlocale(LC_CTYPE, "C.UTF-8") != NULL);
    source = newpad(2, 8);
    target = newpad(2, 8);
    check(source != NULL && target != NULL);
    cchar_t glyph, result;
    check(setcchar(&glyph, L"\u754c\u0301", WA_BOLD, 0, NULL) == OK);
    check(mvwadd_wch(source, 0, 0, &glyph) == OK && waddch(source, 'c') == OK);
    check(mvwadd_wch(source, 1, 3, &glyph) == OK);
    wbkgdset(target, '#');
    check(copywin(source, target, 0, 1, 0, 1, 0, 2, false) == OK);
    check(mvwin_wch(target, 0, 0, &result) == OK);
    check_complex_glyph(&result, L"\u754c\u0301", WA_BOLD);
    check_cell(target, 0, 2, L'c', WA_NORMAL);
    check(copywin(source, target, 1, 3, 1, 3, 1, 3, false) == OK);
    check(mvwin_wch(target, 1, 4, &result) == OK);
    check_complex_glyph(&result, L"\u754c\u0301", WA_BOLD);

    check(copywin(source, target, 0, 1, 0, 0, 0, 0, false) == OK);
    check_cell(target, 0, 0, L'#', WA_NORMAL);
    check_cell(target, 0, 1, L'#', WA_NORMAL);
    check(copywin(source, target, 1, 3, 1, 7, 1, 7, false) == OK);
    check_cell(target, 1, 7, L'#', WA_NORMAL);

    check(copywin(source, target, 0, 3, 1, 4, 1, 4, true) == OK);
    check(mvwin_wch(target, 1, 4, &result) == OK);
    check_complex_glyph(&result, L"\u754c\u0301", WA_BOLD);
    check(copywin(source, target, 0, 2, 1, 4, 1, 4, true) == OK);
    check_cell(target, 1, 3, L'#', WA_NORMAL);
    check_cell(target, 1, 4, L'c', WA_NORMAL);

    check(copywin(source, source, 0, 1, 0, 4, 0, 5, false) == OK);
    check(mvwin_wch(source, 0, 4, &result) == OK);
    check_complex_glyph(&result, L"\u754c\u0301", WA_BOLD);
    check_cell(source, 0, 5, L'c', WA_NORMAL);
    check(delwin(source) == OK && delwin(target) == OK);
    check(setlocale(LC_CTYPE, "C") != NULL);
}

static void check_window_duplicate(void) {
    WINDOW *parent = newwin(4, 8, 14, 50);
    check(parent != NULL && dupwin(NULL) == NULL);
    WINDOW *child = derwin(parent, 3, 4, 1, 2);
    check(child != NULL);
    register int y, x;
    WINDOW *windows[] = {child, NULL};
    int evaluations = 0;
    getbegyx(windows[evaluations++], y, x);
    check(y == 15 && x == 52 && evaluations == 1);
    getparyx(child, y, x);
    check(y == 1 && x == 2);
    getmaxyx(child, y, x);
    check(y == 3 && x == 4);

    check(waddstr(child, "TOP") == OK);
    check(wmove(child, 1, 0) == OK && waddstr(child, "abc") == OK);
    check(wmove(child, 2, 0) == OK && waddstr(child, "xyz") == OK);
    check(wmove(child, 1, 1) == OK && wsetscrreg(child, 1, 2) == OK);
    check(scrollok(child, true) == OK && untouchwin(child) == OK);
    check(touchline(child, 1, 1) == OK);
    wbkgdset(child, '.' | A_REVERSE);
    check(wattrset(child, A_BOLD) == OK);
    WINDOW *duplicate = dupwin(child);
    check(duplicate != NULL && delwin(parent) == ERR);
    getyx(duplicate, y, x);
    check(y == 1 && x == 1);
    getparyx(duplicate, y, x);
    check(y == -1 && x == -1);
    getbegyx(duplicate, y, x);
    check(y == 15 && x == 52);
    getmaxyx(duplicate, y, x);
    check(y == 3 && x == 4);
    check(getbkgd(duplicate) == ('.' | A_REVERSE));
    check(!is_linetouched(duplicate, 0) && is_linetouched(duplicate, 1) && !is_linetouched(duplicate, 2));
    check(waddch(duplicate, 'Q') == OK);
    check_cell(child, 1, 1, L'b', WA_NORMAL);
    check_cell(duplicate, 1, 1, L'Q', WA_BOLD | WA_REVERSE);
    check(delwin(child) == OK && delwin(parent) == OK);
    check(wscrl(duplicate, 1) == OK);
    check_cell(duplicate, 0, 0, L'T', WA_NORMAL);
    check_cell(duplicate, 1, 0, L'x', WA_NORMAL);
    check_cell(duplicate, 2, 0, L'.', WA_REVERSE);
    check(touchwin(duplicate) == OK && wrefresh(duplicate) == OK);
    check_cell(curscr, 16, 52, L'x', WA_NORMAL);
    check(delwin(duplicate) == OK);

    WINDOW *pad = newpad(3, 8);
    check(pad != NULL && pnoutrefresh(pad, 1, 2, 20, 45, 20, 48) == OK);
    WINDOW *pad_copy = dupwin(pad);
    check(pad_copy != NULL && delwin(pad) == OK);
    getbegyx(pad_copy, y, x);
    check(y == 20 && x == 45);
    check(wmove(pad_copy, 1, 2) == OK && pechochar(pad_copy, '*') == OK);
    check_cell(curscr, 20, 45, L'*', WA_NORMAL);
    check(delwin(pad_copy) == OK);
}

static void check_window_movement(void) {
    WINDOW *parent = newwin(5, 10, 1, 55);
    check(parent != NULL && mvderwin(parent, 0, 0) == ERR);
    WINDOW *middle = derwin(parent, 3, 4, 1, 1);
    WINDOW *sibling = derwin(parent, 1, 2, 0, 0);
    check(middle != NULL && sibling != NULL);
    WINDOW *leaf = derwin(middle, 1, 2, 1, 0);
    WINDOW *second = derwin(middle, 1, 2, 2, 2);
    check(leaf != NULL && second != NULL);
    check(wmove(parent, 2, 1) == OK && waddch(parent, 'O') == OK);
    check(wmove(parent, 3, 4) == OK && waddch(parent, 'N') == OK);
    check(wmove(parent, 4, 6) == OK && waddch(parent, 'T') == OK);
    check(wrefresh(parent) == OK && wrefresh(middle) == OK);
    check(wrefresh(leaf) == OK && wrefresh(second) == OK && wrefresh(sibling) == OK);
    check_cell(leaf, 0, 0, L'O', WA_NORMAL);
    check(mvderwin(middle, 3, 4) == ERR && mvderwin(middle, 2, INT_MAX) == ERR);
    check(!is_wintouched(middle) && !is_wintouched(leaf) && !is_wintouched(parent));
    check(mvderwin(middle, 2, 4) == OK);
    check(getpary(middle) == 2 && getparx(middle) == 4);
    check(getbegy(middle) == 2 && getbegx(middle) == 56 && !is_wintouched(sibling));
    check_cell(leaf, 0, 0, L'N', WA_NORMAL);
    check_cell(second, 0, 0, L'T', WA_NORMAL);
    check(waddch(leaf, 'Q') == OK);
    check_cell(parent, 3, 4, L'Q', WA_NORMAL);
    check_cell(parent, 2, 1, L'O', WA_NORMAL);
    check(wrefresh(parent) == OK && wrefresh(middle) == OK && is_wintouched(leaf));
    check(wrefresh(leaf) == OK);
    check_cell(curscr, 3, 56, L'Q', WA_NORMAL);

    check(mvwin(middle, 8, 60) == OK);
    check(getbegy(middle) == 8 && getbegx(middle) == 60);
    check(getpary(middle) == 2 && getparx(middle) == 4);
    check(mvwin(middle, LINES - 2, 60) == ERR && mvwin(middle, -1, 60) == ERR);
    check(mvwin(middle, INT_MAX, 60) == ERR && getbegy(middle) == 8);
    check(wrefresh(middle) == OK);
    check_cell(curscr, 9, 60, L'Q', WA_NORMAL);
    check(delwin(leaf) == OK && delwin(middle) == ERR);
    check(delwin(second) == OK && delwin(middle) == OK);
    check(delwin(parent) == ERR && delwin(sibling) == OK && delwin(parent) == OK);

    WINDOW *pad = newpad(3, 8);
    WINDOW *part = subpad(pad, 1, 2, 0, 0);
    check(pad != NULL && part != NULL && mvwin(pad, 0, 0) == ERR);
    check(wmove(pad, 2, 6) == OK && waddch(pad, 'P') == OK);
    check(mvderwin(part, 2, 6) == OK && prefresh(part, 0, 0, 18, 55, 18, 56) == OK);
    check_cell(curscr, 18, 55, L'P', WA_NORMAL);
    check(delwin(part) == OK && delwin(pad) == OK);
}

static void check_string_insertion(void) {
    WINDOW *window = newwin(2, 12, 0, 0);
    check(window != NULL && waddstr(window, "abcdef") == OK);
    check(mvwinsnstr(window, 0, 2, "PQ", 0) == OK);
    check(getcury(window) == 0 && getcurx(window) == 2);
    check(mvwins_nwstr(window, 0, 4, L"xyz", 2) == OK);
    check(mvwins_wstr(window, 0, 10, L"123") == OK && getcurx(window) == 10);
    char row[13];
    check(wmove(window, 0, 0) == OK && winnstr(window, row, 12) == 12);
    check(strcmp(row, "abPQxycdef12") == 0);
    check(wmove(window, 1, 0) == OK && winnstr(window, row, 12) == 12);
    check(strcmp(row, "            ") == 0);
    check(mvwinsnstr(window, 0, 12, "invalid", 1) == ERR);

    check(werase(window) == OK && waddstr(window, "abcdef") == OK);
    check(wmove(window, 1, 0) == OK && waddstr(window, "uvwxyz") == OK);
    check(mvwinsstr(window, 0, 2, "X\bY\rZ\t!\nK") == OK);
    check(getcury(window) == 0 && getcurx(window) == 2);
    check(wmove(window, 0, 0) == OK && winnstr(window, row, 12) == 12);
    check(strcmp(row, "Z       !   ") == 0);
    check(wmove(window, 1, 0) == OK && winnstr(window, row, 12) == 12);
    check(strcmp(row, "Kuvwxyz     ") == 0);

    check(setlocale(LC_CTYPE, "C.UTF-8") != NULL);
    const char prefix[] = { (char)0xc3 };
    check(winsnstr(window, prefix, sizeof(prefix)) == OK && winch(window) == 'K');
    check(winsstr(window, "\xff") == ERR && winch(window) == 'K');
    check(wins_wstr(window, L"\u0301") == ERR && winch(window) == 'K');
    wchar_t wide[13];
    check(werase(window) == OK && waddstr(window, "abc") == OK);
    check(mvwins_nwstr(window, 0, 1, L"e\u0301Z", 2) == OK && getcurx(window) == 1);
    check(mvwinnwstr(window, 0, 0, wide, 5) == 5 && wcscmp(wide, L"ae\u0301bc") == 0);
    check(mvwins_nwstr(window, 0, 2, L"QR", 0) == OK && getcurx(window) == 2);
    check(mvwinnwstr(window, 0, 0, wide, 7) == 7 && wcscmp(wide, L"ae\u0301QRbc") == 0);
    check(mvwins_wstr(window, 1, 10, L"\u754c\u0302Z") == OK && getcurx(window) == 10);
    check(winnwstr(window, wide, 3) == 2 && wcscmp(wide, L"\u754c\u0302") == 0);
    check(mvwinsstr(window, 1, 0, "e\xcc\x81Q") == OK && getcurx(window) == 0);
    check(winnwstr(window, wide, 3) == 3 && wcscmp(wide, L"e\u0301Q") == 0);
    check(werase(window) == OK && mvwinsch(window, 1, 10, 'T') == OK);
    check(mvwins_wstr(window, 1, 10, L"X\u754c\u0302Z") == OK);
    check(getcury(window) == 1 && getcurx(window) == 10);
    check(winnwstr(window, wide, 2) == 2 && wcscmp(wide, L"XT") == 0);
    check(mvwinsstr(window, 1, 11, "\xe7\x95\x8cZ") == OK);
    check(getcury(window) == 1 && getcurx(window) == 11 && winch(window) == 'T');
    check(setlocale(LC_CTYPE, "C") != NULL);
    check(delwin(window) == OK);
}

static void check_window_editing(void) {
    WINDOW *parent = newwin(4, 8, 8, 60);
    check(parent != NULL);
    const char *rows[] = {"Labcdef", "Lghijkl", "Lmnopqr", "Lstuvwx"};
    for (int row = 0; row < 4; row++) {
        check(wmove(parent, row, 0) == OK && waddstr(parent, rows[row]) == OK);
        check(waddch(parent, 'R') == (row == 3 ? ERR : OK));
    }
    WINDOW *child = derwin(parent, 4, 6, 0, 1);
    check(child != NULL && syncok(child, true) == OK);
    check(wrefresh(parent) == OK && untouchwin(child) == OK);
    wbkgdset(child, '.' | A_REVERSE);
    check(wattrset(child, A_BOLD) == OK);
    check(mvwinsch(child, 0, 2, 'X' | A_UNDERLINE) == OK);
    int y, x;
    getyx(child, y, x);
    check(y == 0 && x == 2);
    check(is_linetouched(child, 0) && !is_linetouched(child, 1) && is_wintouched(parent));
    check_cell(parent, 0, 3, L'X', WA_BOLD | WA_REVERSE | WA_UNDERLINE);
    check_cell(parent, 0, 4, L'c', WA_NORMAL);
    check_cell(parent, 0, 7, L'R', WA_NORMAL);
    check(mvwdelch(child, 0, 2) == OK);
    check_current_cell(child, L'c', WA_NORMAL);
    check_cell(child, 0, 5, L'.', WA_REVERSE);
    check(mvwinsch(child, 0, 4, 1) == OK);
    check_cell(child, 0, 4, L'^', WA_BOLD | WA_REVERSE);
    check_cell(child, 0, 5, L'A', WA_BOLD | WA_REVERSE);
    check(winsch(child, '\t') == OK);
    check_current_cell(child, L'.', WA_BOLD | WA_REVERSE);
    check(mvwdelch(child, 0, 6) == ERR);
    check_cell(parent, 1, 0, L'L', WA_NORMAL);

    cchar_t cell;
    check(setcchar(&cell, L"W", WA_UNDERLINE, 0, NULL) == OK);
    check(mvwins_wch(child, 1, 0, &cell) == OK);
    check_current_cell(child, L'W', WA_BOLD | WA_REVERSE | WA_UNDERLINE);
    check(wmove(child, 1, 1) == OK && wsetscrreg(child, 0, 1) == OK);
    check(winsertln(child) == OK);
    check_current_cell(child, L'.', WA_REVERSE);
    check_cell(parent, 2, 1, L'W', WA_BOLD | WA_REVERSE | WA_UNDERLINE);
    check_cell(parent, 3, 1, L'm', WA_NORMAL);
    check_cell(parent, 3, 0, L'L', WA_NORMAL);
    check_cell(parent, 3, 7, L'R', WA_NORMAL);
    check(wdeleteln(child) == OK);
    check_current_cell(child, L'g', WA_NORMAL);
    check_cell(parent, 2, 1, L'm', WA_NORMAL);
    check_cell(parent, 3, 1, L'.', WA_REVERSE);
    check(wrefresh(parent) == OK);
    check_cell(curscr, 9, 61, L'W', WA_BOLD | WA_REVERSE | WA_UNDERLINE);
    check(winsdelln(child, INT_MIN) == OK);
    check_cell(parent, 1, 1, L'.', WA_REVERSE);
    check_cell(parent, 0, 1, L'a', WA_NORMAL);
    check(delwin(child) == OK && delwin(parent) == OK);
}

static void check_window_extraction(void) {
    WINDOW *parent = newpad(2, 8);
    check(parent != NULL);
    check(waddstr(parent, "L") == OK && waddch(parent, 'a' | A_BOLD) == OK);
    check(waddch(parent, 'b' | A_REVERSE) == OK && waddstr(parent, "cdR") == OK);
    check(wmove(parent, 1, 0) == OK && waddstr(parent, "Lsecond") == OK);
    WINDOW *window = subpad(parent, 2, 4, 0, 1);
    check(window != NULL && untouchwin(window) == OK);

    check(winch(window) == ('a' | A_BOLD));
    check(mvwinch(window, 0, 1) == ('b' | A_REVERSE));
    check(mvwinch(window, 0, 4) == (chtype)ERR && winch(window) == ('b' | A_REVERSE));
    chtype cells[5] = {0, 0, 0, 0, '#'};
    check(winchnstr(window, cells, 2) == OK);
    check(cells[0] == ('b' | A_REVERSE) && cells[1] == 'c' && cells[2] == 0 && cells[4] == '#');
    check(winchnstr(window, cells, INT_MAX) == OK);
    check(cells[2] == 'd' && cells[3] == 0 && cells[4] == '#');
    check(winchnstr(window, cells, 0) == OK && cells[0] == 0);

    char text[6] = {0, 0, 0, 0, '#', '#'};
    check(mvwinnstr(window, 0, 0, text, 2) == 2 && strcmp(text, "ab") == 0);
    check(winnstr(window, text, 0) == ERR && strcmp(text, "ab") == 0);
    check(winstr(window, text) == OK && strcmp(text, "abcd") == 0 && text[5] == '#');
    check(mvwinstr(window, 1, 2, text) == OK && strcmp(text, "co") == 0);
    check(mvwinnstr(window, 2, 0, text, 1) == ERR && strcmp(text, "co") == 0);
    check(winnstr(window, NULL, 1) == ERR);

    wchar_t wide[4] = {0, 0, 0, L'#'};
    check(mvwinnwstr(window, 0, 1, wide, 2) == 2);
    check(wide[0] == L'b' && wide[1] == L'c' && wide[2] == L'\0' && wide[3] == L'#');
    check(winnwstr(window, wide, 0) == ERR && wide[0] == L'b');
    check(mvwinwstr(window, 1, 3, wide) == OK && wide[0] == L'o' && wide[1] == L'\0');

    cchar_t complex[4];
    check(setcchar(&complex[3], L"#", WA_NORMAL, 0, NULL) == OK);
    check(mvwin_wchnstr(window, 0, 0, complex, 2) == OK);
    attr_t attributes;
    short pair;
    check(getcchar(&complex[0], wide, &attributes, &pair, NULL) == OK);
    check(wide[0] == L'a' && attributes == WA_BOLD && pair == 0);
    check(getcchar(&complex[1], wide, &attributes, &pair, NULL) == OK);
    check(wide[0] == L'b' && attributes == WA_REVERSE && pair == 0);
    check(getcchar(&complex[2], NULL, NULL, NULL, NULL) == 1);
    check(getcchar(&complex[3], wide, &attributes, &pair, NULL) == OK && wide[0] == L'#');
    check(winch(window) == ('a' | A_BOLD) && !is_wintouched(window));
    check(delwin(window) == OK && delwin(parent) == OK);
}

static void check_window_cell_arrays(void) {
    WINDOW *parent = newwin(2, 6, 6, 60);
    check(parent != NULL && waddstr(parent, "L1234R") == OK);
    check(waddstr(parent, "Labcd") == OK && waddch(parent, 'R') == ERR);
    WINDOW *child = derwin(parent, 2, 4, 0, 1);
    check(child != NULL && wrefresh(parent) == OK && untouchwin(child) == OK);
    check(syncok(child, true) == OK);
    wbkgdset(child, '.' | A_REVERSE);
    check(wattrset(child, A_BOLD) == OK && scrollok(child, true) == OK);
    const chtype input[] = {' ' | A_UNDERLINE, 27, 'C' | A_REVERSE, 'D', 0};
    check(mvwaddchnstr(child, 0, 2, input, 0) == OK && !is_wintouched(child));
    check(mvwaddchstr(child, 0, 2, input) == OK && is_wintouched(parent));
    check(winch(child) == (' ' | A_UNDERLINE));
    check(mvwinch(child, 0, 3) == 27);
    check_cell(parent, 0, 5, L'R', WA_NORMAL);
    check_cell(parent, 1, 1, L'a', WA_NORMAL);
    check(wrefresh(parent) == OK);
    check_cell(curscr, 6, 63, L' ', WA_UNDERLINE);
    check_cell(curscr, 6, 64, L' ', WA_NORMAL);
    check_cell(curscr, 6, 65, L'R', WA_NORMAL);

    cchar_t cells[4];
    check(setcchar(&cells[0], L"W", WA_REVERSE, 0, NULL) == OK);
    check(setcchar(&cells[1], L"X", WA_UNDERLINE, 0, NULL) == OK);
    check(setcchar(&cells[2], L"", WA_NORMAL, 0, NULL) == OK);
    check(setcchar(&cells[3], L"Y", WA_NORMAL, 0, NULL) == OK);
    check(mvwadd_wchnstr(child, 1, 0, cells, 1) == OK);
    check_current_cell(child, L'W', WA_REVERSE);
    check_cell(child, 1, 1, L'b', WA_NORMAL);
    check(mvwadd_wchstr(child, 1, 0, cells) == OK);
    check_current_cell(child, L'W', WA_REVERSE);
    check_cell(child, 1, 1, L'X', WA_UNDERLINE);
    check_cell(child, 1, 2, L'c', WA_NORMAL);
    check(mvwin_wchnstr(child, 1, 0, cells, 2) == OK);
    check(mvwadd_wchnstr(child, 1, 2, cells, 2) == OK);
    check_current_cell(child, L'W', WA_REVERSE);
    check_cell(parent, 1, 4, L'X', WA_UNDERLINE);
    check_cell(parent, 1, 5, L'R', WA_NORMAL);
    check(mvwaddchnstr(child, 1, 4, input, 2) == ERR);
    check(waddchnstr(child, NULL, 1) == ERR);
    check(delwin(child) == OK && delwin(parent) == OK);
}

static void check_window_rendition(void) {
    check((termattrs() & ~A_ALTCHARSET) == (A_BOLD | A_REVERSE | A_STANDOUT | A_UNDERLINE));
    check(term_attrs() == termattrs());
    WINDOW *parent = newwin(2, 6, 11, 60);
    check(parent != NULL && waddstr(parent, "L1234R") == OK);
    WINDOW *child = derwin(parent, 2, 4, 0, 1);
    check(child != NULL && wrefresh(parent) == OK && untouchwin(child) == OK);
    check(syncok(child, true) == OK);
    check(wattr_set(child, WA_BOLD, 0, NULL) == OK);
    check(wattr_on(child, WA_REVERSE, NULL) == OK && wattroff(child, A_BOLD) == OK);
    check(wattron(child, A_UNDERLINE) == OK && wattr_off(child, WA_REVERSE, NULL) == OK);
    attr_t attributes;
    short pair = -1;
    check(wcolor_set(child, 0, NULL) == OK && wcolor_set(child, 1, NULL) == ERR);
    check(wattr_get(child, &attributes, &pair, NULL) == OK && attributes == WA_UNDERLINE && pair == 0);
    check(wattr_get(child, NULL, NULL, NULL) == OK && !is_wintouched(child));
    check(mvwchgat(child, 0, 1, 0, WA_REVERSE, 0, NULL) == OK && !is_wintouched(child));
    check(wchgat(child, INT_MAX, WA_REVERSE, 0, NULL) == OK && is_wintouched(parent));
    check_current_cell(child, L'2', WA_REVERSE);
    check_cell(parent, 0, 1, L'1', WA_NORMAL);
    check_cell(parent, 0, 4, L'4', WA_REVERSE);
    check_cell(parent, 0, 5, L'R', WA_NORMAL);
    check(wattr_get(child, &attributes, NULL, NULL) == OK && attributes == WA_UNDERLINE);
    check(wmove(child, 1, 0) == OK && wstandout(child) == 1 && waddch(child, 'S') == OK);
    check(wstandend(child) == 1 && waddch(child, 'Z') == OK);
    check_cell(child, 1, 0, L'S', WA_STANDOUT | WA_UNDERLINE);
    check_cell(child, 1, 1, L'Z', WA_NORMAL);
    check(wrefresh(parent) == OK);
    check_cell(curscr, 11, 62, L'2', WA_REVERSE);
    check_cell(curscr, 12, 61, L'S', WA_STANDOUT | WA_UNDERLINE);
    check(delwin(child) == OK && delwin(parent) == OK);
}

static void check_window_colors(void) {
    check(has_colors() && COLORS == 0 && COLOR_PAIRS == 0);
    check(init_pair(1, COLOR_RED, COLOR_BLUE) == ERR);
    check(start_color() == OK && COLORS == 8 && COLOR_PAIRS == 64);
    check(init_pair(0, COLOR_RED, COLOR_BLUE) == ERR);
    check(init_pair(COLOR_PAIRS, COLOR_RED, COLOR_BLUE) == ERR);
    check(init_pair(1, COLORS, COLOR_BLUE) == ERR);
    check(init_pair(1, COLOR_RED, COLOR_BLUE) == OK);
    check(init_pair(2, COLOR_GREEN, COLOR_BLACK) == OK);
    check(start_color() == OK);
    short foreground, background, pair;
    check(pair_content(1, &foreground, &background) == OK);
    check(foreground == COLOR_RED && background == COLOR_BLUE);

    WINDOW *window = newwin(2, 7, 17, 61);
    check(window != NULL && wattr_set(window, WA_NORMAL, 1, NULL) == OK);
    check(waddch(window, 'C') == OK);
    check(waddch(window, 'N' | COLOR_PAIR(2) | A_BOLD) == OK);
    check(PAIR_NUMBER(mvwinch(window, 0, 0)) == 1);
    check(mvwinch(window, 0, 1) == ('N' | COLOR_PAIR(2) | A_BOLD));
    check(wmove(window, 0, 2) == OK);
    cchar_t cell;
    check(setcchar(&cell, L"W", WA_NORMAL, 2, NULL) == OK && wadd_wch(window, &cell) == OK);
    check(wcolor_set(window, 0, NULL) == OK && waddch(window, 'D') == OK);
    check(mvwinch(window, 0, 3) == 'D');
    check(mvwin_wch(window, 0, 2, &cell) == OK);
    wchar_t text[2];
    attr_t attributes;
    check(getcchar(&cell, text, &attributes, &pair, NULL) == OK);
    check(text[0] == L'W' && attributes == WA_NORMAL && pair == 2);
    check(wattr_get(window, &attributes, &pair, NULL) == OK && pair == 0);
    check(mvwchgat(window, 0, 1, 1, WA_NORMAL, 1, NULL) == OK);
    check(winch(window) == ('N' | COLOR_PAIR(1)));
    check(wrefresh(window) == OK);
    check(PAIR_NUMBER(mvwinch(curscr, 17, 61)) == 1);
    check(init_pair(1, COLOR_CYAN, COLOR_YELLOW) == OK);
    check(pair_content(1, &foreground, &background) == OK);
    check(foreground == COLOR_CYAN && background == COLOR_YELLOW);
    check(delwin(window) == OK);
}

static void check_terminal_palette(void) {
    short red, green, blue;
    check(color_content(COLOR_RED, &red, &green, &blue) == OK);
    check(red > 0 && green == 0 && blue == 0);
    check(color_content(COLORS, &red, &green, &blue) == ERR);
    check(color_content(COLOR_RED, NULL, &green, &blue) == ERR);
    if (!can_change_color()) {
        check(init_color(COLOR_CYAN, 1000, 500, 0) == ERR);
        return;
    }

    check(init_color(COLORS, 1000, 500, 0) == ERR);
    check(init_color(COLOR_CYAN, 1000, -1, 0) == ERR);
    check(init_color(COLOR_CYAN, 1001, 500, 0) == ERR);
    check(init_color(COLOR_CYAN, 1000, 500, 0) == OK);
    check(color_content(COLOR_CYAN, &red, &green, &blue) == OK);
    check(red == 1000 && green == 500 && blue == 0);
    check(write(1, "PALETTE-ENDWIN", 14) == 14);
    check(endwin() == OK && isendwin());
    check(write(1, "PALETTE-RESUME", 14) == 14);
    check(initscr() == stdscr && !isendwin());
    check(color_content(COLOR_CYAN, &red, &green, &blue) == OK);
    check(red == 1000 && green == 500 && blue == 0);
    check(start_color() == OK);
    check(doupdate() == OK);
}

static void check_window_borders(void) {
    WINDOW *parent = newwin(4, 8, 14, 60);
    check(parent != NULL && waddstr(parent, "L123456R") == OK);
    check(waddstr(parent, "LabcdefR") == OK);
    check(waddstr(parent, "LuvwxyzR") == OK);
    WINDOW *child = derwin(parent, 3, 4, 0, 1);
    check(child != NULL && syncok(child, true) == OK);
    check(wrefresh(parent) == OK && untouchwin(child) == OK);
    check(mvwhline(child, 1, 1, '*' | A_BOLD, INT_MAX) == OK);
    check(winch(child) == ('*' | A_BOLD) && !is_linetouched(child, 0) && is_linetouched(child, 1));
    check(mvwvline(child, 1, 0, '|', INT_MAX) == OK && winch(child) == '|');
    check_cell(parent, 2, 1, L'|', WA_NORMAL);
    check(wborder(child, '[', ']', '=', '_', '1', '2', '3', '4') == OK);
    check(winch(child) == '[' && mvwinch(child, 2, 3) == '4');
    check(box(child, 0, 0) == OK);
    check(winch(child) == ACS_LRCORNER);
    check(mvwinch(child, 0, 0) == ACS_ULCORNER);
    check(mvwinch(child, 0, 1) == ACS_HLINE);
    check(mvwinch(child, 1, 0) == ACS_VLINE);
    check(box_set(child, WACS_VLINE, WACS_HLINE) == OK);
    check(winch(child) == ACS_VLINE);
    check(mvwhline_set(child, 1, 1, WACS_HLINE, 1) == OK && winch(child) == ACS_HLINE);
    check(mvwvline_set(child, 1, 2, WACS_PLUS, 1) == OK && winch(child) == ACS_PLUS);
    check(mvwvline_set(child, 3, 2, WACS_PLUS, 1) == ERR);
    check_cell(parent, 0, 0, L'L', WA_NORMAL);
    check_cell(parent, 0, 5, L'5', WA_NORMAL);
    check(wrefresh(parent) == OK);
    check(mvwinch(curscr, 14, 61) == ACS_ULCORNER);
    check(mvwinch(curscr, 15, 63) == ACS_PLUS);
    check(delwin(child) == OK && delwin(parent) == OK);
}

static void check_input_modes(const struct termios *shell) {
    struct termios attrs;
    struct timespec start, finish;
    check(halfdelay(0) == ERR && halfdelay(256) == ERR);
    check(halfdelay(1) == OK);
    check(tcgetattr(0, &attrs) == 0 && !(attrs.c_lflag & ICANON));
    check(attrs.c_cc[VMIN] == 0 && attrs.c_cc[VTIME] == 1);
    check(clock_gettime(CLOCK_MONOTONIC, &start) == 0);
    check(getch() == ERR);
    check(clock_gettime(CLOCK_MONOTONIC, &finish) == 0);
    check((finish.tv_sec - start.tv_sec) * 1000000000L + finish.tv_nsec - start.tv_nsec >= 90000000);
    check(nocbreak() == OK);
    check(tcgetattr(0, &attrs) == 0 && (attrs.c_lflag & ICANON) && (attrs.c_iflag & ICRNL));

    check(raw() == OK && nonl() == OK);
    check(tcgetattr(0, &attrs) == 0 && !(attrs.c_lflag & (ICANON | ISIG)));
    check(!(attrs.c_iflag & (ICRNL | IXON)) && attrs.c_cc[VMIN] == 1 && attrs.c_cc[VTIME] == 0);
    check(write(1, "INPUT-RAW", 9) == 9);
    check(getch() == 3 && getch() == 19 && getch() == '\r');
    check(nl() == OK);
    check(write(1, "INPUT-NL", 8) == 8);
    check(getch() == '\n');
    check(keypad(stdscr, true) == OK);
    check(getch() == KEY_ENTER);
    check(keypad(stdscr, false) == OK);
    check(ungetch('\r') == OK && getch() == '\r');

    noqiflush();
    check(tcgetattr(0, &attrs) == 0 && (attrs.c_lflag & NOFLSH));
    qiflush();
    check(tcgetattr(0, &attrs) == 0 && !(attrs.c_lflag & NOFLSH));
    check(intrflush(stdscr, !(shell->c_lflag & NOFLSH)) == OK);
    check(noraw() == OK);
    check(tcgetattr(0, &attrs) == 0 && (attrs.c_lflag & ICANON) && (attrs.c_lflag & ISIG));
    check(attrs.c_iflag & IXON);
    check(cbreak() == OK);
}

static int tty_matches(const struct termios *expected) {
    struct termios actual;
    return tcgetattr(0, &actual) == 0 &&
           actual.c_iflag == expected->c_iflag && actual.c_oflag == expected->c_oflag &&
           actual.c_cflag == expected->c_cflag && actual.c_lflag == expected->c_lflag &&
           memcmp(actual.c_cc, expected->c_cc, NCCS) == 0;
}

static void check_saved_modes(const struct termios *shell) {
    struct termios initial, saved, program, updated_shell;
    check(resetty() == ERR);
    check(tcgetattr(0, &initial) == 0);
    check(reset_shell_mode() == OK && tty_matches(shell) && !isendwin());
    check(reset_prog_mode() == OK && tty_matches(&initial));

    saved = initial;
    saved.c_cc[VERASE] = 8;
    check(tcsetattr(0, TCSANOW, &saved) == 0 && def_prog_mode() == OK);
    /* A program save made while in shell mode still snapshots program settings. */
    check(reset_shell_mode() == OK && savetty() == OK);
    updated_shell = *shell;
    updated_shell.c_cc[VKILL] = 24;
    check(tcsetattr(0, TCSANOW, &updated_shell) == 0 && def_shell_mode() == OK);

    program = initial;
    program.c_cc[VMIN] = 0;
    program.c_cc[VTIME] = 1;
    check(tcsetattr(0, TCSANOW, &program) == 0 && def_prog_mode() == OK);
    check(resetty() == OK && tty_matches(&saved));
    check(write(1, "MODE-SAVED", 10) == 10);
    check(getch() == 'm');
    check(reset_prog_mode() == OK && tty_matches(&program));

    check(endwin() == OK && isendwin() && tty_matches(&updated_shell));
    check(doupdate() == OK && !isendwin() && tty_matches(&program));
    check(tcsetattr(0, TCSANOW, shell) == 0 && def_shell_mode() == OK);
    check(tcsetattr(0, TCSANOW, &initial) == 0 && def_prog_mode() == OK);
    check(write(1, "MODE-RESTORED", 13) == 13);
}

static void check_input_flush(void) {
    check(keypad(stdscr, true) == OK);
    check(write(1, "INPUT-FLUSH", 11) == 11);
    /* The decoder consumes '?' while checking whether kcud1 extends kcuu1. */
    check(getch() == KEY_UP);
    struct pollfd input = { .fd = 0, .events = POLLIN };
    check(poll(&input, 1, 1000) == 1 && (input.revents & POLLIN));
    check(ungetch('u') == OK && flushinp() == OK);
    check(nodelay(stdscr, true) == OK && getch() == ERR);
    check(nodelay(stdscr, false) == OK);
    check(keypad(stdscr, false) == OK);
    check(write(1, "INPUT-FRESH", 11) == 11);
    check(getch() == 'f');

    int saved = dup(0);
    int ends[2];
    check(saved >= 0 && pipe(ends) == 0 && dup2(ends[0], 0) == 0);
    check(ungetch('u') == OK && flushinp() == OK);
    check(dup2(saved, 0) == 0);
    check(close(saved) == 0 && close(ends[0]) == 0 && close(ends[1]) == 0);
    check(nodelay(stdscr, true) == OK && getch() == ERR);
    check(nodelay(stdscr, false) == OK);
}

static void check_line_input(void) {
    check(setlocale(LC_CTYPE, "C.UTF-8") != NULL);
    check(nocbreak() == OK && nonl() == OK && echo() == OK);
    struct termios before, after;
    check(tcgetattr(0, &before) == 0 && (before.c_lflag & ICANON));
    const cc_t erase = before.c_cc[VERASE], kill = before.c_cc[VKILL];
    check((unsigned char)erasechar() == erase && (unsigned char)killchar() == kill);
    wchar_t control = L'!';
    before.c_cc[VERASE] = 0;
    before.c_cc[VKILL] = 0;
    check(tcsetattr(0, TCSANOW, &before) == 0);
    check(erasewchar(&control) == ERR && killwchar(&control) == ERR && control == L'!');
    before.c_cc[VERASE] = 8;
    before.c_cc[VKILL] = 24;
    check(tcsetattr(0, TCSANOW, &before) == 0);
    check(erasewchar(&control) == OK && control == 8);
    check(killwchar(&control) == OK && control == 24);
    char bytes[6] = { [5] = '!' };
    check(write(1, "LINE-BYTES", 10) == 10);
    check(mvgetnstr(19, 20, bytes, 5) == OK);
    check(strcmp(bytes, "xy\xc3\xa9") == 0 && bytes[5] == '!');
    check(getcury(stdscr) == 20 && getcurx(stdscr) == 0);
    check(mvinch(19, 20) == 'x' && mvinch(19, 21) == 'y');
    cchar_t echoed;
    wchar_t text[4];
    attr_t attributes;
    short pair;
    check(mvwin_wch(stdscr, 19, 22, &echoed) == OK);
    check(getcchar(&echoed, text, &attributes, &pair, NULL) == OK && wcscmp(text, L"\u00e9") == 0);
    check(tcgetattr(0, &after) == 0 && after.c_lflag == before.c_lflag && after.c_iflag == before.c_iflag);
    check(after.c_cc[VMIN] == before.c_cc[VMIN] && after.c_cc[VTIME] == before.c_cc[VTIME]);
    check(after.c_cc[VERASE] == 8 && after.c_cc[VKILL] == 24);

    WINDOW *pad = newpad(3, 4);
    wint_t echoed_line[5];
    check(pad != NULL && nodelay(pad, true) == OK);
    check(ungetch('Q') == OK && ungetch(8) == OK && ungetch('x') == OK);
    check(unget_wch(0x0302) == OK && ungetch(8) == OK && unget_wch(0x0301) == OK && unget_wch(0x754c) == OK);
    check(mvwgetn_wstr(pad, 0, 3, echoed_line, 4) == ERR);
    check(echoed_line[0] == 0x754c && echoed_line[1] == 0x0302 && echoed_line[2] == 'Q' && echoed_line[3] == 0);
    check(getcury(pad) == 1 && getcurx(pad) == 3 && mvwinch(pad, 0, 3) == ' ');
    check(mvwinnwstr(pad, 1, 0, text, 3) == 3 && wcscmp(text, L"\u754c\u0302Q") == 0);

    check(werase(pad) == OK && scrollok(pad, true) == OK && wsetscrreg(pad, 0, 1) == OK);
    check(ungetch('R') == OK && ungetch(8) == OK && ungetch('Q') == OK && unget_wch(0x754c) == OK && ungetch('a') == OK);
    check(mvwgetn_wstr(pad, 1, 2, echoed_line, 4) == ERR);
    check(echoed_line[0] == 'a' && echoed_line[1] == 0x754c && echoed_line[2] == 'R' && echoed_line[3] == 0);
    check(getcury(pad) == 1 && getcurx(pad) == 3);
    check(mvwinch(pad, 0, 2) == 'a');
    check(mvwinnwstr(pad, 1, 0, text, 2) == 2 && wcscmp(text, L"\u754cR") == 0);

    check(werase(pad) == OK && scrollok(pad, false) == OK);
    check(ungetch('z') == OK && ungetch(24) == OK && unget_wch(0x754c) == OK);
    check(mvwgetn_wstr(pad, 0, 1, echoed_line, 4) == ERR);
    check(echoed_line[0] == 'z' && echoed_line[1] == 0 && getcurx(pad) == 2);
    check(mvwinch(pad, 0, 0) == ' ' && mvwinch(pad, 0, 1) == 'z' && mvwinch(pad, 0, 2) == ' ');
    check(ungetch('q') == OK && ungetch(8) == OK && unget_wch(0x754c) == OK);
    check(mvwgetn_wstr(pad, 1, 0, echoed_line, 4) == ERR);
    check(echoed_line[0] == 'q' && echoed_line[1] == 0 && getcurx(pad) == 1);
    check(mvwinch(pad, 1, 0) == 'q' && mvwinch(pad, 1, 1) == ' ');
    check(delwin(pad) == OK);

    check(noecho() == OK && cbreak() == OK && nl() == OK && keypad(stdscr, true) == OK);
    wint_t wide[4] = { [3] = 1234 };
    check(write(1, "LINE-WIDE", 9) == 9);
    check(getn_wstr(wide, 2) == OK);
    check(wide[0] == 0x0416 && wide[1] == 0x1f600 && wide[2] == 0 && wide[3] == 1234);
    check(keypad(stdscr, false) == OK);
    wint_t character;
    check(ungetch(KEY_UP) == OK && unget_wch(0x0104) == OK && unget_wch(0x1f600) == OK);
    check(get_wch(&character) == OK && character == 0x1f600);
    check(get_wch(&character) == OK && character == 0x0104);
    check(get_wch(&character) == KEY_CODE_YES && character == KEY_UP);
    check(unget_wch(0xd800) == ERR);

    check(nodelay(stdscr, true) == OK);
    int queued = 0;
    while (queued < 128 && ungetch('s') == OK) queued++;
    check(queued > 4 && queued < 128);
    for (int i = 0; i < 3; i++) check(getch() == 's');
    check(unget_wch(0x1f600) == ERR);
    for (int i = 3; i < queued; i++) check(getch() == 's');
    check(getch() == ERR);
    check(nodelay(stdscr, false) == OK);

    check(ungetch('\n') == OK && ungetch(0xa9) == OK && ungetch(0xc3) == OK);
    check(getnstr(bytes, 2) == ERR && bytes[0] == '\0');
    check(nocbreak() == OK && nodelay(stdscr, true) == OK);
    check(ungetch('p') == OK && getnstr(bytes, 5) == ERR && strcmp(bytes, "p") == 0);
    check(tcgetattr(0, &after) == 0 && (after.c_lflag & ICANON));
    check(nodelay(stdscr, false) == OK && cbreak() == OK);
    check(tcgetattr(0, &after) == 0);
    after.c_cc[VERASE] = erase;
    after.c_cc[VKILL] = kill;
    check(tcsetattr(0, TCSANOW, &after) == 0);
    check(setlocale(LC_CTYPE, "C") != NULL);
}

static int print_arguments(WINDOW *window, const char *format, ...) {
    va_list args;
    va_start(args, format);
    int result = vw_printw(window, format, args);
    va_end(args);
    return result;
}

static int scan_arguments(WINDOW *window, const char *format, ...) {
    va_list args;
    va_start(args, format);
    int result = vw_scanw(window, format, args);
    va_end(args);
    return result;
}

static void push_line(const char *text) {
    check(ungetch('\n') == OK);
    for (size_t length = strlen(text); length > 0; length--)
        check(ungetch((unsigned char)text[length - 1]) == OK);
}

static void check_formatted_io(void) {
    WINDOW *window = newwin(4, 70, 18, 0);
    WINDOW *pad = newpad(2, 8);
    check(window != NULL && pad != NULL);
    char text[24];
    check(mvwprintw(window, 0, 0, "%2$04x:%1$s", "hex", 42) == OK);
    check(mvwinnstr(window, 0, 0, text, 8) == 8 && strcmp(text, "002a:hex") == 0);
    check(wmove(window, 1, 0) == OK && print_arguments(window, "%lld %.2f", 12345678901LL, 2.5) == OK);
    check(mvwinnstr(window, 1, 0, text, 16) == 16 && strcmp(text, "12345678901 2.50") == 0);
    check(wmove(window, 2, 0) == OK && wprintw(window, "%d", -17) == OK);
    check(mvwinnstr(window, 2, 0, text, 3) == 3 && strcmp(text, "-17") == 0);
    check(mvwprintw(window, -1, 0, "bad") == ERR);
    check(mvprintw(19, 35, "%s", "fmt") == OK && printw(":%d", 3) == OK);
    check(mvinnstr(19, 35, text, 5) == 5 && strcmp(text, "fmt:3") == 0);

    int decimal = 0, consumed = 0;
    unsigned int hex = 0;
    check(write(1, "SCAN-LONG", 9) == 9);
    check(scan_arguments(pad, "%d %x%n", &decimal, &hex, &consumed) == OK);
    check(decimal == 99 && hex == 0x1234 && consumed == 2207);
    push_line("13");
    check(mvwscanw(window, -1, 0, "%d", &decimal) == ERR);
    check(mvwscanw(window, 3, 5, "%d", &decimal) == OK && decimal == 13);
    check(getcury(window) == 3 && getcurx(window) == 5);
    push_line("25");
    check(wscanw(pad, "%d", &decimal) == OK && decimal == 25);
    push_line("37");
    check(mvscanw(19, 48, "%d", &decimal) == OK && decimal == 37);
    push_line("49");
    check(scanw("%d", &decimal) == OK && decimal == 49);
    push_line("");
    check(wscanw(pad, "%d", &decimal) == ERR && decimal == 49);
    check(delwin(pad) == OK && delwin(window) == OK);
}

static void check_key_names(void) {
    check(strcmp(unctrl('Z' | A_BOLD), "Z") == 0);
    check(strcmp(unctrl(0), "^@") == 0 && strcmp(unctrl(127), "^?") == 0);
    check(strcmp(keyname(27), "^[") == 0 && strcmp(keyname(KEY_LEFT), "KEY_LEFT") == 0);
    check(strcmp(keyname(KEY_F(0)), "KEY_F(0)") == 0);
    check(strcmp(keyname(KEY_F(20)), "KEY_F(20)") == 0);
    check(strcmp(keyname(KEY_F(63)), "KEY_F(63)") == 0);
    check(strcmp(keyname(-2), "UNKNOWN KEY") == 0);
    check(meta(NULL, true) == ERR);

    cchar_t cell;
    check(setcchar(&cell, L"\1", WA_BOLD, 0, NULL) == OK);
    check(wcscmp(wunctrl(&cell), L"^A") == 0 && wunctrl(NULL) == NULL);
    check(strcmp(key_name(127), "^?") == 0);
    check(setlocale(LC_CTYPE, "C.UTF-8") != NULL);
    check(strcmp(key_name(0x0104), "\xc4\x84") == 0 && strcmp(keyname(KEY_LEFT), "KEY_LEFT") == 0);
    check(setcchar(&cell, L"\u0416", WA_BOLD, 0, NULL) == OK);
    check(wcscmp(wunctrl(&cell), L"\u0416") == 0);
    check(setlocale(LC_CTYPE, "C") != NULL);
}

static void check_meta_input(void) {
    struct termios attrs;
    check(meta(NULL, false) == OK && raw() == OK);
    check(tcgetattr(0, &attrs) == 0 && (attrs.c_iflag & ISTRIP));
    check(strcmp(keyname(0xc1), "UNKNOWN KEY") == 0);
    check(write(1, "META-SEVEN", 10) == 10 && getch() == 'A');
    check(meta(stdscr, true) == OK);
    check(tcgetattr(0, &attrs) == 0 && !(attrs.c_iflag & ISTRIP));
    check(strcmp(keyname(0xc1), "-A") == 0 && strcmp(keyname(0x81), "-^A") == 0);
    check(write(1, "META-EIGHT", 10) == 10 && getch() == 0xc1);
    check(noraw() == OK && cbreak() == OK);
}

static void check_window_storage(void) {
    char path[] = "/tmp/curses-XXXXXX";
    int fd = mkstemp(path);
    check(fd >= 0);
    FILE *stream = fdopen(fd, "w+b");
    check(stream != NULL);

    WINDOW *parent = newwin(4, 8, 7, 5);
    check(parent != NULL);
    WINDOW *child = derwin(parent, 3, 4, 1, 2);
    check(child != NULL);
    check(wattron(child, A_BOLD) == OK);
    wbkgdset(child, '.' | A_UNDERLINE);
    check(wmove(child, 0, 0) == OK && waddstr(child, "abc") == OK);
    check(wmove(child, 1, 0) == OK && waddstr(child, "xy") == OK);
    check(wmove(child, 2, 0) == OK && waddstr(child, "uvw") == OK);
    check(wmove(child, 2, 2) == OK);
    check(scrollok(child, true) == OK && wsetscrreg(child, 1, 2) == OK);
    check(putwin(child, stream) == OK);
    check(delwin(child) == OK && delwin(parent) == OK);

    WINDOW *pad = newpad(5, 8);
    check(pad != NULL && wmove(pad, 1, 2) == OK && waddstr(pad, "PAD") == OK);
    check(pnoutrefresh(pad, 1, 2, 22, 45, 22, 49) == OK);
    check(putwin(pad, stream) == OK && delwin(pad) == OK);
    check(fclose(stream) == 0);

    stream = fopen(path, "rb");
    check(stream != NULL);
    WINDOW *window = getwin(stream);
    check(window != NULL && getmaxy(window) == 3 && getmaxx(window) == 4);
    check(getbegy(window) == 8 && getbegx(window) == 7);
    check(getpary(window) == -1 && getparx(window) == -1);
    check(getcury(window) == 2 && getcurx(window) == 2);
    check(getbkgd(window) == ('.' | A_UNDERLINE));
    check((mvwinch(window, 0, 0) & (A_CHARTEXT | A_BOLD)) == ('a' | A_BOLD));
    check((mvwinch(window, 1, 1) & A_CHARTEXT) == 'y');
    check(wscrl(window, 1) == OK);
    check((mvwinch(window, 0, 2) & A_CHARTEXT) == 'c');
    check((mvwinch(window, 1, 2) & A_CHARTEXT) == 'w');
    check(delwin(window) == OK);

    pad = getwin(stream);
    check(pad != NULL && getmaxy(pad) == 5 && getmaxx(pad) == 8);
    check(getcury(pad) == 1 && getcurx(pad) == 5);
    check(pechochar(pad, '!') == OK);
    check((mvwinch(pad, 1, 2) & A_CHARTEXT) == 'P');
    check((mvwinch(pad, 1, 5) & A_CHARTEXT) == '!');
    check(delwin(pad) == OK && getwin(stream) == NULL && feof(stream));

    rewind(stream);
    unsigned char clipped[80];
    check(fread(clipped, 1, sizeof(clipped), stream) == sizeof(clipped));
    check(fclose(stream) == 0 && unlink(path) == 0);
    stream = fmemopen(clipped, sizeof(clipped), "rb");
    check(stream != NULL && getwin(stream) == NULL && feof(stream));
    check(fclose(stream) == 0);
}

static void check_screen_dump(void) {
    char path[] = "/tmp/curses-screen-XXXXXX";
    int fd = mkstemp(path);
    check(fd >= 0 && close(fd) == 0);
    WINDOW *window = newwin(1, 8, 21, 60);
    check(window != NULL && waddstr(window, "OLD") == OK);
    check(wrefresh(window) == OK);

    check(wmove(window, 0, 0) == OK && waddstr(window, "DUMP") == OK);
    check(wnoutrefresh(window) == OK && scr_dump(path) == OK);
    check((mvwinch(curscr, 21, 60) & A_CHARTEXT) == 'O');

    check(wmove(window, 0, 0) == OK && waddstr(window, "LIVE") == OK);
    check(wrefresh(window) == OK);
    check(scr_restore(path) == OK);
    check((mvwinch(curscr, 21, 60) & A_CHARTEXT) == 'L');
    check(doupdate() == OK);
    check(getcury(curscr) == 21 && getcurx(curscr) == 64);
    check((mvwinch(curscr, 21, 60) & A_CHARTEXT) == 'D');
    check((mvwinch(window, 0, 0) & A_CHARTEXT) == 'L');

    check(truncate(path, 80) == 0);
    check(wmove(window, 0, 0) == OK && waddstr(window, "KEEP") == OK);
    check(wnoutrefresh(window) == OK && scr_restore(path) == ERR);
    check(doupdate() == OK && (mvwinch(curscr, 21, 60) & A_CHARTEXT) == 'K');
    check(delwin(window) == OK && unlink(path) == 0);
    check(scr_restore(path) == ERR);
}

static void check_screen_inheritance(void) {
    char path[] = "/tmp/curses-inherit-XXXXXX";
    int fd = mkstemp(path);
    check(fd >= 0 && close(fd) == 0);
    WINDOW *window = newwin(1, 10, 21, 60);
    check(window != NULL && waddstr(window, "SAVED") == OK);

    check(write(1, "INHERIT-FRESH", 13) == 13);
    check(clearok(curscr, true) == OK && wrefresh(window) == OK);
    check(scr_dump(path) == OK && scr_set(path) == OK && doupdate() == OK);
    check(scr_dump(path) == OK);
    check(wmove(window, 0, 0) == OK && waddstr(window, "PEND!") == OK);
    check(wnoutrefresh(window) == OK && scr_init(path) == OK && doupdate() == OK);
    check((mvwinch(curscr, 21, 60) & A_CHARTEXT) == 'P');

    pid_t writer = fork();
    check(writer >= 0);
    if (writer == 0) _Exit(write(1, "INHERIT-STALE", 13) == 13 ? 0 : 1);
    int status;
    check(waitpid(writer, &status, 0) == writer && WIFEXITED(status) && WEXITSTATUS(status) == 0);
    check(scr_set(path) == OK && doupdate() == OK);
    check((mvwinch(curscr, 21, 60) & A_CHARTEXT) == 'S');
    check(write(1, "INHERIT-END", 11) == 11);

    check(truncate(path, 80) == 0);
    check(scr_init(path) == ERR && scr_set(path) == ERR);
    check(delwin(window) == OK && unlink(path) == 0);
}

static void check_terminfo_modes(void) {
    int master_a, master_b, status;
    FILE *a = open_terminal(&master_a, 8, 24);
    FILE *b = open_terminal(&master_b, 8, 24);
    int fd_a = fileno(a), fd_b = fileno(b);
    struct termios shell, program, attrs;
    check(tcgetattr(fd_a, &shell) == 0);
    check(setupterm("vt510-test", fd_a, &status) == OK && status == 1 && stdscr == NULL);
    TERMINAL *first = cur_term;
    program = shell;
    program.c_lflag ^= ECHO;
    check(tcsetattr(fd_a, TCSANOW, &program) == 0);
    check(reset_prog_mode() == OK && tcgetattr(fd_a, &attrs) == 0 && attrs.c_lflag == shell.c_lflag);
    check(tcsetattr(fd_a, TCSANOW, &program) == 0 && def_prog_mode() == OK);
    check(reset_shell_mode() == OK && tcgetattr(fd_a, &attrs) == 0 && attrs.c_lflag == shell.c_lflag);
    shell.c_cc[VERASE] = 8;
    check(tcsetattr(fd_a, TCSANOW, &shell) == 0 && def_shell_mode() == OK);

    check(setupterm("vt510-test", fd_b, &status) == OK && status == 1);
    TERMINAL *second = cur_term;
    check(tcgetattr(fd_b, &attrs) == 0);
    attrs.c_cc[VERASE] = 127;
    check(tcsetattr(fd_b, TCSANOW, &attrs) == 0 && def_shell_mode() == OK);
    check(set_curterm(first) == second);
    check(reset_prog_mode() == OK && tcgetattr(fd_a, &attrs) == 0 && attrs.c_lflag == program.c_lflag);
    check(reset_shell_mode() == OK && tcgetattr(fd_a, &attrs) == 0 && attrs.c_cc[VERASE] == 8);
    check(set_curterm(second) == first && del_curterm(first) == OK);
    attrs.c_cc[VERASE] = 9;
    check(tcsetattr(fd_b, TCSANOW, &attrs) == 0);
    check(reset_shell_mode() == OK && tcgetattr(fd_b, &attrs) == 0 && attrs.c_cc[VERASE] == 127);
    check(tcgetattr(fd_a, &attrs) == 0 && attrs.c_cc[VERASE] == 8);
    check(del_curterm(second) == OK && cur_term == NULL);
    check(fclose(a) == 0 && close(master_a) == 0 && fclose(b) == 0 && close(master_b) == 0);

    int ends[2];
    check(pipe(ends) == 0 && setupterm("vt510-test", ends[1], &status) == OK);
    check(def_shell_mode() == ERR && reset_prog_mode() == ERR);
    check(del_curterm(cur_term) == OK && close(ends[0]) == 0 && close(ends[1]) == 0);
}

static void check_restartterm(void) {
    int input, output, status;
    FILE *a = open_terminal(&input, 8, 24);
    FILE *b = open_terminal(&output, 9, 35);
    int fd_a = fileno(a), fd_b = fileno(b);
    struct termios mode;
    check(tcgetattr(fd_b, &mode) == 0 && cfsetospeed(&mode, B19200) == 0);
    check(tcsetattr(fd_b, TCSANOW, &mode) == 0);
    check(setupterm("vt510-test", fd_a, &status) == OK && status == 1);
    TERMINAL *terminal = cur_term;
    check(restartterm("v-invalid", fd_b, &status) == ERR && status == 0 && cur_term == terminal);
    check(restartterm("vt510", fd_b, &status) == OK && status == 1 && cur_term == terminal);
    check(strcmp(termname(), "vt510") == 0 && baudrate() == 19200);
    check(tigetnum("lines") == 8 && tigetnum("cols") == 24);
    check(del_curterm(terminal) == OK);

    SCREEN *active = newterm("vt510-test", a, a);
    WINDOW *window = newwin(2, 15, 2, 1);
    check(active != NULL && window != NULL && raw() == OK && noecho() == OK);
    check(keypad(window, true) == OK && waddstr(window, "Restarted") == OK);
    check(wrefresh(window) == OK);
    check_terminal_output(input, "Restarted");
    terminal = cur_term;
    check(restartterm("term-wide", fd_b, &status) == ERR && status == 0 && cur_term == terminal);
    check(strcmp(termname(), "vt510-test") == 0 && has_il());
    check(restartterm("vt510", fd_b, &status) == OK && status == 1 && cur_term == terminal);
    check(strcmp(termname(), "vt510") == 0 && baudrate() == 19200 && !has_il());
    check(LINES == 8 && COLS == 24 && getmaxy(window) == 2 && getmaxx(window) == 15);
    check(tcgetattr(fd_a, &mode) == 0 && !(mode.c_lflag & (ICANON | ISIG)));
    check(wrefresh(window) == OK);
    check_terminal_output(output, "Restarted");
    check(write(input, "\033OA", 3) == 3 && wgetch(window) == KEY_UP);

    check(restartterm("vt510-test", fd_b, &status) == OK && start_color() == OK);
    check(init_pair(1, COLOR_GREEN, COLOR_BLACK) == OK && init_color(COLOR_GREEN, 100, 800, 200) == OK);
    check(restartterm("vt510", fd_b, &status) == ERR && status == 0);
    check(restartterm("v-region", fd_b, &status) == OK && status == 1);
    short red, green, blue;
    check(color_content(COLOR_GREEN, &red, &green, &blue) == OK && red == 100 && green == 800 && blue == 200);
    check(delwin(window) == OK && endwin() == OK);
    delscreen(active);
    check(cur_term == NULL && fclose(a) == 0 && close(input) == 0 && fclose(b) == 0 && close(output) == 0);
}

void _start(void) {
    check_multiple_screens();
    check_soft_labels();
    check(curscr == NULL);
    check_key_names();
    check(def_prog_mode() == ERR && def_shell_mode() == ERR && savetty() == ERR);
    check(reset_prog_mode() == ERR && reset_shell_mode() == ERR && resetty() == ERR);
    check(flushinp() == ERR);
    check(curs_set(1) == ERR);
    check_terminfo();
    check_terminfo_modes();
    check_restartterm();
    check_video_attributes();
    check_screen_size();
    check_filter();
    check_typeahead();
    check_positioned_byte_io();
    check_erase_echo();
    check_redraw();
    check_terminal_line_editing();
    check_terminal_character_editing();
    check_immediate_refresh();
    check_terminal_alerts();
    check_relative_cursor();
    struct termios before, during, after;
    check(tcgetattr(0, &before) == 0);
    check(setenv("TERM", "v-invalid", 1) == 0);
    check(initscr() == NULL);
    check(setenv("TERM", "term-wide", 1) == 0);
    check(initscr() == NULL);
    check(tcgetattr(0, &during) == 0 && during.c_lflag == before.c_lflag);
    check(setenv("TERM", "vt510-test", 1) == 0);
    WINDOW *main_window = initscr();
    check(main_window != NULL && main_window == stdscr && LINES == 24 && COLS == 80);
    check(strcmp(termname(), "vt510-test") == 0 && strcmp(longname(), "Curses test entry") == 0);
    int status;
    check(setupterm("vt510", 1, &status) == OK && status == 1);
    check(strcmp(termname(), "vt510") == 0 && strcmp(longname(), "Curses test entry") == 0);
    check(strcmp(tigetstr("civis"), "\033[?25l") == 0 && strcmp(tigetstr("cnorm"), "\033[?25h") == 0);
    check(tigetstr("cvvis") == NULL);
    check(del_curterm(cur_term) == OK);
    check(strcmp(termname(), "vt510-test") == 0 && has_ic() && has_il());
    check(tcgetattr(1, &during) == 0);
    struct termios slower = during;
    check(cfsetospeed(&slower, B19200) == 0 && tcsetattr(1, TCSANOW, &slower) == 0);
    check(baudrate() == 19200);
    check(tcsetattr(1, TCSANOW, &during) == 0);
    check(cbreak() == OK && noecho() == OK);
    check(tcgetattr(0, &during) == 0 && !(during.c_lflag & (ICANON | ECHO)));
    check_saved_modes(&before);
    check(move(-1, 0) == ERR);
    check(addstr("Curses on DCPU-32") == OK);
    check(wnoutrefresh(stdscr) == OK);

    WINDOW *window = newwin(2, 20, 2, 3);
    check(window != NULL);
    check(wattrset(window, A_REVERSE) == OK && waddstr(window, "Press r") == OK);
    check(wnoutrefresh(window) == OK);
    check(doupdate() == OK);

    check(wmove(window, 0, 6) == OK && waddch(window, 'q') == OK);
    check(wrefresh(window) == OK);
    check(ungetch(KEY_UP) == OK && ungetch('x') == OK);
    check(wgetch(window) == 'x' && getch() == KEY_UP);
    check(delwin(window) == OK);
    check_scrolling();
    check_wide_characters();
    check_window_erasure();
    check_background();
    check_physical_screen();
    check_cursor_options();
    check_pads();
    check_subpads();
    check_subwindows();
    check_touched_lines();
    check_window_copy();
    check_window_duplicate();
    check_window_movement();
    check_window_editing();
    check_string_insertion();
    check_window_extraction();
    check_window_cell_arrays();
    check_window_rendition();
    check_window_borders();
    check_window_colors();
    check_terminal_palette();
    check_virtual_cursor();
    check_input_modes(&before);
    check_input_flush();
    check_line_input();
    check_formatted_io();
    check_window_storage();
    check_screen_dump();
    check_screen_inheritance();
    check_meta_input();
    check(nodelay(stdscr, true) == OK);
    check(getch() == ERR);
    check(nodelay(stdscr, false) == OK);
    check(move(4, 0) == OK && addstr("READY") == OK && refresh() == OK);
    check(keypad(stdscr, true) == OK);
    check(notimeout(stdscr, true) == OK);
    wint_t input = WEOF;
    int input_type = get_wch(&input);
    check(notimeout(stdscr, false) == OK);
    if (input != 'q') {
        check(input_type == KEY_CODE_YES && input == KEY_UP);
        check(getch() == KEY_F(20));
        check(getch() == KEY_DOWN);
        check(getch() == KEY_F(63));
        const unsigned char literal[] = "\033[A\033[99~";
        for (unsigned int i = 0; i + 1 < sizeof(literal); i++) check(getch() == literal[i]);
        check(getch() == 27);
        check(move(5, 0) == OK && addstr("ESCAPE OK") == OK && refresh() == OK);
        check(getch() == 'q');
    } else check(input_type == OK);
    check(endwin() == OK && isendwin());
    check(tcgetattr(0, &after) == 0 && after.c_lflag == before.c_lflag);
    check(after.c_iflag == before.c_iflag && after.c_oflag == before.c_oflag);
    for (unsigned int i = 0; i < NCCS; i++) check(after.c_cc[i] == before.c_cc[i]);
    check(write(1, "curses ok\n", 10) == 10);
    _Exit(0);
}

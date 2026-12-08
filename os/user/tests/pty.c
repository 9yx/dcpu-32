#include <dirent.h>
#include <errno.h>
#include <fcntl.h>
#include <limits.h>
#include <poll.h>
#include <pthread.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/select.h>
#include <sys/stat.h>
#include <sys/uio.h>
#include <sys/wait.h>
#include <termios.h>
#include <time.h>
#include <unistd.h>
#include <utmpx.h>

#define CHECK(condition) do { if (!(condition)) _Exit(__LINE__); } while (0)

static void check_terminal_limits(const char *path, int fd) {
    errno = EBUSY;
    CHECK(pathconf(path, _PC_MAX_CANON) == 256 && fpathconf(fd, _PC_MAX_CANON) == 256);
    CHECK(pathconf(path, _PC_MAX_INPUT) == 1024 && fpathconf(fd, _PC_MAX_INPUT) == 1024);
    CHECK(pathconf(path, _PC_VDISABLE) == _POSIX_VDISABLE && fpathconf(fd, _PC_VDISABLE) == _POSIX_VDISABLE);
    CHECK(pathconf(path, _PC_CHOWN_RESTRICTED) == _POSIX_CHOWN_RESTRICTED);
    CHECK(fpathconf(fd, _PC_CHOWN_RESTRICTED) == _POSIX_CHOWN_RESTRICTED);
    CHECK(errno == EBUSY);
}

static volatile sig_atomic_t caught;
static void interrupt_read(int signal) { caught = signal; }

static volatile sig_atomic_t pty_interrupt, pty_quit, pty_suspend, pty_resize;
static void record_pty_signal(int number) {
    switch (number) {
    case SIGINT: pty_interrupt = 1; break;
    case SIGQUIT: pty_quit = 1; break;
    case SIGTSTP: pty_suspend = 1; break;
    case SIGWINCH: pty_resize = 1; break;
    }
}

static void *check_canonical(void *payload) {
    struct termios attrs;
    return tcgetattr(*(int *)payload, &attrs) == 0 && (attrs.c_lflag & ICANON) ? payload : NULL;
}

static void *check_slave_name(void *payload) {
    int fd = *(int *)payload;
    char name[TTY_NAME_MAX];
    return ttyname_r(fd, name, sizeof name) == 0 && strncmp(name, "/dev/pts/", 9) == 0
        ? payload : NULL;
}

static void check_pty_login(const char *path) {
    struct utmpx record = {0};
    record.ut_type = USER_PROCESS;
    record.ut_pid = getppid();
    memcpy(record.ut_id, "old", sizeof "old");
    strcpy(record.ut_line, path);
    strcpy(record.ut_user, "stale");
    setutxent();
    CHECK(pututxline(&record) != NULL);

    char name[LOGIN_NAME_MAX];
    CHECK(getlogin_r(name, sizeof name) == ENOENT);
    record.ut_pid = getsid(0);
    memcpy(record.ut_id, "pty", sizeof "pty");
    strcpy(record.ut_line, path + sizeof "/dev/" - 1);
    strcpy(record.ut_user, "operator");
    CHECK(pututxline(&record) != NULL);

    setutxent();
    struct utmpx *entry = getutxent();
    CHECK(entry && strcmp(entry->ut_user, "stale") == 0);
    name[0] = '!';
    errno = EBUSY;
    CHECK(getlogin_r(name, sizeof "operator" - 1) == ERANGE && name[0] == '!' && errno == EBUSY);
    CHECK(getlogin_r(name, sizeof "operator") == 0 && strcmp(name, "operator") == 0 && errno == EBUSY);
    char *shared = getlogin();
    CHECK(shared && strcmp(shared, "operator") == 0);
    CHECK(strcmp(entry->ut_user, "stale") == 0);
    entry = getutxent();
    CHECK(entry && strcmp(entry->ut_user, "operator") == 0);

    pid_t caller = fork();
    CHECK(caller >= 0);
    if (caller == 0) {
        int null = open("/dev/null", O_RDWR);
        CHECK(null >= 0 && dup2(null, 0) == 0 && dup2(null, 1) == 1 && dup2(null, 2) == 2);
        CHECK(close(null) == 0 && setuid(17) == 0);
        CHECK(getlogin_r(name, sizeof name) == 0 && strcmp(name, "operator") == 0);
        CHECK(setsid() == getpid() && getlogin_r(name, sizeof name) == ENXIO);
        _Exit(0);
    }
    int status;
    CHECK(waitpid(caller, &status, 0) == caller && WIFEXITED(status) && WEXITSTATUS(status) == 0);
    record.ut_type = DEAD_PROCESS;
    CHECK(pututxline(&record) != NULL);
    CHECK(getlogin_r(name, sizeof name) == ENOENT);
    endutxent();
}

static void check_background_pty(int slave, int alias) {
    struct termios original, attrs;
    CHECK(tcgetattr(slave, &original) == 0);
    attrs = original;
    attrs.c_lflag &= ~TOSTOP;
    CHECK(tcsetattr(slave, TCSANOW, &attrs) == 0);
    int ready[2], go[2];
    CHECK(pipe(ready) == 0 && pipe(go) == 0);
    pid_t job = fork();
    CHECK(job >= 0);
    if (job == 0) {
        CHECK(close(ready[0]) == 0 && close(go[1]) == 0);
        CHECK(setpgid(0, 0) == 0);
        CHECK(signal(SIGTTIN, SIG_IGN) != SIG_ERR);
        char byte;
        CHECK(read(slave, &byte, 1) == -1 && errno == EIO);
        CHECK(signal(SIGTTIN, SIG_DFL) != SIG_ERR);

        CHECK(write(alias, "w", 1) == 1);
        CHECK(tcdrain(slave) == 0);
        CHECK(write(ready[1], "s", 1) == 1 && read(go[0], &byte, 1) == 1);

        sigset_t blocked;
        CHECK(sigemptyset(&blocked) == 0 && sigaddset(&blocked, SIGTTOU) == 0);
        CHECK(sigprocmask(SIG_BLOCK, &blocked, NULL) == 0);
        CHECK(write(alias, "i", 1) == 1);
        CHECK(sigprocmask(SIG_UNBLOCK, &blocked, NULL) == 0);
        char output = 'b';
        const struct iovec write_vec = { .iov_base = &output, .iov_len = 1 };
        CHECK(writev(alias, &write_vec, 1) == 1);

        CHECK(write(ready[1], "r", 1) == 1);
        struct iovec vec = { .iov_base = &byte, .iov_len = 1 };
        CHECK(readv(slave, &vec, 1) == 1 && byte == 'f');
        _Exit(0);
    }

    CHECK(close(ready[1]) == 0 && close(go[0]) == 0);
    int status;
    CHECK(waitpid(job, &status, WUNTRACED) == job && WIFSTOPPED(status) && WSTOPSIG(status) == SIGTTOU);
    attrs.c_lflag |= TOSTOP;
    CHECK(tcsetattr(slave, TCSANOW, &attrs) == 0);
    CHECK(signal(SIGTTOU, SIG_IGN) != SIG_ERR);
    CHECK(tcsetpgrp(slave, job) == 0 && kill(job, SIGCONT) == 0);
    char ready_byte;
    CHECK(read(ready[0], &ready_byte, 1) == 1 && ready_byte == 's');
    CHECK(tcsetpgrp(slave, getpgrp()) == 0 && write(go[1], "g", 1) == 1 && close(go[1]) == 0);
    CHECK(waitpid(job, &status, WUNTRACED) == job && WIFSTOPPED(status) && WSTOPSIG(status) == SIGTTOU);
    CHECK(tcsetpgrp(slave, job) == 0 && kill(job, SIGCONT) == 0);
    CHECK(read(ready[0], &ready_byte, 1) == 1 && ready_byte == 'r' && close(ready[0]) == 0);
    const struct timespec delay = {0, 20000000};
    CHECK(nanosleep(&delay, NULL) == 0);
    CHECK(tcsetpgrp(slave, getpgrp()) == 0);
    CHECK(waitpid(job, &status, WUNTRACED) == job && WIFSTOPPED(status) && WSTOPSIG(status) == SIGTTIN);
    CHECK(tcsetpgrp(slave, job) == 0 && kill(job, SIGCONT) == 0);
    CHECK(write(alias, "d", 1) == 1);
    CHECK(waitpid(job, &status, 0) == job && WIFEXITED(status) && WEXITSTATUS(status) == 0);
    CHECK(tcsetpgrp(slave, getpgrp()) == 0);
    CHECK(tcsetattr(slave, TCSANOW, &original) == 0);
}

static void check_controlling_pty(void) {
    const char *alias_path = getenv("TTY_TEST_NODE");
    if (alias_path == NULL)
        alias_path = "/tmp/tty-alias";
    struct stat device, created;
    CHECK(stat("/dev/tty", &device) == 0);
    CHECK(mknod(alias_path, S_IFCHR | 0600, device.st_rdev) == 0);
    CHECK(stat(alias_path, &created) == 0);
    int master = posix_openpt(O_RDWR | O_NOCTTY);
    CHECK(master >= 0 && grantpt(master) == 0 && unlockpt(master) == 0);
    char path[TTY_NAME_MAX];
    CHECK(ptsname_r(master, path, sizeof path) == 0);
    int resume[2];
    CHECK(pipe(resume) == 0);
    pid_t session = fork();
    CHECK(session >= 0);
    if (session == 0) {
        CHECK(close(master) == 0 && close(resume[1]) == 0);
        CHECK(setsid() == getpid());
        int unassociated = open(path, O_RDWR | O_NOCTTY);
        CHECK(unassociated >= 0 && tcgetsid(unassociated) == -1 && errno == ENOTTY);
        CHECK(open("/dev/tty", O_RDWR) == -1 && errno == ENXIO);
        CHECK(open(alias_path, O_RDWR) == -1 && errno == ENXIO);
        int slave = openat(AT_FDCWD, path, O_RDWR);
        CHECK(slave >= 0 && tcgetsid(slave) == getsid(0));
        CHECK(close(unassociated) == 0);
        CHECK(tcgetpgrp(slave) == getpgrp());
        char name[TTY_NAME_MAX];
        CHECK(strcmp(ctermid(name), "/dev/tty") == 0);
        int alias = open("/dev/tty", O_RDWR | O_NOCTTY);
        CHECK(alias >= 0 && ttyname_r(alias, name, sizeof name) == 0 && strcmp(name, path) == 0);
        check_terminal_limits("/dev/tty", alias);
        CHECK(tcgetsid(alias) == getsid(0) && close(alias) == 0);
        alias = open(alias_path, O_RDWR | O_NOCTTY);
        CHECK(alias >= 0 && isatty(alias) && tcgetsid(alias) == getsid(0));
        check_terminal_limits(alias_path, alias);
        CHECK(ttyname_r(alias, name, sizeof name) == 0 && strcmp(name, path) == 0);
        struct stat opened;
        CHECK(fstat(alias, &opened) == 0 && S_ISCHR(opened.st_mode));
        CHECK(opened.st_dev == created.st_dev && opened.st_ino == created.st_ino &&
              opened.st_rdev == device.st_rdev);
        CHECK(tcsetpgrp(alias, getppid()) == -1 && errno == EPERM);
        CHECK(tcsetpgrp(alias, 0) == -1 && errno == EINVAL);
        check_pty_login(path);
        check_background_pty(slave, alias);
        struct termios attrs;
        CHECK(tcgetattr(alias, &attrs) == 0);
        attrs.c_lflag |= ISIG | ICANON | NOFLSH;
        CHECK(tcsetattr(slave, TCSANOW, &attrs) == 0);
        CHECK(signal(SIGWINCH, record_pty_signal) != SIG_ERR);

        int end_job[2];
        CHECK(pipe(end_job) == 0);
        pid_t job = fork();
        CHECK(job >= 0);
        if (job == 0) {
            char byte;
            CHECK(close(end_job[1]) == 0);
            CHECK(tcgetsid(alias) == getsid(0));
            CHECK(signal(SIGINT, record_pty_signal) != SIG_ERR);
            CHECK(signal(SIGQUIT, record_pty_signal) != SIG_ERR);
            CHECK(signal(SIGTSTP, record_pty_signal) != SIG_ERR);
            CHECK(read(end_job[0], &byte, 1) == 1);
            CHECK(write(alias, "t", 1) == 1);
            char line[8];
            ssize_t n;
            do {
                n = read(alias, line, sizeof line);
            } while (n == -1 && errno == EINTR);
            CHECK(n == 3 && memcmp(line, "xy\n", 3) == 0);
            CHECK(pty_interrupt && pty_quit && pty_suspend && pty_resize);
            _Exit(0);
        }
        CHECK(close(end_job[0]) == 0 && setpgid(job, job) == 0);
        CHECK(tcsetpgrp(alias, job) == 0 && tcgetpgrp(slave) == job);
        CHECK(signal(SIGTTOU, SIG_IGN) != SIG_ERR);
        CHECK(write(end_job[1], "x", 1) == 1 && close(end_job[1]) == 0);
        int status;
        CHECK(waitpid(job, &status, 0) == job && WIFEXITED(status) && WEXITSTATUS(status) == 0);
        CHECK(!pty_resize && tcsetpgrp(slave, getpgrp()) == 0);

        caught = 0;
        CHECK(signal(SIGHUP, interrupt_read) != SIG_ERR);
        CHECK(write(alias, "r", 1) == 1);
        char byte;
        CHECK(read(resume[0], &byte, 1) == 1 && byte == 'p');
        CHECK(caught == 0 && tcgetpgrp(slave) == getpgrp());
        CHECK(write(alias, "p", 1) == 1);
        ssize_t count;
        do {
            count = read(resume[0], &byte, 1);
        } while (count == -1 && errno == EINTR);
        CHECK(count == 1 && caught == SIGHUP);
        CHECK(tcgetpgrp(slave) == -1 && errno == ENOTTY);
        CHECK(open("/dev/tty", O_RDWR) == -1 && errno == ENXIO);
        CHECK(open(alias_path, O_RDWR) == -1 && errno == ENXIO);
        _Exit(0);
    }

    CHECK(close(resume[0]) == 0);
    char byte;
    const char progress[] = "wibd";
    for (unsigned index = 0; index < sizeof progress - 1; index++)
        CHECK(read(master, &byte, 1) == 1 && byte == progress[index]);
    CHECK(write(master, "f", 1) == 1);
    CHECK(read(master, &byte, 1) == 1 && byte == 't');
    const struct winsize window = { .ws_row = 57, .ws_col = 96 };
    CHECK(tcsetwinsize(master, &window) == 0);
    const char input[] = {'x', 3, 28, 26, 'y', '\n'};
    CHECK(write(master, input, sizeof input) == sizeof input);
    CHECK(read(master, &byte, 1) == 1 && byte == 'r');
    CHECK(tcgetpgrp(master) == -1 && errno == ENOTTY);
    int duplicate = dup(master);
    CHECK(duplicate >= 0 && close(master) == 0);
    CHECK(write(resume[1], "p", 1) == 1);
    CHECK(read(duplicate, &byte, 1) == 1 && byte == 'p');
    CHECK(close(duplicate) == 0);
    CHECK(write(resume[1], "x", 1) == 1 && close(resume[1]) == 0);
    int status;
    CHECK(waitpid(session, &status, 0) == session && WIFEXITED(status) && WEXITSTATUS(status) == 0);
    CHECK(unlink(alias_path) == 0);
}

static long elapsed_ms(struct timespec start, struct timespec end) {
    return (end.tv_sec - start.tv_sec) * 1000 + (end.tv_nsec - start.tv_nsec) / 1000000;
}

static void check_read_timing(int master, int slave) {
    struct termios original, attrs;
    struct timespec start, end;
    const struct timespec gap = {0, 60000000};
    const struct timespec before_first = {0, 240000000};
    char bytes[8], large[32];
    int status;
    CHECK(tcgetattr(slave, &original) == 0);
    CHECK(fcntl(slave, F_SETFL, 0) == 0);
    attrs = original;
    attrs.c_cc[VMIN] = 0;
    attrs.c_cc[VTIME] = 0;
    CHECK(tcsetattr(slave, TCSANOW, &attrs) == 0);
    CHECK(read(slave, large, sizeof large) == 0);
    CHECK(write(master, "m", 1) == 1 && read(slave, bytes, 2) == 1 && bytes[0] == 'm');

    attrs.c_cc[VMIN] = 2;
    CHECK(tcsetattr(slave, TCSANOW, &attrs) == 0);
    CHECK(write(master, "n", 1) == 1);
    struct pollfd ready = {slave, POLLIN, 0};
    CHECK(poll(&ready, 1, 0) == 0);
    CHECK(clock_gettime(CLOCK_MONOTONIC, &start) == 0);
    pid_t writer = fork();
    CHECK(writer >= 0);
    if (writer == 0) {
        CHECK(nanosleep(&gap, NULL) == 0 && write(master, "o", 1) == 1);
        CHECK(nanosleep(&gap, NULL) == 0 && write(master, "b", 1) == 1);
        _Exit(0);
    }
    CHECK(read(slave, bytes, 1) == 1 && bytes[0] == 'n');
    CHECK(clock_gettime(CLOCK_MONOTONIC, &end) == 0 && elapsed_ms(start, end) >= 60);
    struct iovec vec[] = {{bytes, 1}, {large, sizeof large}};
    CHECK(readv(slave, vec, 2) == 2 && bytes[0] == 'o' && large[0] == 'b');
    CHECK(waitpid(writer, &status, 0) == writer && WIFEXITED(status) && WEXITSTATUS(status) == 0);

    attrs.c_cc[VMIN] = 0;
    attrs.c_cc[VTIME] = 1;
    CHECK(tcsetattr(slave, TCSANOW, &attrs) == 0);
    CHECK(clock_gettime(CLOCK_MONOTONIC, &start) == 0);
    CHECK(read(slave, bytes, sizeof bytes) == 0);
    CHECK(clock_gettime(CLOCK_MONOTONIC, &end) == 0 && elapsed_ms(start, end) >= 100);
    CHECK(write(master, "t", 1) == 1 && read(slave, large, sizeof large) == 1 && large[0] == 't');

    attrs.c_cc[VMIN] = 3;
    attrs.c_cc[VTIME] = 2;
    CHECK(tcsetattr(slave, TCSANOW, &attrs) == 0);
    CHECK(clock_gettime(CLOCK_MONOTONIC, &start) == 0);
    writer = fork();
    CHECK(writer >= 0);
    if (writer == 0) {
        CHECK(nanosleep(&before_first, NULL) == 0 && write(master, "c", 1) == 1);
        CHECK(nanosleep(&gap, NULL) == 0 && write(master, "d", 1) == 1);
        _Exit(0);
    }
    CHECK(read(slave, large, sizeof large) == 2 && memcmp(large, "cd", 2) == 0);
    CHECK(clock_gettime(CLOCK_MONOTONIC, &end) == 0 && elapsed_ms(start, end) >= 500);
    CHECK(waitpid(writer, &status, 0) == writer && WIFEXITED(status) && WEXITSTATUS(status) == 0);

    CHECK(fcntl(slave, F_SETFL, O_NONBLOCK) == 0);
    CHECK(read(slave, bytes, sizeof bytes) == -1 && errno == EAGAIN);
    CHECK(write(master, "z", 1) == 1 && read(slave, large, sizeof large) == 1 && large[0] == 'z');
    CHECK(tcsetattr(slave, TCSANOW, &original) == 0);
}

static void *check_window_from_thread(void *payload) {
    struct winsize size;
    CHECK(tcgetwinsize(*(int *)payload, &size) == 0 && size.ws_row == 42 && size.ws_col == 120);
    CHECK(tcflush(-1, TCIOFLUSH) == -1 && errno == EBADF);
    int fd = open("/dev/null", O_RDONLY);
    CHECK(fd >= 0);
    CHECK(tcflow(fd, TCOOFF) == -1 && errno == ENOTTY && close(fd) == 0);
    return payload;
}

static void check_terminal_controls(int master, int slave) {
    struct winsize console, size, observed;
    CHECK(tcgetwinsize(STDIN_FILENO, &console) == 0);
    CHECK(tcgetwinsize(slave, &size) == 0);
    size.ws_row = 42;
    size.ws_col = 120;
    CHECK(tcsetwinsize(master, &size) == 0);
    CHECK(tcgetwinsize(slave, &observed) == 0 && observed.ws_row == 42 && observed.ws_col == 120);
    CHECK(tcgetwinsize(STDIN_FILENO, &observed) == 0 &&
          observed.ws_row == console.ws_row && observed.ws_col == console.ws_col);
    pthread_t thread;
    void *result;
    CHECK(pthread_create(&thread, NULL, check_window_from_thread, &slave) == 0);
    CHECK(pthread_join(thread, &result) == 0 && result == &slave);

    char data[256] = {0};
    struct pollfd read_end = {master, POLLIN, 0};
    CHECK(tcsendbreak(slave, 0) == 0 && poll(&read_end, 1, 0) == 0);
    CHECK(tcflush(slave, -1) == -1 && errno == EINVAL);
    CHECK(tcflow(slave, -1) == -1 && errno == EINVAL);

    CHECK(write(master, "in", 2) == 2 && write(slave, "out", 3) == 3);
    CHECK(tcflush(slave, TCIFLUSH) == 0);
    CHECK(read(slave, data, sizeof data) == -1 && errno == EAGAIN);
    CHECK(tcdrain(slave) == 0);
    CHECK(read(master, data, sizeof data) == 3 && memcmp(data, "out", 3) == 0);
    CHECK(write(master, "hold", 4) == 4 && write(slave, "discard", 7) == 7);
    CHECK(tcflush(master, TCIFLUSH) == 0 && poll(&read_end, 1, 0) == 0);
    CHECK(read(slave, data, sizeof data) == 4 && memcmp(data, "hold", 4) == 0);
    CHECK(write(master, "a", 1) == 1 && write(slave, "b", 1) == 1);
    CHECK(tcflush(slave, TCIOFLUSH) == 0 && poll(&read_end, 1, 0) == 0);
    CHECK(read(slave, data, sizeof data) == -1 && errno == EAGAIN);
    CHECK(write(slave, "c", 1) == 1 && tcflush(slave, TCOFLUSH) == 0);
    CHECK(poll(&read_end, 1, 0) == 0);
    CHECK(write(master, "d", 1) == 1 && tcflush(master, TCOFLUSH) == 0);
    CHECK(read(slave, data, sizeof data) == -1 && errno == EAGAIN);

    struct termios attrs;
    CHECK(tcgetattr(slave, &attrs) == 0);
    CHECK(tcflow(slave, TCOOFF) == 0);
    CHECK(write(slave, "blocked", 7) == -1 && errno == EAGAIN);
    CHECK(tcflow(slave, TCIOFF) == 0 && tcflow(slave, TCION) == 0);
    CHECK(read(master, data, sizeof data) == 2 &&
          data[0] == attrs.c_cc[VSTOP] && data[1] == attrs.c_cc[VSTART]);
    CHECK(tcflow(slave, TCOON) == 0);
    CHECK(tcflow(master, TCOOFF) == 0);
    struct pollfd write_end = {master, POLLOUT, 0};
    CHECK(poll(&write_end, 1, 0) == 0);
    CHECK(tcflow(master, TCOON) == 0 && poll(&write_end, 1, 0) == 1);

    int sync[2], status;
    const struct timespec delay = {0, 20000000};
    CHECK(fcntl(slave, F_SETFL, 0) == 0 && tcflow(slave, TCOOFF) == 0);
    CHECK(pipe(sync) == 0);
    pid_t writer = fork();
    CHECK(writer >= 0);
    if (writer == 0) {
        CHECK(close(sync[0]) == 0 && write(sync[1], "w", 1) == 1 && close(sync[1]) == 0);
        CHECK(write(slave, "w", 1) == 1);
        _Exit(0);
    }
    CHECK(close(sync[1]) == 0 && read(sync[0], data, 1) == 1 && close(sync[0]) == 0);
    CHECK(nanosleep(&delay, NULL) == 0 && waitpid(writer, &status, WNOHANG) == 0);
    CHECK(tcflow(slave, TCOON) == 0);
    CHECK(read(master, data, 1) == 1 && data[0] == 'w');
    CHECK(waitpid(writer, &status, 0) == writer && WIFEXITED(status) && WEXITSTATUS(status) == 0);
    CHECK(fcntl(slave, F_SETFL, O_NONBLOCK) == 0);

    // Priority characters bypass a suspended output path. When the peer's
    // receive queue is full, the request waits for the peer to make room.
    memset(data, 0, sizeof data);
    for (unsigned index = 0; index < 4096 / sizeof data; index++)
        CHECK(write(slave, data, sizeof data) == sizeof data);
    CHECK(pipe(sync) == 0);
    writer = fork();
    CHECK(writer >= 0);
    if (writer == 0) {
        CHECK(close(sync[0]) == 0 && write(sync[1], "w", 1) == 1 && close(sync[1]) == 0);
        CHECK(tcflow(slave, TCIOFF) == 0);
        _Exit(0);
    }
    CHECK(close(sync[1]) == 0 && read(sync[0], data, 1) == 1 && close(sync[0]) == 0);
    CHECK(nanosleep(&delay, NULL) == 0 && waitpid(writer, &status, WNOHANG) == 0);
    CHECK(read(master, data, sizeof data) == sizeof data);
    CHECK(waitpid(writer, &status, 0) == writer && WIFEXITED(status) && WEXITSTATUS(status) == 0);
    for (unsigned index = 1; index < 4096 / sizeof data; index++)
        CHECK(read(master, data, sizeof data) == sizeof data);
    CHECK(read(master, data, 1) == 1 && data[0] == attrs.c_cc[VSTOP]);
}

static void check_slave_winsize(void) {
    int master = posix_openpt(O_RDWR | O_NOCTTY);
    CHECK(master >= 0 && grantpt(master) == 0 && unlockpt(master) == 0);
    char path[TTY_NAME_MAX];
    CHECK(ptsname_r(master, path, sizeof path) == 0);

    struct winsize size = {39, 120}, current;
    CHECK(tcsetwinsize(master, &size) == 0);
    int first = open(path, O_RDWR | O_NOCTTY);
    int second = open(path, O_RDWR | O_NOCTTY);
    CHECK(first >= 0 && second >= 0 && close(first) == 0);
    CHECK(tcgetwinsize(second, &current) == 0 && current.ws_row == 39 && current.ws_col == 120);
    CHECK(close(second) == 0);

    first = open(path, O_RDWR | O_NOCTTY);
    CHECK(first >= 0 && tcgetwinsize(first, &current) == 0);
    CHECK(current.ws_row == 24 && current.ws_col == 80);
    CHECK(close(first) == 0 && close(master) == 0);
}

static void check_console_initialization(void) {
    struct winsize size = {37, 112}, current;
    struct termios attrs;
    CHECK(tcsetwinsize(STDIN_FILENO, &size) == 0);
    CHECK(tcgetattr(STDIN_FILENO, &attrs) == 0);
    attrs.c_lflag &= ~ECHO;
    CHECK(tcsetattr(STDIN_FILENO, TCSANOW, &attrs) == 0);

    int alias = dup(STDIN_FILENO), gate[2];
    CHECK(alias >= 0 && pipe(gate) == 0);
    pid_t child = fork();
    CHECK(child >= 0);
    if (child == 0) {
        char byte;
        CHECK(close(gate[1]) == 0 && close(STDIN_FILENO) == 0 &&
              close(STDOUT_FILENO) == 0 && close(STDERR_FILENO) == 0);
        CHECK(read(gate[0], &byte, 1) == 1 && close(alias) == 0);
        _Exit(0);
    }

    CHECK(close(gate[0]) == 0 && close(alias) == 0 && close(STDIN_FILENO) == 0 &&
          close(STDOUT_FILENO) == 0 && close(STDERR_FILENO) == 0);
    int fd = openat(AT_FDCWD, "/dev/tty", O_RDWR | O_TTY_INIT);
    CHECK(fd == STDIN_FILENO && tcgetwinsize(fd, &current) == 0);
    CHECK(current.ws_row == 37 && current.ws_col == 112);
    CHECK(tcgetattr(fd, &attrs) == 0 && !(attrs.c_lflag & ECHO));
    CHECK(close(fd) == 0 && write(gate[1], "x", 1) == 1 && close(gate[1]) == 0);
    int status;
    CHECK(waitpid(child, &status, 0) == child && WIFEXITED(status) && WEXITSTATUS(status) == 0);

    fd = open("/dev/null", O_RDONLY | O_TTY_INIT);
    CHECK(fd >= 0 && close(fd) == 0);
    fd = open("/dev/tty", O_RDWR | O_TTY_INIT);
    CHECK(fd == STDIN_FILENO && tcgetwinsize(fd, &current) == 0);
    CHECK(current.ws_row == 24 && current.ws_col == 80);
    CHECK(tcgetattr(fd, &attrs) == 0 && (attrs.c_lflag & ECHO));
    CHECK(dup2(fd, STDOUT_FILENO) == STDOUT_FILENO && dup2(fd, STDERR_FILENO) == STDERR_FILENO);
}

void _start(void) {
    check_terminal_limits("/dev/tty", STDIN_FILENO);
    check_slave_winsize();
    check_controlling_pty();
    CHECK(posix_openpt(O_RDONLY) == -1 && errno == EINVAL);
    int master = posix_openpt(O_RDWR | O_NOCTTY | O_CLOEXEC | O_CLOFORK);
    CHECK(master >= 0);
    check_terminal_limits("/dev/ptmx", master);
    CHECK(fcntl(master, F_GETFD) == (FD_CLOEXEC | FD_CLOFORK));
    CHECK(ptsname_r(-1, (char[TTY_NAME_MAX]){0}, TTY_NAME_MAX) == EBADF);
    CHECK(ptsname_r(master, NULL, 0) == EINVAL);
    char path[TTY_NAME_MAX];
    errno = EBUSY;
    CHECK(ptsname_r(master, path, 1) == ERANGE && errno == EBUSY);
    CHECK(ptsname_r(master, path, sizeof path) == 0);
    CHECK(strncmp(path, "/dev/pts/", 9) == 0 && strlen(path) > 9);
    char *shared_name = ptsname(master);
    CHECK(shared_name && strcmp(shared_name, path) == 0);
    char name[TTY_NAME_MAX];
    errno = EBUSY;
    CHECK(ttyname_r(master, name, sizeof "/dev/ptmx" - 1) == ERANGE && errno == EBUSY);
    CHECK(ttyname_r(master, name, sizeof "/dev/ptmx") == 0 && strcmp(name, "/dev/ptmx") == 0);
    char *terminal_name = ttyname(master);
    CHECK(terminal_name && strcmp(terminal_name, "/dev/ptmx") == 0);
    CHECK(ttyname_r(-1, name, sizeof name) == EBADF);

    DIR *dir = opendir("/dev/pts");
    CHECK(dir != NULL);
    struct dirent *entry;
    int seen = 0;
    while ((entry = readdir(dir)) != NULL) {
        if (strcmp(entry->d_name, path + 9) == 0)
            seen = 1;
    }
    CHECK(seen && closedir(dir) == 0);

    int other = open("/dev/null", O_RDWR);
    CHECK(other >= 0);
    CHECK(grantpt(other) == -1 && errno == EINVAL);
    CHECK(ttyname_r(other, name, sizeof name) == ENOTTY);
    CHECK(pathconf("/dev/null", _PC_MAX_CANON) == -1 && errno == EINVAL);
    CHECK(fpathconf(other, _PC_MAX_INPUT) == -1 && errno == EINVAL);
    CHECK(close(other) == 0);

    CHECK(open(path, O_RDWR | O_NOCTTY) == -1 && errno == EACCES);
    CHECK(setegid(23) == 0 && seteuid(17) == 0);
    CHECK(grantpt(master) == 0);
    CHECK(seteuid(getuid()) == 0 && setegid(getgid()) == 0);
    CHECK(open(path, O_RDWR | O_NOCTTY) == -1 && errno == EACCES);
    struct stat status;
    CHECK(stat(path, &status) == 0 && S_ISCHR(status.st_mode));
    CHECK(status.st_uid == getuid() && status.st_gid == getgid() && (status.st_mode & 0777) == 0600);
    CHECK(status.st_atim.tv_sec == 0 && status.st_atim.tv_nsec == 0);
    int duplicate = dup(master);
    CHECK(duplicate >= 0 && close(master) == 0);
    CHECK(unlockpt(duplicate) == 0);
    CHECK(seteuid(17) == 0);
    CHECK(open(path, O_RDWR | O_NOCTTY) == -1 && errno == EACCES);
    CHECK(seteuid(getuid()) == 0);
    int slave = open(path, O_RDWR | O_NOCTTY | O_NONBLOCK);
    CHECK(slave >= 0);
    check_terminal_limits(path, slave);
    CHECK(ttyname_r(slave, name, sizeof name) == 0 && strcmp(name, path) == 0);
    terminal_name = ttyname(slave);
    CHECK(terminal_name && strcmp(terminal_name, path) == 0);
    pthread_t name_thread;
    void *name_result;
    CHECK(pthread_create(&name_thread, NULL, check_slave_name, &slave) == 0);
    CHECK(pthread_join(name_thread, &name_result) == 0 && name_result == &slave);
    CHECK(unlockpt(slave) == -1 && errno == EINVAL);

    CHECK(seteuid(17) == 0);
    CHECK(fchmod(slave, 0622) == -1 && errno == EPERM);
    CHECK(open(path, O_WRONLY | O_NOCTTY) == -1 && errno == EACCES);
    CHECK(seteuid(getuid()) == 0 && fchmod(slave, 0622) == 0);
    CHECK(stat(path, &status) == 0 && (status.st_mode & 0777) == 0622);
    CHECK(status.st_ctim.tv_sec != 0 || status.st_ctim.tv_nsec != 0);
    CHECK(seteuid(17) == 0);
    int message = open(path, O_WRONLY | O_NOCTTY);
    CHECK(message >= 0);
    CHECK(seteuid(getuid()) == 0 && chmod(path, 0600) == 0);
    CHECK(fstat(slave, &status) == 0 && (status.st_mode & 0777) == 0600);
    CHECK(seteuid(17) == 0);
    CHECK(open(path, O_WRONLY | O_NOCTTY) == -1 && errno == EACCES);
    CHECK(write(message, "m", 1) == 1 && close(message) == 0);
    CHECK(seteuid(getuid()) == 0);
    char message_byte;
    CHECK(read(duplicate, &message_byte, 1) == 1 && message_byte == 'm');

    struct pollfd ends[] = {{duplicate, POLLIN | POLLOUT, 0}, {slave, POLLIN | POLLOUT, 0}};
    CHECK(poll(ends, 2, 0) == 2 && ends[0].revents == POLLOUT && ends[1].revents == POLLOUT);
    fd_set input;
    FD_ZERO(&input);
    FD_SET(slave, &input);
    struct timeval immediate = {0, 0};
    CHECK(select(slave + 1, &input, NULL, NULL, &immediate) == 0 && !FD_ISSET(slave, &input));

    int sync[2];
    CHECK(pipe(sync) == 0);
    pid_t reader = fork();
    CHECK(reader >= 0);
    if (reader == 0) {
        char byte;
        CHECK(close(sync[0]) == 0 && write(sync[1], "r", 1) == 1 && close(sync[1]) == 0);
        struct pollfd waiting = {slave, POLLIN, 0};
        CHECK(poll(&waiting, 1, 2000) == 1 && waiting.revents == POLLIN);
        CHECK(read(slave, &byte, 1) == 1 && byte == 'w');
        _Exit(0);
    }
    char byte;
    CHECK(close(sync[1]) == 0 && read(sync[0], &byte, 1) == 1 && close(sync[0]) == 0);
    const struct timespec delay = {0, 20000000};
    CHECK(nanosleep(&delay, NULL) == 0);
    CHECK(write(duplicate, "w", 1) == 1);
    int status_code;
    CHECK(waitpid(reader, &status_code, 0) == reader && WIFEXITED(status_code) && WEXITSTATUS(status_code) == 0);

    char bytes[8];
    CHECK(read(slave, bytes, sizeof bytes) == -1 && errno == EAGAIN);
    CHECK(write(duplicate, "in", 2) == 2);
    CHECK(stat(path, &status) == 0);
    CHECK(status.st_atim.tv_sec != 0 || status.st_atim.tv_nsec != 0);
    struct timespec activity = status.st_atim;
    CHECK(fstat(slave, &status) == 0 && status.st_atim.tv_sec == activity.tv_sec &&
          status.st_atim.tv_nsec == activity.tv_nsec);
    CHECK(read(slave, bytes, sizeof bytes) == 2 && memcmp(bytes, "in", 2) == 0);
    CHECK(write(slave, "out", 3) == 3);
    CHECK(read(duplicate, bytes, sizeof bytes) == 3 && memcmp(bytes, "out", 3) == 0);
    CHECK(stat(path, &status) == 0 && status.st_atim.tv_sec == activity.tv_sec &&
          status.st_atim.tv_nsec == activity.tv_nsec);

    char left[] = "ve", right[] = "ctor";
    struct iovec out_vec[] = {{left, 2}, {right, 4}};
    struct iovec in_vec[] = {{bytes, 3}, {bytes + 3, 5}};
    CHECK(writev(duplicate, out_vec, 2) == 6);
    CHECK(readv(slave, in_vec, 2) == 6 && memcmp(bytes, "vector", 6) == 0);

    char block[256] = {0};
    for (unsigned index = 0; index < 4096 / sizeof block; index++)
        CHECK(write(duplicate, block, sizeof block) == sizeof block);
    CHECK(poll(ends, 2, 0) == 1 && ends[0].revents == 0 && ends[1].revents == (POLLIN | POLLOUT));
    CHECK(read(slave, block, sizeof block) == sizeof block);
    CHECK(poll(ends, 2, 0) == 2 && ends[0].revents == POLLOUT);
    for (unsigned index = 1; index < 4096 / sizeof block; index++)
        CHECK(read(slave, block, sizeof block) == sizeof block);

    // A buffered read sleeps until the peer produces bytes. A short transfer
    // must return immediately even when the caller supplied a larger buffer.
    CHECK(fcntl(slave, F_SETFL, 0) == 0);
    CHECK(pipe(sync) == 0);
    reader = fork();
    CHECK(reader >= 0);
    if (reader == 0) {
        char incoming[32];
        CHECK(close(sync[0]) == 0 && write(sync[1], "r", 1) == 1 && close(sync[1]) == 0);
        CHECK(read(slave, incoming, sizeof incoming) == 5 && memcmp(incoming, "block", 5) == 0);
        _Exit(0);
    }
    CHECK(close(sync[1]) == 0 && read(sync[0], &byte, 1) == 1 && close(sync[0]) == 0);
    CHECK(nanosleep(&delay, NULL) == 0);
    CHECK(waitpid(reader, &status_code, WNOHANG) == 0);
    CHECK(write(duplicate, "block", 5) == 5);
    CHECK(waitpid(reader, &status_code, 0) == reader && WIFEXITED(status_code) && WEXITSTATUS(status_code) == 0);
    CHECK(pipe(sync) == 0);
    reader = fork();
    CHECK(reader >= 0);
    if (reader == 0) {
        struct sigaction action = {0};
        action.sa_handler = interrupt_read;
        CHECK(sigemptyset(&action.sa_mask) == 0 && sigaction(SIGUSR1, &action, NULL) == 0);
        CHECK(close(sync[0]) == 0 && write(sync[1], "s", 1) == 1 && close(sync[1]) == 0);
        char incoming[32];
        CHECK(read(slave, incoming, sizeof incoming) == -1 && errno == EINTR && caught == SIGUSR1);
        CHECK(read(slave, incoming, sizeof incoming) == 5 && memcmp(incoming, "after", 5) == 0);
        _Exit(0);
    }
    CHECK(close(sync[1]) == 0 && read(sync[0], &byte, 1) == 1 && close(sync[0]) == 0);
    CHECK(nanosleep(&delay, NULL) == 0);
    CHECK(kill(reader, SIGUSR1) == 0 && write(duplicate, "after", 5) == 5);
    CHECK(waitpid(reader, &status_code, 0) == reader && WIFEXITED(status_code) && WEXITSTATUS(status_code) == 0);
    CHECK(fcntl(slave, F_SETFL, O_NONBLOCK) == 0);

    // Check deferred buffered writes after the peer frees space.
    for (unsigned index = 0; index < 4096 / sizeof block; index++)
        CHECK(write(duplicate, block, sizeof block) == sizeof block);
    CHECK(fcntl(duplicate, F_SETFL, O_NONBLOCK) == 0);
    CHECK(write(duplicate, "too full", 8) == -1 && errno == EAGAIN);
    CHECK(fcntl(duplicate, F_SETFL, 0) == 0);
    CHECK(pipe(sync) == 0);
    pid_t writer = fork();
    CHECK(writer >= 0);
    if (writer == 0) {
        CHECK(close(sync[0]) == 0 && write(sync[1], "w", 1) == 1 && close(sync[1]) == 0);
        CHECK(write(duplicate, "buffered!", 9) == 9);
        _Exit(0);
    }
    CHECK(close(sync[1]) == 0 && read(sync[0], &byte, 1) == 1 && close(sync[0]) == 0);
    CHECK(nanosleep(&delay, NULL) == 0);
    CHECK(waitpid(writer, &status_code, WNOHANG) == 0);
    CHECK(read(slave, block, sizeof block) == sizeof block);
    CHECK(waitpid(writer, &status_code, 0) == writer && WIFEXITED(status_code) && WEXITSTATUS(status_code) == 0);
    for (unsigned index = 1; index < 4096 / sizeof block; index++)
        CHECK(read(slave, block, sizeof block) == sizeof block);
    CHECK(read(slave, bytes, sizeof bytes) == sizeof bytes && memcmp(bytes, "buffered", 8) == 0);
    CHECK(read(slave, &byte, 1) == 1 && byte == '!');

    check_read_timing(duplicate, slave);
    check_terminal_controls(duplicate, slave);

    CHECK(isatty(slave) == 1 && isatty(duplicate) == 1);
    struct termios raw, cooked, shared;
    CHECK(tcgetattr(slave, &raw) == 0 && (raw.c_lflag & ICANON) == 0);
    cooked = raw;
    cooked.c_iflag |= ICRNL | IXON;
    cooked.c_oflag |= OPOST | ONLCR;
    cooked.c_lflag |= ICANON | ECHO | ECHOE;
    CHECK(tcsetattr(slave, TCSANOW, &cooked) == 0);
    CHECK(tcgetattr(duplicate, &shared) == 0 && shared.c_lflag == cooked.c_lflag);
    pthread_t thread;
    void *result;
    CHECK(pthread_create(&thread, NULL, check_canonical, &slave) == 0);
    CHECK(pthread_join(thread, &result) == 0 && result == &slave);
    CHECK(write(duplicate, "ab", 2) == 2);
    CHECK(read(slave, bytes, sizeof bytes) == -1 && errno == EAGAIN);
    CHECK(poll(&ends[1], 1, 0) == 1 && ends[1].revents == POLLOUT);
    CHECK(read(duplicate, bytes, sizeof bytes) == 2 && memcmp(bytes, "ab", 2) == 0);
    CHECK(write(duplicate, "\177c\r", 3) == 3);
    CHECK(read(slave, bytes, sizeof bytes) == 3 && memcmp(bytes, "ac\n", 3) == 0);
    CHECK(read(duplicate, bytes, sizeof bytes) == 6 && memcmp(bytes, "\b \bc\r\n", 6) == 0);

    // Empty canonical EOF is a record. Reading it once leaves the line waiting.
    char eof = cooked.c_cc[VEOF];
    char cooked_data[32];
    CHECK(write(duplicate, &eof, 1) == 1);
    CHECK(read(slave, cooked_data, sizeof cooked_data) == 0);
    CHECK(read(slave, cooked_data, sizeof cooked_data) == -1 && errno == EAGAIN);
    CHECK(write(duplicate, "e", 1) == 1 && write(duplicate, &eof, 1) == 1);
    CHECK(read(slave, bytes, sizeof bytes) == 1 && bytes[0] == 'e');
    CHECK(read(duplicate, bytes, sizeof bytes) == 1 && bytes[0] == 'e');

    struct termios disabled = cooked;
    disabled.c_lflag = (disabled.c_lflag | ISIG) & ~(ECHO | ECHONL);
    disabled.c_cc[VEOF] = disabled.c_cc[VEOL] = _POSIX_VDISABLE;
    disabled.c_cc[VSTART] = disabled.c_cc[VSTOP] = _POSIX_VDISABLE;
    disabled.c_cc[VINTR] = disabled.c_cc[VQUIT] = disabled.c_cc[VSUSP] = _POSIX_VDISABLE;
    CHECK(tcsetattr(slave, TCSANOW, &disabled) == 0);
    CHECK(write(duplicate, "\0x\n", 3) == 3);
    CHECK(read(slave, bytes, sizeof bytes) == 3 && memcmp(bytes, "\0x\n", 3) == 0);
    CHECK(tcsetattr(slave, TCSANOW, &cooked) == 0);

    char stop = cooked.c_cc[VSTOP], start = cooked.c_cc[VSTART];
    CHECK(write(duplicate, &stop, 1) == 1);
    CHECK(write(slave, "x", 1) == -1 && errno == EAGAIN);
    CHECK(write(duplicate, "q\r", 2) == 2);
    struct pollfd echo = {duplicate, POLLIN, 0};
    CHECK(poll(&echo, 1, 0) == 0);
    CHECK(write(duplicate, &start, 1) == 1);
    CHECK(poll(&echo, 1, 0) == 1 && echo.revents == POLLIN);
    CHECK(read(duplicate, bytes, sizeof bytes) == 3 && memcmp(bytes, "q\r\n", 3) == 0);
    // The writer resumes before either completed line has been read.
    CHECK(write(slave, "x\n", 2) == 2);
    CHECK(read(duplicate, bytes, sizeof bytes) == 3 && memcmp(bytes, "x\r\n", 3) == 0);
    CHECK(write(duplicate, "second\r", 7) == 7);
    CHECK(read(slave, bytes, sizeof bytes) == 2 && memcmp(bytes, "q\n", 2) == 0);
    CHECK(read(slave, bytes, sizeof bytes) == 7 && memcmp(bytes, "second\n", 7) == 0);
    CHECK(read(duplicate, bytes, sizeof bytes) == 8 && memcmp(bytes, "second\r\n", 8) == 0);

    struct termios no_echo = cooked;
    no_echo.c_lflag &= ~ECHO;
    CHECK(tcsetattr(slave, TCSANOW, &no_echo) == 0);
    CHECK(write(duplicate, "one\rnext", 8) == 8);
    CHECK(tcsetattr(slave, TCSANOW, &raw) == 0);
    CHECK(read(slave, cooked_data, sizeof cooked_data) == 8 && memcmp(cooked_data, "one\nnext", 8) == 0);
    CHECK(read(slave, cooked_data, sizeof cooked_data) == -1 && errno == EAGAIN);

    CHECK(tcsetattr(slave, TCSANOW, &cooked) == 0);
    CHECK(write(duplicate, "line\rnext", 9) == 9);
    CHECK(tcflush(slave, TCIOFLUSH) == 0);
    CHECK(read(slave, cooked_data, sizeof cooked_data) == -1 && errno == EAGAIN);
    CHECK(poll(&echo, 1, 0) == 0);

    CHECK(write(duplicate, "lost\n", 5) == 5);
    CHECK(tcsetattr(slave, TCSAFLUSH, &raw) == 0);
    CHECK(read(slave, bytes, sizeof bytes) == -1 && errno == EAGAIN);
    CHECK(read(duplicate, bytes, sizeof bytes) == 6 && memcmp(bytes, "lost\r\n", 6) == 0);

    int others[7];
    for (unsigned i = 0; i < sizeof others / sizeof others[0]; i++) {
        others[i] = posix_openpt(O_RDWR);
        CHECK(others[i] >= 0);
    }
    CHECK(posix_openpt(O_RDWR) == -1 && errno == EAGAIN);
    for (unsigned i = 0; i < sizeof others / sizeof others[0]; i++)
        CHECK(close(others[i]) == 0);

    int read_only = open(path, O_RDONLY | O_NOCTTY | O_NONBLOCK);
    CHECK(read_only >= 0);
    CHECK(write(duplicate, "end", 3) == 3 && close(duplicate) == 0);
    CHECK(open(path, O_RDWR | O_NOCTTY) == -1 && errno == ENOENT);
    CHECK(ttyname_r(slave, name, sizeof name) == ENODEV);
    CHECK(ttyname(slave) == NULL && errno == ENODEV);
    CHECK(poll(&ends[1], 1, 0) == 1 && ends[1].revents == (POLLIN | POLLHUP | POLLERR));
    CHECK(read(slave, bytes, sizeof bytes) == 3 && memcmp(bytes, "end", 3) == 0);
    CHECK(poll(&ends[1], 1, 0) == 1 && ends[1].revents == (POLLIN | POLLHUP | POLLERR));
    struct pollfd hangup = {read_only, POLLIN | POLLOUT, 0};
    CHECK(poll(&hangup, 1, 0) == 1 && hangup.revents == (POLLIN | POLLHUP));
    CHECK(write(slave, "x", 1) == -1 && errno == EIO);
    CHECK(close(read_only) == 0);
    FD_ZERO(&input);
    FD_SET(slave, &input);
    CHECK(select(slave + 1, &input, NULL, NULL, &immediate) == 1 && FD_ISSET(slave, &input));
    CHECK(read(slave, bytes, sizeof bytes) == 0 && close(slave) == 0);

    check_console_initialization();
    CHECK(write(STDOUT_FILENO, "pty ok\n", 7) == 7);
    _Exit(0);
}

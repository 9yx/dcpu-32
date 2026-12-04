#include <errno.h>
#include <fcntl.h>
#include <pthread.h>
#include <sched.h>
#include <stdatomic.h>
#include <stdlib.h>
#include <termios.h>
#include <unistd.h>

#define LINE_TEXT_(line) #line
#define LINE_TEXT(line) LINE_TEXT_(line)
#define check(condition) do { \
    if (!(condition)) { \
        static const char message[] = "terminal attrs failed at line " LINE_TEXT(__LINE__) "\n"; \
        tcflow(STDOUT_FILENO, TCOON); \
        write(STDOUT_FILENO, message, sizeof(message) - 1); \
        _Exit(1); \
    } \
} while (0)

struct change {
    int fd;
    int action;
    const struct termios *attrs;
    atomic_int started;
    atomic_int finished;
};

static void *change_attrs(void *arg) {
    struct change *change = arg;
    atomic_store(&change->started, 1);
    int status = tcsetattr(change->fd, change->action, change->attrs);
    atomic_store(&change->finished, 1);
    return status == 0 ? arg : NULL;
}

void _start(void) {
    struct sched_param priority = { .sched_priority = 1 };
    check(sched_setscheduler(0, SCHED_FIFO, &priority) == SCHED_OTHER);
    pthread_attr_t attr;
    check(pthread_attr_init(&attr) == 0);
    check(pthread_attr_setinheritsched(&attr, PTHREAD_EXPLICIT_SCHED) == 0);
    check(pthread_attr_setschedpolicy(&attr, SCHED_FIFO) == 0);
    priority.sched_priority = 2;
    check(pthread_attr_setschedparam(&attr, &priority) == 0);

    int tty = open("/dev/tty", O_RDONLY | O_NOCTTY);
    struct termios initial, changed, observed;
    check(tty >= 0 && tcgetattr(tty, &initial) == 0);
    changed = initial;
    changed.c_lflag &= ~ECHO;

    check(tcflow(STDOUT_FILENO, TCOOFF) == 0);
    char line[2];
    check(read(STDIN_FILENO, line, sizeof(line)) == sizeof(line));
    check(line[0] == 'A' && line[1] == '\n');

    struct change drain = { .fd = tty, .action = TCSADRAIN, .attrs = &changed };
    struct change flush = { .fd = tty, .action = TCSAFLUSH, .attrs = &changed };
    pthread_t drain_thread, flush_thread;
    check(pthread_create(&drain_thread, &attr, change_attrs, &drain) == 0);
    check(atomic_load(&drain.started) && !atomic_load(&drain.finished));
    check(pthread_create(&flush_thread, &attr, change_attrs, &flush) == 0);
    check(atomic_load(&flush.started) && !atomic_load(&flush.finished));

    int ends[2];
    check(close(tty) == 0 && pipe(ends) == 0 && ends[0] == tty);
    check(tcgetattr(STDOUT_FILENO, &observed) == 0 && observed.c_lflag == initial.c_lflag);
    check(tcflow(STDOUT_FILENO, TCOON) == 0);

    void *result;
    check(pthread_join(drain_thread, &result) == 0 && result == &drain);
    check(pthread_join(flush_thread, &result) == 0 && result == &flush);
    check(tcgetattr(STDOUT_FILENO, &observed) == 0 && observed.c_lflag == changed.c_lflag);
    check(fcntl(STDIN_FILENO, F_SETFL, O_NONBLOCK) == 0);
    check(read(STDIN_FILENO, line, sizeof(line)) == -1 && errno == EAGAIN);
    check(close(ends[0]) == 0 && close(ends[1]) == 0);
    check(pthread_attr_destroy(&attr) == 0);

    static const char ok[] = "terminal-attrs ok\n";
    check(write(STDOUT_FILENO, ok, sizeof(ok) - 1) == sizeof(ok) - 1);
    _Exit(0);
}

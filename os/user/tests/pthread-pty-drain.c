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
        static const char message[] = "pty drain failed at line " LINE_TEXT(__LINE__) "\n"; \
        write(STDOUT_FILENO, message, sizeof(message) - 1); \
        _Exit(1); \
    } \
} while (0)

struct attempt {
    int fd;
    int action;
    const struct termios *attrs;
    atomic_int started;
    atomic_int done;
};

static void *wait_for_output(void *arg) {
    struct attempt *attempt = arg;
    atomic_store(&attempt->started, 1);
    int status = attempt->attrs
        ? tcsetattr(attempt->fd, attempt->action, attempt->attrs)
        : tcdrain(attempt->fd);
    atomic_store(&attempt->done, 1);
    return status == 0 ? arg : NULL;
}

static void check_drain(const pthread_attr_t *priority, const char *path, int master, int slave, int action) {
    struct termios before, after, seen;
    check(tcgetattr(slave, &before) == 0);
    before.c_lflag = ICANON | ECHO;
    check(tcsetattr(slave, TCSANOW, &before) == 0);
    after = before;
    after.c_lflag &= ~ECHO;

    check(tcflow(slave, TCOOFF) == 0);
    check(write(master, "x\n", 2) == 2);
    char bytes[8];
    check(read(master, bytes, sizeof(bytes)) == -1 && errno == EAGAIN);

    int alias = open(path, O_RDWR | O_NOCTTY | O_NONBLOCK);
    check(alias >= 0);
    struct attempt drain = { .fd = alias };
    struct attempt change = { .fd = alias, .action = action, .attrs = &after };
    pthread_t drain_thread, change_thread;
    check(pthread_create(&drain_thread, priority, wait_for_output, &drain) == 0);
    check(atomic_load(&drain.started) && !atomic_load(&drain.done));
    check(pthread_create(&change_thread, priority, wait_for_output, &change) == 0);
    check(atomic_load(&change.started) && !atomic_load(&change.done));
    check(tcgetattr(slave, &seen) == 0 && (seen.c_lflag & ECHO));

    if (action == TCSAFLUSH) {
        check(pthread_cancel(drain_thread) == 0);
        void *result;
        check(pthread_join(drain_thread, &result) == 0 && result == PTHREAD_CANCELED);
        check(!atomic_load(&drain.done) && !atomic_load(&change.done));
    }

    int ends[2];
    check(close(alias) == 0 && pipe(ends) == 0 && ends[0] == alias);
    check(tcflow(slave, TCOON) == 0);
    void *result;
    if (action == TCSADRAIN)
        check(pthread_join(drain_thread, &result) == 0 && result == &drain);
    check(pthread_join(change_thread, &result) == 0 && result == &change);
    check(tcgetattr(slave, &seen) == 0 && !(seen.c_lflag & ECHO));
    check(read(master, bytes, sizeof(bytes)) == 2 && bytes[0] == 'x' && bytes[1] == '\n');
    if (action == TCSAFLUSH)
        check(read(slave, bytes, sizeof(bytes)) == -1 && errno == EAGAIN);
    else
        check(read(slave, bytes, sizeof(bytes)) == 2 && bytes[0] == 'x' && bytes[1] == '\n');
    check(close(ends[0]) == 0 && close(ends[1]) == 0);
}

void _start(void) {
    struct sched_param priority = { .sched_priority = 1 };
    check(sched_setscheduler(0, SCHED_FIFO, &priority) == SCHED_OTHER);
    pthread_attr_t attrs;
    check(pthread_attr_init(&attrs) == 0);
    check(pthread_attr_setinheritsched(&attrs, PTHREAD_EXPLICIT_SCHED) == 0);
    check(pthread_attr_setschedpolicy(&attrs, SCHED_FIFO) == 0);
    priority.sched_priority = 2;
    check(pthread_attr_setschedparam(&attrs, &priority) == 0);

    int master = posix_openpt(O_RDWR | O_NOCTTY);
    check(master >= 0 && grantpt(master) == 0 && unlockpt(master) == 0);
    check(fcntl(master, F_SETFL, O_NONBLOCK) == 0);
    char path[32];
    check(ptsname_r(master, path, sizeof(path)) == 0);
    int slave = open(path, O_RDWR | O_NOCTTY | O_NONBLOCK);
    check(slave >= 0);
    check_drain(&attrs, path, master, slave, TCSADRAIN);
    check_drain(&attrs, path, master, slave, TCSAFLUSH);
    check(close(slave) == 0 && close(master) == 0);
    check(pthread_attr_destroy(&attrs) == 0);

    static const char ok[] = "pty-drain ok\n";
    check(write(STDOUT_FILENO, ok, sizeof(ok) - 1) == sizeof(ok) - 1);
    _Exit(0);
}

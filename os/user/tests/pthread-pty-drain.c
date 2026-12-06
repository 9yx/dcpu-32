#include <errno.h>
#include <fcntl.h>
#include <poll.h>
#include <pthread.h>
#include <sched.h>
#include <signal.h>
#include <stdatomic.h>
#include <stdlib.h>
#include <sys/wait.h>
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

static void check_background_drain(int master, int slave, int change) {
    struct termios before, after, seen;
    check(tcgetattr(slave, &before) == 0);
    before.c_lflag = ICANON | ECHO;
    check(tcsetattr(slave, TCSANOW, &before) == 0);
    after = before;
    after.c_lflag &= ~ECHO;
    check(tcflow(slave, TCOOFF) == 0 && write(master, "q\n", 2) == 2);

    int start[2], ready[2];
    check(pipe(start) == 0 && pipe(ready) == 0);
    pid_t job = fork();
    check(job >= 0);
    if (job == 0) {
        struct sched_param priority = { .sched_priority = 2 };
        check(sched_setscheduler(0, SCHED_FIFO, &priority) >= 0);
        check(signal(SIGTTOU, SIG_DFL) != SIG_ERR);
        check(close(start[1]) == 0 && close(ready[0]) == 0);
        char byte;
        check(read(start[0], &byte, 1) == 1 && write(ready[1], "r", 1) == 1);
        check(change ? tcsetattr(slave, TCSAFLUSH, &after) == 0 : tcdrain(slave) == 0);
        _Exit(0);
    }

    check(close(start[0]) == 0 && close(ready[1]) == 0);
    check(setpgid(job, job) == 0 && tcsetpgrp(slave, job) == 0);
    check(write(start[1], "g", 1) == 1 && close(start[1]) == 0);
    char bytes[8];
    check(read(ready[0], bytes, 1) == 1 && close(ready[0]) == 0);
    int status;
    check(waitpid(job, &status, WNOHANG | WUNTRACED) == 0);
    check(tcsetpgrp(slave, getpgrp()) == 0 && tcflow(slave, TCOON) == 0);
    check(waitpid(job, &status, WUNTRACED) == job && WIFSTOPPED(status) && WSTOPSIG(status) == SIGTTOU);
    check(tcgetattr(slave, &seen) == 0 && (seen.c_lflag & ECHO));
    struct pollfd input = { .fd = slave, .events = POLLIN };
    check(poll(&input, 1, 0) == 1 && (input.revents & POLLIN));

    check(tcsetpgrp(slave, job) == 0 && kill(job, SIGCONT) == 0);
    check(waitpid(job, &status, 0) == job && WIFEXITED(status) && WEXITSTATUS(status) == 0);
    check(tcsetpgrp(slave, getpgrp()) == 0);
    check(read(master, bytes, sizeof(bytes)) == 2 && bytes[0] == 'q' && bytes[1] == '\n');
    if (change) {
        check(tcgetattr(slave, &seen) == 0 && !(seen.c_lflag & ECHO));
        check(read(slave, bytes, sizeof(bytes)) == -1 && errno == EAGAIN);
    } else {
        check(read(slave, bytes, sizeof(bytes)) == 2 && bytes[0] == 'q' && bytes[1] == '\n');
    }
}

static void check_job_control(int master, const char *path) {
    pid_t session = fork();
    check(session >= 0);
    if (session == 0) {
        check(setsid() == getpid());
        int slave = open(path, O_RDWR | O_NONBLOCK);
        check(slave >= 0 && tcgetsid(slave) == getsid(0));
        check(signal(SIGTTOU, SIG_IGN) != SIG_ERR);
        check_background_drain(master, slave, 0);
        check_background_drain(master, slave, 1);
        _Exit(0);
    }
    int status;
    check(waitpid(session, &status, 0) == session && WIFEXITED(status) && WEXITSTATUS(status) == 0);
}

void _start(void) {
    struct sched_param priority = { .sched_priority = 1 };
    check(sched_setscheduler(0, SCHED_FIFO, &priority) == SCHED_OTHER);
    pthread_attr_t attrs;
    check(pthread_attr_init(&attrs) == 0);
    check(pthread_attr_setinheritsched(&attrs, PTHREAD_EXPLICIT_SCHED) == 0);
    check(pthread_attr_setschedpolicy(&attrs, SCHED_SPORADIC) == 0);
    struct sched_param sporadic = {
        .sched_priority = 9,
        .sched_ss_low_priority = 2,
        .sched_ss_repl_period = { .tv_nsec = 20000000 },
        .sched_ss_init_budget = { .tv_nsec = 2000000 },
        .sched_ss_max_repl = 4,
    };
    check(pthread_attr_setschedparam(&attrs, &sporadic) == 0);

    int master = posix_openpt(O_RDWR | O_NOCTTY);
    check(master >= 0 && grantpt(master) == 0 && unlockpt(master) == 0);
    check(fcntl(master, F_SETFL, O_NONBLOCK) == 0);
    char path[32];
    check(ptsname_r(master, path, sizeof(path)) == 0);
    int slave = open(path, O_RDWR | O_NOCTTY | O_NONBLOCK);
    check(slave >= 0);
    check_drain(&attrs, path, master, slave, TCSADRAIN);
    check_drain(&attrs, path, master, slave, TCSAFLUSH);
    check(close(slave) == 0);
    check_job_control(master, path);
    check(close(master) == 0);
    check(pthread_attr_destroy(&attrs) == 0);

    static const char ok[] = "pthread-pty-drain ok\n";
    check(write(STDOUT_FILENO, ok, sizeof(ok) - 1) == sizeof(ok) - 1);
    _Exit(0);
}

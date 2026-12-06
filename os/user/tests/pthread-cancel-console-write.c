#include <errno.h>
#include <fcntl.h>
#include <pthread.h>
#include <sched.h>
#include <stdatomic.h>
#include <stdlib.h>
#include <sys/uio.h>
#include <termios.h>
#include <unistd.h>

#define LINE_TEXT_(line) #line
#define LINE_TEXT(line) LINE_TEXT_(line)
#define check(condition) do { \
    if (!(condition)) { \
        static const char message[] = "cancel console write failed at line " LINE_TEXT(__LINE__) "\n"; \
        tcflow(1, TCOON); \
        write(1, message, sizeof(message) - 1); \
        _Exit(1); \
    } \
} while (0)

struct attempt {
    int fd;
    atomic_int started;
    atomic_int done;
    int cleaned;
};

static void cleanup(void *arg) {
    struct attempt *attempt = arg;
    attempt->cleaned++;
}

static void *write_console(void *arg) {
    struct attempt *attempt = arg;
    char prefix[] = "worker ";
    char tail[] = "output\n";
    struct iovec vectors[] = {
        { .iov_base = prefix, .iov_len = sizeof(prefix) - 1 },
        { .iov_base = tail, .iov_len = sizeof(tail) - 1 },
    };
    ssize_t count;
    pthread_cleanup_push(cleanup, attempt);
    atomic_store(&attempt->started, 1);
    count = attempt->fd == STDOUT_FILENO
        ? write(attempt->fd, "X", 1)
        : writev(attempt->fd, vectors, 2);
    atomic_store(&attempt->done, 1);
    pthread_cleanup_pop(0);
    return count == (ssize_t)(sizeof(prefix) + sizeof(tail) - 2) ? arg : NULL;
}

void _start(void) {
    struct sched_param priority = { .sched_priority = 1 };
    check(sched_setscheduler(0, SCHED_FIFO, &priority) == SCHED_OTHER);
    pthread_attr_t attr;
    check(pthread_attr_init(&attr) == 0);
    check(pthread_attr_setinheritsched(&attr, PTHREAD_EXPLICIT_SCHED) == 0);
    check(pthread_attr_setschedpolicy(&attr, SCHED_SPORADIC) == 0);
    struct sched_param sporadic = {
        .sched_priority = 9,
        .sched_ss_low_priority = 2,
        .sched_ss_repl_period = { .tv_nsec = 20000000 },
        .sched_ss_init_budget = { .tv_nsec = 2000000 },
        .sched_ss_max_repl = 4,
    };
    check(pthread_attr_setschedparam(&attr, &sporadic) == 0);

    struct attempt first = { .fd = STDOUT_FILENO };
    struct attempt second = { .fd = open("/dev/tty", O_WRONLY | O_NOCTTY) };
    check(second.fd >= 0);
    check(tcflow(1, TCOOFF) == 0);
    pthread_t canceled, survivor;
    check(pthread_create(&canceled, &attr, write_console, &first) == 0);
    check(atomic_load(&first.started) && !atomic_load(&first.done));
    check(pthread_create(&survivor, &attr, write_console, &second) == 0);
    check(atomic_load(&second.started) && !atomic_load(&second.done));
    check(pthread_cancel(canceled) == 0);
    void *result;
    check(pthread_join(canceled, &result) == 0 && result == PTHREAD_CANCELED);
    check(first.cleaned == 1 && !atomic_load(&first.done) && !atomic_load(&second.done));

    int pipe_ends[2];
    check(pipe(pipe_ends) == 0 && close(second.fd) == 0);
    check(dup2(pipe_ends[1], second.fd) == second.fd);
    check(tcflow(1, TCOON) == 0);
    check(pthread_join(survivor, &result) == 0 && result == &second);
    check(second.cleaned == 0 && atomic_load(&second.done));

    check(close(second.fd) == 0 && close(pipe_ends[1]) == 0);
    char byte;
    check(read(pipe_ends[0], &byte, 1) == 0 && close(pipe_ends[0]) == 0);
    check(pthread_attr_destroy(&attr) == 0);
    static const char ok[] = "cancel-console-write ok\n";
    check(write(1, ok, sizeof(ok) - 1) == sizeof(ok) - 1);
    _Exit(0);
}

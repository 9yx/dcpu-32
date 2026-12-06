#include <fcntl.h>
#include <pthread.h>
#include <sched.h>
#include <stdatomic.h>
#include <stdlib.h>
#include <sys/uio.h>
#include <unistd.h>

#define LINE_TEXT_(line) #line
#define LINE_TEXT(line) LINE_TEXT_(line)
#define check(condition) do { \
    if (!(condition)) { \
        static const char message[] = "cancel console read failed at line " LINE_TEXT(__LINE__) "\n"; \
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

static void *read_console(void *arg) {
    struct attempt *attempt = arg;
    char input[2];
    struct iovec vectors[] = {
        { .iov_base = &input[0], .iov_len = 1 },
        { .iov_base = &input[1], .iov_len = 1 },
    };
    ssize_t count;
    pthread_cleanup_push(cleanup, attempt);
    atomic_store(&attempt->started, 1);
    count = attempt->fd == STDIN_FILENO
        ? read(attempt->fd, input, sizeof input)
        : readv(attempt->fd, vectors, 2);
    atomic_store(&attempt->done, 1);
    pthread_cleanup_pop(0);
    return count == 2 && input[0] == 'A' && input[1] == '\n' ? arg : NULL;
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

    struct attempt first = { .fd = STDIN_FILENO };
    struct attempt second = { .fd = open("/dev/tty", O_RDONLY | O_NOCTTY) };
    check(second.fd >= 0);
    pthread_t canceled, survivor;
    check(pthread_create(&canceled, &attr, read_console, &first) == 0);
    check(atomic_load(&first.started) && !atomic_load(&first.done));
    check(pthread_create(&survivor, &attr, read_console, &second) == 0);
    check(atomic_load(&second.started) && !atomic_load(&second.done));
    check(pthread_cancel(canceled) == 0);
    void *result;
    check(pthread_join(canceled, &result) == 0 && result == PTHREAD_CANCELED);
    check(first.cleaned == 1 && !atomic_load(&first.done) && !atomic_load(&second.done));

    int pipe_ends[2];
    check(close(second.fd) == 0 && pipe(pipe_ends) == 0 && pipe_ends[0] == second.fd);
    check(write(pipe_ends[1], "P", 1) == 1);
    check(pthread_join(survivor, &result) == 0 && result == &second);
    check(second.cleaned == 0 && atomic_load(&second.done));
    char byte;
    check(read(pipe_ends[0], &byte, 1) == 1 && byte == 'P');
    check(close(pipe_ends[0]) == 0 && close(pipe_ends[1]) == 0);
    check(pthread_attr_destroy(&attr) == 0);
    static const char ok[] = "cancel-console-read ok\n";
    check(write(1, ok, sizeof(ok) - 1) == sizeof(ok) - 1);
    _Exit(0);
}

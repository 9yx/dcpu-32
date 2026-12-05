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
        static const char message[] = "cancel terminal failed at line " LINE_TEXT(__LINE__) "\n"; \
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

static void *drain(void *arg) {
    struct attempt *attempt = arg;
    int status;
    pthread_cleanup_push(cleanup, attempt);
    atomic_store(&attempt->started, 1);
    status = tcdrain(attempt->fd);
    atomic_store(&attempt->done, 1);
    pthread_cleanup_pop(0);
    return status == 0 ? arg : NULL;
}

static void *drain_with_pending_cancel(void *arg) {
    if (pthread_cancel(pthread_self()) != 0)
        return NULL;
    return drain(arg);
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

    check(tcflow(1, TCOOFF) == 0);
    char input[2];
    check(read(0, input, sizeof input) == 2 && input[0] == 'A' && input[1] == '\n');

    int tty = open("/dev/tty", O_RDONLY | O_NOCTTY);
    check(tty >= 0);
    struct attempt first = { .fd = STDOUT_FILENO }, second = { .fd = tty };
    pthread_t canceled, survivor;
    check(pthread_create(&canceled, &attr, drain, &first) == 0);
    check(atomic_load(&first.started) && !atomic_load(&first.done));
    check(pthread_create(&survivor, &attr, drain, &second) == 0);
    check(atomic_load(&second.started) && !atomic_load(&second.done));
    check(pthread_cancel(canceled) == 0);
    void *result;
    check(pthread_join(canceled, &result) == 0 && result == PTHREAD_CANCELED);
    check(first.cleaned == 1 && !atomic_load(&first.done) && !atomic_load(&second.done));

    int ends[2];
    check(close(tty) == 0 && pipe(ends) == 0 && ends[0] == tty);
    check(tcflow(1, TCOON) == 0);
    check(pthread_join(survivor, &result) == 0 && result == &second);
    check(second.cleaned == 0 && atomic_load(&second.done));
    check(close(ends[0]) == 0 && close(ends[1]) == 0);
    struct attempt pending = { .fd = STDOUT_FILENO };
    check(pthread_create(&canceled, &attr, drain_with_pending_cancel, &pending) == 0);
    check(pthread_join(canceled, &result) == 0 && result == PTHREAD_CANCELED);
    check(pending.cleaned == 1 && !atomic_load(&pending.done));

    check(pthread_attr_destroy(&attr) == 0);
    static const char ok[] = "cancel-terminal ok\n";
    check(write(1, ok, sizeof(ok) - 1) == sizeof(ok) - 1);
    _Exit(0);
}

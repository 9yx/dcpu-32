#include <errno.h>
#include <poll.h>
#include <pthread.h>
#include <sched.h>
#include <signal.h>
#include <stdlib.h>
#include <sys/select.h>
#include <unistd.h>

#define LINE_TEXT_(line) #line
#define LINE_TEXT(line) LINE_TEXT_(line)
#define check(condition) do { \
    if (!(condition)) { \
        static const char message[] = "cancel poll failed at line " LINE_TEXT(__LINE__) "\n"; \
        pthread_setcancelstate(PTHREAD_CANCEL_DISABLE, NULL); \
        write(1, message, sizeof(message) - 1); \
        _Exit(1); \
    } \
} while (0)

enum operation { EARLY, POLL, PPOLL, SELECT, PSELECT };
enum invalid_operation { POLL_COUNT, PPOLL_COUNT, SELECT_TIMEVAL, PSELECT_NFDS };
static int ready[2], target[2], survivor[2], cleaned;
static sigset_t original, temporary;

static void cleanup(void *arg) {
    (void)arg;
    sigset_t mask;
    check(pthread_sigmask(SIG_BLOCK, NULL, &mask) == 0);
    check(sigismember(&mask, SIGUSR1) == 1 && sigismember(&mask, SIGUSR2) == 0);
    ++cleaned;
}

static void *blocked_waiter(void *arg) {
    enum operation operation = *(enum operation *)arg;
    struct pollfd poller = { target[0], POLLIN, 0 };
    fd_set readers;
    FD_ZERO(&readers);
    FD_SET(target[0], &readers);
    pthread_cleanup_push(cleanup, NULL);
    check(write(ready[1], "x", 1) == 1);
    switch (operation) {
    case EARLY:
        check(pthread_cancel(pthread_self()) == 0);
        poll(NULL, 0, 0);
        break;
    case POLL:
        poll(&poller, 1, -1);
        break;
    case PPOLL:
        ppoll(&poller, 1, NULL, &temporary);
        break;
    case SELECT:
        select(target[0] + 1, &readers, NULL, NULL, NULL);
        break;
    case PSELECT:
        pselect(target[0] + 1, &readers, NULL, NULL, NULL, &temporary);
        break;
    }
    check(0);
    pthread_cleanup_pop(0);
    return NULL;
}

static void *other_waiter(void *arg) {
    enum operation operation = *(enum operation *)arg;
    check(write(ready[1], "y", 1) == 1);
    if (operation == SELECT || operation == PSELECT) {
        fd_set readers;
        FD_ZERO(&readers);
        FD_SET(survivor[0], &readers);
        check(select(survivor[0] + 1, &readers, NULL, NULL, NULL) == 1);
        check(FD_ISSET(survivor[0], &readers));
    } else {
        struct pollfd entry = { survivor[0], POLLIN, 0 };
        check(poll(&entry, 1, -1) == 1 && entry.revents == POLLIN);
    }
    check(poll(NULL, 0, 5) == 0);
    return NULL;
}

static int invalid_wait(enum invalid_operation operation) {
    struct pollfd entries[FD_SETSIZE + 1] = {0};
    struct timeval bad_interval = { .tv_sec = 0, .tv_usec = -1 };
    switch (operation) {
    case POLL_COUNT:
        return poll(entries, FD_SETSIZE + 1, 0);
    case PPOLL_COUNT:
        return ppoll(entries, FD_SETSIZE + 1, NULL, &temporary);
    case SELECT_TIMEVAL:
        return select(0, NULL, NULL, NULL, &bad_interval);
    case PSELECT_NFDS:
        return pselect(-1, NULL, NULL, NULL, NULL, &temporary);
    }
    return 0;
}

static void *pending_invalid_wait(void *arg) {
    enum invalid_operation operation = *(enum invalid_operation *)arg;
    pthread_cleanup_push(cleanup, NULL);
    check(pthread_setcancelstate(PTHREAD_CANCEL_DISABLE, NULL) == 0);
    check(pthread_cancel(pthread_self()) == 0);
    check(invalid_wait(operation) == -1 && errno == EINVAL);
    check(pthread_setcancelstate(PTHREAD_CANCEL_ENABLE, NULL) == 0);
    invalid_wait(operation);
    check(0);
    pthread_cleanup_pop(0);
    return NULL;
}

void _start(void) {
    check(pipe(ready) == 0 && pipe(target) == 0 && pipe(survivor) == 0);
    check(sigemptyset(&original) == 0 && sigaddset(&original, SIGUSR1) == 0);
    check(sigemptyset(&temporary) == 0 && sigaddset(&temporary, SIGUSR2) == 0);
    check(pthread_sigmask(SIG_SETMASK, &original, NULL) == 0);
    pthread_attr_t sporadic;
    struct sched_param params = {
        .sched_priority = 9,
        .sched_ss_low_priority = 2,
        .sched_ss_repl_period = { .tv_nsec = 20000000 },
        .sched_ss_init_budget = { .tv_nsec = 2000000 },
        .sched_ss_max_repl = 4,
    };
    check(pthread_attr_init(&sporadic) == 0);
    check(pthread_attr_setschedpolicy(&sporadic, SCHED_SPORADIC) == 0);
    check(pthread_attr_setschedparam(&sporadic, &params) == 0);
    check(pthread_attr_setinheritsched(&sporadic, PTHREAD_EXPLICIT_SCHED) == 0);
    for (enum operation operation = EARLY; operation <= PSELECT; ++operation) {
        pthread_t blocked, other;
        check(pthread_create(&other, &sporadic, other_waiter, &operation) == 0);
        check(pthread_create(&blocked, NULL, blocked_waiter, &operation) == 0);
        char byte;
        check(read(ready[0], &byte, 1) == 1 && read(ready[0], &byte, 1) == 1);
        if (operation != EARLY) {
            for (int turn = 0; turn < 4; ++turn) check(sched_yield() == 0);
            check(pthread_cancel(blocked) == 0);
        }
        void *result;
        check(pthread_join(blocked, &result) == 0 && result == PTHREAD_CANCELED);
        check(cleaned == operation + 1);
        check(write(survivor[1], "s", 1) == 1);
        check(pthread_join(other, &result) == 0 && result == NULL);
        check(read(survivor[0], &byte, 1) == 1 && byte == 's');
    }
    check(pthread_attr_destroy(&sporadic) == 0);
    for (enum invalid_operation operation = POLL_COUNT; operation <= PSELECT_NFDS; ++operation) {
        pthread_t blocked;
        void *result;
        check(pthread_create(&blocked, NULL, pending_invalid_wait, &operation) == 0);
        check(pthread_join(blocked, &result) == 0 && result == PTHREAD_CANCELED);
        check(cleaned == PSELECT + 2 + operation);
    }
    static const char ok[] = "cancel-poll ok\n";
    check(write(1, ok, sizeof(ok) - 1) == sizeof(ok) - 1);
    _Exit(0);
}

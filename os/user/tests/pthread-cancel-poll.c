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
    (void)arg;
    struct pollfd entry = { survivor[0], POLLIN, 0 };
    check(write(ready[1], "y", 1) == 1);
    check(poll(&entry, 1, -1) == 1 && entry.revents == POLLIN);
    return NULL;
}

void _start(void) {
    check(pipe(ready) == 0 && pipe(target) == 0 && pipe(survivor) == 0);
    check(sigemptyset(&original) == 0 && sigaddset(&original, SIGUSR1) == 0);
    check(sigemptyset(&temporary) == 0 && sigaddset(&temporary, SIGUSR2) == 0);
    check(pthread_sigmask(SIG_SETMASK, &original, NULL) == 0);
    for (enum operation operation = EARLY; operation <= PSELECT; ++operation) {
        pthread_t blocked, other;
        check(pthread_create(&other, NULL, other_waiter, NULL) == 0);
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
    static const char ok[] = "cancel-poll ok\n";
    check(write(1, ok, sizeof(ok) - 1) == sizeof(ok) - 1);
    _Exit(0);
}

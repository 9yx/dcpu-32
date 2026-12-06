#include <errno.h>
#include <pthread.h>
#include <sched.h>
#include <stdatomic.h>
#include <stdlib.h>
#include <sys/wait.h>
#include <unistd.h>

static pthread_key_t key;
static pthread_t target;
static int entered[2], release[2], sequence, result;
static atomic_int spinning;

static void check(int condition) {
    if (!condition) _Exit(1);
}

static void notify(int fd) { check(write(fd, "x", 1) == 1); }
static void receive(int fd) {
    char byte;
    check(read(fd, &byte, 1) == 1);
}

static void clean(void *argument) {
    int number = *(int *)argument;
    sequence = sequence * 10 + number;
    // A repeated cancellation request must not interrupt cleanup.
    check(pthread_cancel(pthread_self()) == 0);
    check(pthread_setcancelstate(PTHREAD_CANCEL_ENABLE, NULL) == 0);
    pthread_testcancel();
}

static void destroy(void *argument) {
    check(argument == &result && sequence == 21);
    sequence = 213;
}

static void *blocked_target(void *argument) {
    receive(release[0]);
    return argument;
}

static void *join_target(void *argument) {
    static int first = 1, second = 2;
    check(pthread_setspecific(key, argument) == 0);
    pthread_cleanup_push(clean, &first);
    pthread_cleanup_push(clean, &second);
    notify(entered[1]);
    pthread_join(target, NULL);
    _Exit(2);
    pthread_cleanup_pop(0);
    pthread_cleanup_pop(0);
    return NULL;
}

static void *disabled(void *argument) {
    int old;
    check(pthread_setcancelstate(PTHREAD_CANCEL_DISABLE, &old) == 0 && old == PTHREAD_CANCEL_ENABLE);
    check(pthread_cancel(pthread_self()) == 0);
    pthread_testcancel();
    check(pthread_setcancelstate(PTHREAD_CANCEL_ENABLE, &old) == 0 && old == PTHREAD_CANCEL_DISABLE);
    *(int *)argument = 1;
    pthread_testcancel();
    _Exit(3);
}

static void mark_async_cleanup(void *argument) {
    *(int *)argument = 1;
}

static void *async_spin(void *argument) {
    int old = -1;
    pthread_cleanup_push(mark_async_cleanup, argument);
    check(pthread_setcanceltype(PTHREAD_CANCEL_ASYNCHRONOUS, &old) == 0 &&
          old == PTHREAD_CANCEL_DEFERRED);
    atomic_store(&spinning, 1);
    while (atomic_load(&spinning) == 1) {}
    pthread_cleanup_pop(0);
    return NULL;
}

static void *async_enable(void *argument) {
    int old = -1;
    pthread_cleanup_push(mark_async_cleanup, argument);
    check(pthread_setcancelstate(PTHREAD_CANCEL_DISABLE, NULL) == 0);
    check(pthread_setcanceltype(PTHREAD_CANCEL_ASYNCHRONOUS, NULL) == 0);
    check(pthread_cancel(pthread_self()) == 0);
    check(pthread_setcanceltype(PTHREAD_CANCEL_DEFERRED, &old) == 0 &&
          old == PTHREAD_CANCEL_ASYNCHRONOUS);
    check(pthread_setcanceltype(PTHREAD_CANCEL_ASYNCHRONOUS, NULL) == 0);
    check(*(int *)argument == 0);
    pthread_setcancelstate(PTHREAD_CANCEL_ENABLE, NULL);
    _Exit(5);
    pthread_cleanup_pop(0);
    return NULL;
}

static void *async_switch(void *argument) {
    pthread_cleanup_push(mark_async_cleanup, argument);
    check(pthread_cancel(pthread_self()) == 0);
    pthread_setcanceltype(PTHREAD_CANCEL_ASYNCHRONOUS, NULL);
    _Exit(6);
    pthread_cleanup_pop(0);
    return NULL;
}

static void *async_read(void *argument) {
    pthread_cleanup_push(mark_async_cleanup, argument);
    check(pthread_setcanceltype(PTHREAD_CANCEL_ASYNCHRONOUS, NULL) == 0);
    notify(entered[1]);
    receive(release[0]);
    _Exit(8);
    pthread_cleanup_pop(0);
    return NULL;
}

void _start(void) {
    int old = -1;
    check(pthread_setcancelstate(-1, &old) == EINVAL && old == -1);
    check(pthread_setcanceltype(PTHREAD_CANCEL_DEFERRED, &old) == 0 && old == PTHREAD_CANCEL_DEFERRED);
    check(pthread_setcanceltype(-1, &old) == EINVAL && old == PTHREAD_CANCEL_DEFERRED);
    if (pthread_setcanceltype(PTHREAD_CANCEL_ASYNCHRONOUS, &old) != 0) {
        static const char message[] = "async cancellation type unavailable\n";
        write(2, message, sizeof(message) - 1);
        _Exit(7);
    }
    check(old == PTHREAD_CANCEL_DEFERRED);
    check(pthread_setcanceltype(PTHREAD_CANCEL_DEFERRED, &old) == 0 && old == PTHREAD_CANCEL_ASYNCHRONOUS);
    check(pthread_cancel(0) == ESRCH);
    check(pipe(entered) == 0 && pipe(release) == 0);
    check(pthread_key_create(&key, destroy) == 0);
    check(pthread_create(&target, NULL, blocked_target, &result) == 0);

    pid_t child = fork();
    check(child >= 0);
    if (!child) _Exit(pthread_cancel(target) == ESRCH ? 0 : 4);
    int status;
    check(waitpid(child, &status, 0) == child && status == 0);

    pthread_t waiter;
    check(pthread_create(&waiter, NULL, join_target, &result) == 0);
    receive(entered[0]);
    check(pthread_cancel(waiter) == 0);
    void *value = NULL;
    check(pthread_join(waiter, &value) == 0 && value == PTHREAD_CANCELED && sequence == 213);
    notify(release[1]);
    check(pthread_join(target, &value) == 0 && value == &result);

    check(pthread_create(&waiter, NULL, disabled, &result) == 0);
    check(pthread_join(waiter, &value) == 0 && value == PTHREAD_CANCELED && result == 1);
    check(pthread_key_delete(key) == 0);

    int cleaned = 0;
    check(pthread_create(&waiter, NULL, async_spin, &cleaned) == 0);
    while (atomic_load(&spinning) == 0) check(sched_yield() == 0);
    check(pthread_cancel(waiter) == 0);
    check(pthread_join(waiter, &value) == 0 && value == PTHREAD_CANCELED && cleaned == 1);
    cleaned = 0;
    check(pthread_create(&waiter, NULL, async_enable, &cleaned) == 0);
    check(pthread_join(waiter, &value) == 0 && value == PTHREAD_CANCELED && cleaned == 1);
    cleaned = 0;
    check(pthread_create(&waiter, NULL, async_switch, &cleaned) == 0);
    check(pthread_join(waiter, &value) == 0 && value == PTHREAD_CANCELED && cleaned == 1);
    cleaned = 0;
    check(pthread_create(&waiter, NULL, async_read, &cleaned) == 0);
    receive(entered[0]);
    check(sched_yield() == 0);
    check(pthread_cancel(waiter) == 0);
    check(pthread_join(waiter, &value) == 0 && value == PTHREAD_CANCELED && cleaned == 1);
    notify(release[1]);
    receive(release[0]);

    check(write(1, "cancel ok\n", sizeof("cancel ok\n") - 1) == sizeof("cancel ok\n") - 1);
    _Exit(0);
}

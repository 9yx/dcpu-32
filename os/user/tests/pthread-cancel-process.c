#include <errno.h>
#include <pthread.h>
#include <signal.h>
#include <stdlib.h>
#include <sys/wait.h>
#include <threads.h>
#include <time.h>
#include <unistd.h>

enum operation { ZERO_SLEEP, NANO_SLEEP, CLOCK_SLEEP, WAIT_PID, WAIT_INFO, READY_CHILD };
enum invalid_operation { BAD_NANOSLEEP, BAD_CLOCK_SLEEP, BAD_THRD_SLEEP, BAD_WAITPID, BAD_WAITID };
static int entered[2], release[2];
static pid_t child;

#define STRINGIFY_INNER(line) #line
#define STRINGIFY(line) STRINGIFY_INNER(line)
#define check(condition) do { \
    if (!(condition)) { \
        static const char message[] = "cancel process check failed at line " STRINGIFY(__LINE__) "\n"; \
        write(1, message, sizeof(message) - 1); \
        _Exit(1); \
    } \
} while (0)

static void notify(int fd) { check(write(fd, "x", 1) == 1); }
static void receive(int fd) {
    char byte;
    check(read(fd, &byte, 1) == 1);
}

static void *run_wait(void *argument) {
    enum operation operation = *(enum operation *)argument;
    notify(entered[1]);
    if (operation == ZERO_SLEEP || operation == READY_CHILD) {
        check(pthread_cancel(pthread_self()) == 0);
    }
    switch (operation) {
    case ZERO_SLEEP: sleep(0); break;
    case NANO_SLEEP: nanosleep(&(struct timespec){ 100, 0 }, NULL); break;
    case CLOCK_SLEEP:
        clock_nanosleep(CLOCK_REALTIME, TIMER_ABSTIME, &(struct timespec){ 10000000000LL, 0 }, NULL);
        break;
    case WAIT_PID: waitpid(child, NULL, 0); break;
    case WAIT_INFO: {
        siginfo_t info;
        waitid(P_PID, child, &info, WEXITED);
        break;
    }
    case READY_CHILD: wait(NULL); break;
    }
    check(0);
    return NULL;
}

static void cancel_wait(enum operation operation) {
    pthread_t thread;
    check(pthread_create(&thread, NULL, run_wait, &operation) == 0);
    receive(entered[0]);
    if (operation != ZERO_SLEEP && operation != READY_CHILD) check(pthread_cancel(thread) == 0);
    void *result;
    check(pthread_join(thread, &result) == 0 && result == PTHREAD_CANCELED);
}

static int rejects_invalid_wait(enum invalid_operation operation) {
    struct timespec invalid = { .tv_sec = 0, .tv_nsec = 1000000000 };
    siginfo_t info;
    switch (operation) {
    case BAD_NANOSLEEP:
        return nanosleep(&invalid, NULL) == -1 && errno == EINVAL;
    case BAD_CLOCK_SLEEP:
        return clock_nanosleep(CLOCK_REALTIME, TIMER_ABSTIME, &invalid, NULL) == EINVAL;
    case BAD_THRD_SLEEP:
        return thrd_sleep(&invalid, NULL) < 0 && errno == EINVAL;
    case BAD_WAITPID:
        return waitpid(child, NULL, WEXITED) == -1 && errno == EINVAL;
    case BAD_WAITID:
        return waitid(P_PID, child, &info, WNOHANG) == -1 && errno == EINVAL;
    }
    return 0;
}

static void *pending_invalid_wait(void *argument) {
    enum invalid_operation operation = *(enum invalid_operation *)argument;
    check(pthread_setcancelstate(PTHREAD_CANCEL_DISABLE, NULL) == 0);
    check(pthread_cancel(pthread_self()) == 0);
    check(rejects_invalid_wait(operation));
    check(pthread_setcancelstate(PTHREAD_CANCEL_ENABLE, NULL) == 0);
    rejects_invalid_wait(operation);
    pthread_setcancelstate(PTHREAD_CANCEL_DISABLE, NULL);
    check(0);
    return NULL;
}

void _start(void) {
    check(pipe(entered) == 0 && pipe(release) == 0);
    cancel_wait(ZERO_SLEEP);
    cancel_wait(NANO_SLEEP);
    cancel_wait(CLOCK_SLEEP);
    for (enum operation operation = WAIT_PID; operation <= READY_CHILD; ++operation) {
        child = fork();
        check(child >= 0);
        if (child == 0) {
            if (operation != READY_CHILD) receive(release[0]);
            _Exit(23);
        }
        if (operation == READY_CHILD) {
            siginfo_t info;
            check(waitid(P_PID, child, &info, WEXITED | WNOWAIT) == 0 && info.si_status == 23);
        }
        cancel_wait(operation);
        if (operation != READY_CHILD) notify(release[1]);
        int status;
        check(waitpid(child, &status, 0) == child && WIFEXITED(status) && WEXITSTATUS(status) == 23);
    }
    child = fork();
    check(child >= 0);
    if (child == 0) _Exit(37);
    siginfo_t info;
    check(waitid(P_PID, child, &info, WEXITED | WNOWAIT) == 0 && info.si_status == 37);
    for (enum invalid_operation operation = BAD_NANOSLEEP; operation <= BAD_WAITID; ++operation) {
        pthread_t blocked;
        void *result;
        check(pthread_create(&blocked, NULL, pending_invalid_wait, &operation) == 0);
        check(pthread_join(blocked, &result) == 0 && result == PTHREAD_CANCELED);
    }
    int status;
    check(waitpid(child, &status, 0) == child && WIFEXITED(status) && WEXITSTATUS(status) == 37);
    check(write(1, "cancel-process ok\n", sizeof("cancel-process ok\n") - 1) == sizeof("cancel-process ok\n") - 1);
    _Exit(0);
}

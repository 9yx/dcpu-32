#include <assert.h>
#include <pthread.h>
#include <signal.h>
#include <stdlib.h>
#include <sys/wait.h>
#include <time.h>
#include <unistd.h>

enum operation { EARLY_WAIT, WAIT, WAIT_INFO, TIMED_WAIT, SUSPEND, PAUSE };
static int entered[2], cleaned;
static sigset_t blocked, temporary_mask;

#define STRINGIFY_INNER(line) #line
#define STRINGIFY(line) STRINGIFY_INNER(line)
#define check(condition) do { \
    if (!(condition)) { \
        static const char message[] = "cancel signals check failed at line " STRINGIFY(__LINE__) "\n"; \
        pthread_setcancelstate(PTHREAD_CANCEL_DISABLE, NULL); \
        write(1, message, sizeof(message) - 1); \
        _Exit(1); \
    } \
} while (0)

static void cleanup(void *argument) {
    enum operation operation = *(enum operation *)argument;
    sigset_t current, pending;
    check(pthread_sigmask(SIG_BLOCK, NULL, &current) == 0);
    check(sigismember(&current, SIGUSR1) == 1 && sigismember(&current, SIGUSR2) == 0);
    if (operation == EARLY_WAIT) {
        check(sigpending(&pending) == 0 && sigismember(&pending, SIGUSR1) == 1);
    }
    ++cleaned;
}

static void *blocked_thread(void *argument) {
    enum operation operation = *(enum operation *)argument;
    pthread_cleanup_push(cleanup, argument);
    check(write(entered[1], "x", 1) == 1);
    if (operation == EARLY_WAIT) {
        check(pthread_kill(pthread_self(), SIGUSR1) == 0);
        check(pthread_cancel(pthread_self()) == 0);
    }
    siginfo_t info;
    int number;
    switch (operation) {
    case EARLY_WAIT:
    case WAIT: sigwait(&blocked, &number); break;
    case WAIT_INFO: sigwaitinfo(&blocked, &info); break;
    case TIMED_WAIT: sigtimedwait(&blocked, &info, &(struct timespec){ 100, 0 }); break;
    case SUSPEND: sigsuspend(&temporary_mask); break;
    case PAUSE: pause(); break;
    }
    check(0);
    pthread_cleanup_pop(0);
    return NULL;
}

static void check_assertion_with_pending_cancellation(void) {
    int diagnostic[2];
    check(pipe(diagnostic) == 0 && close(diagnostic[0]) == 0);
    pid_t child = fork();
    check(child >= 0);
    if (child == 0) {
        check(dup2(diagnostic[1], STDERR_FILENO) == STDERR_FILENO);
        check(close(diagnostic[1]) == 0);
        check(pthread_cancel(pthread_self()) == 0);
        assert(0 && "assertion with a closed diagnostic pipe");
        _Exit(2);
    }
    check(close(diagnostic[1]) == 0);
    int status;
    check(waitpid(child, &status, 0) == child && WIFSIGNALED(status) && WTERMSIG(status) == SIGABRT);
}

void _start(void) {
    check(pipe(entered) == 0);
    check(sigemptyset(&blocked) == 0 && sigaddset(&blocked, SIGUSR1) == 0);
    check(sigemptyset(&temporary_mask) == 0 && sigaddset(&temporary_mask, SIGUSR2) == 0);
    check(pthread_sigmask(SIG_SETMASK, &blocked, NULL) == 0);
    for (enum operation operation = EARLY_WAIT; operation <= PAUSE; ++operation) {
        pthread_t thread;
        check(pthread_create(&thread, NULL, blocked_thread, &operation) == 0);
        char byte;
        check(read(entered[0], &byte, 1) == 1);
        if (operation != EARLY_WAIT) check(pthread_cancel(thread) == 0);
        void *result;
        check(pthread_join(thread, &result) == 0 && result == PTHREAD_CANCELED);
        check(cleaned == operation + 1);
    }
    check_assertion_with_pending_cancellation();
    check(write(1, "cancel-signals ok\n", sizeof("cancel-signals ok\n") - 1) == sizeof("cancel-signals ok\n") - 1);
    _Exit(0);
}

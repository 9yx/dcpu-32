#include <errno.h>
#include <pthread.h>
#include <sched.h>
#include <stdlib.h>
#include <sys/mman.h>
#include <sys/wait.h>
#include <time.h>
#include <unistd.h>

#define LINE_TEXT_(line) #line
#define LINE_TEXT(line) LINE_TEXT_(line)
#define check(condition) do { \
    if (!(condition)) { \
        static const char message[] = "robust mutex failed at line " LINE_TEXT(__LINE__) "\n"; \
        write(1, message, sizeof(message) - 1); \
        _Exit(1); \
    } \
} while (0)

static int ready[2], release[2];
static pthread_mutex_t local;
static pthread_cond_t condition = PTHREAD_COND_INITIALIZER;

static void *abandon(void *arg) {
    pthread_mutex_t *mutex = arg;
    check(pthread_mutex_lock(mutex) == 0);
    return NULL;
}

static void *abandon_recovery(void *arg) {
    pthread_mutex_t *mutex = arg;
    check(pthread_mutex_lock(mutex) == EOWNERDEAD);
    return NULL;
}

static void *signal_then_abandon(void *arg) {
    pthread_mutex_t *mutex = arg;
    check(pthread_mutex_lock(mutex) == 0);
    check(pthread_cond_signal(&condition) == 0);
    return NULL;
}

static void *wait_for_owner(void *arg) {
    pthread_mutex_t *mutex = arg;
    check(write(ready[1], "w", 1) == 1);
    check(pthread_mutex_lock(mutex) == EOWNERDEAD);
    check(pthread_mutex_consistent(mutex) == 0);
    check(pthread_mutex_unlock(mutex) == 0);
    return NULL;
}

static void run(void *(*entry)(void *), pthread_mutex_t *mutex) {
    pthread_t thread;
    check(pthread_create(&thread, NULL, entry, mutex) == 0);
    check(pthread_join(thread, NULL) == 0);
}

static void shared_owner_dies(pthread_mutexattr_t *attr) {
    pthread_mutex_t *mutex = mmap(NULL, 4096, PROT_READ | PROT_WRITE, MAP_SHARED | MAP_ANONYMOUS, -1, 0);
    check(mutex != MAP_FAILED);
    check(pthread_mutexattr_settype(attr, PTHREAD_MUTEX_NORMAL) == 0);
    check(pthread_mutexattr_setpshared(attr, PTHREAD_PROCESS_SHARED) == 0);
    check(pthread_mutex_init(mutex, attr) == 0);
    pid_t child = fork();
    check(child >= 0);
    char byte;
    if (child == 0) {
        check(pthread_mutex_lock(mutex) == 0);
        check(write(ready[1], "r", 1) == 1);
        check(read(release[0], &byte, 1) == 1);
        _Exit(0);
    }
    check(read(ready[0], &byte, 1) == 1);
    check(pthread_mutex_trylock(mutex) == EBUSY);
    pthread_t waiter;
    check(pthread_create(&waiter, NULL, wait_for_owner, mutex) == 0);
    check(read(ready[0], &byte, 1) == 1);
    for (int turn = 0; turn < 4; ++turn) check(sched_yield() == 0);
    check(write(release[1], "q", 1) == 1);
    int status;
    check(waitpid(child, &status, 0) == child && WIFEXITED(status) && WEXITSTATUS(status) == 0);
    check(pthread_join(waiter, NULL) == 0);
    check(pthread_mutex_destroy(mutex) == 0 && munmap(mutex, 4096) == 0);
}

void _start(void) {
    check(pipe(ready) == 0 && pipe(release) == 0);
    pthread_mutexattr_t attr;
    int robust;
    check(pthread_mutexattr_init(&attr) == 0);
    check(pthread_mutexattr_getrobust(&attr, &robust) == 0 && robust == PTHREAD_MUTEX_STALLED);
    check(pthread_mutexattr_setrobust(&attr, PTHREAD_MUTEX_ROBUST) == 0);
    check(pthread_mutexattr_settype(&attr, PTHREAD_MUTEX_RECURSIVE) == 0);
    check(pthread_mutex_init(&local, &attr) == 0);
    check(pthread_mutex_consistent(&local) == EINVAL);
    run(abandon, &local);
    run(abandon_recovery, &local);
    check(pthread_mutex_trylock(&local) == EOWNERDEAD);
    check(pthread_mutex_lock(&local) == 0);
    check(pthread_mutex_unlock(&local) == 0);
    check(pthread_mutex_consistent(&local) == 0);
    check(pthread_mutex_consistent(&local) == EINVAL);
    check(pthread_mutex_unlock(&local) == 0);

    pthread_t signaler;
    check(pthread_mutex_lock(&local) == 0);
    check(pthread_create(&signaler, NULL, signal_then_abandon, &local) == 0);
    check(pthread_cond_wait(&condition, &local) == EOWNERDEAD);
    check(pthread_mutex_consistent(&local) == 0 && pthread_mutex_unlock(&local) == 0);
    check(pthread_join(signaler, NULL) == 0);

    run(abandon, &local);
    check(pthread_mutex_lock(&local) == EOWNERDEAD);
    struct timespec past = { 0, 0 };
    check(pthread_cond_timedwait(&condition, &local, &past) == ENOTRECOVERABLE);
    check(pthread_mutex_lock(&local) == ENOTRECOVERABLE);
    check(pthread_mutex_trylock(&local) == ENOTRECOVERABLE);
    check(pthread_mutex_destroy(&local) == 0);
    shared_owner_dies(&attr);
    check(pthread_mutexattr_setprotocol(&attr, PTHREAD_PRIO_INHERIT) == 0);
    shared_owner_dies(&attr);
    check(pthread_mutexattr_destroy(&attr) == 0);
    static const char ok[] = "robust ok\n";
    check(write(1, ok, sizeof(ok) - 1) == sizeof(ok) - 1);
    _Exit(0);
}

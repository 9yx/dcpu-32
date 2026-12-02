#include <errno.h>
#include <pthread.h>
#include <stdatomic.h>
#include <stdlib.h>
#include <sys/mman.h>
#include <sys/wait.h>
#include <unistd.h>

static void check(int ok) { if (!ok) _Exit(99); }

static pthread_rwlock_t lock = PTHREAD_RWLOCK_INITIALIZER;
static atomic_int ready;
static int value;

static void *writer(void *arg) {
    check(pthread_rwlock_tryrdlock(&lock) == 0 && value == 0);
    check(pthread_rwlock_unlock(&lock) == 0);
    check(pthread_rwlock_trywrlock(&lock) == EBUSY);
    atomic_store(&ready, 1);
    check(pthread_rwlock_wrlock(&lock) == 0);
    value = 42;
    check(pthread_rwlock_unlock(&lock) == 0);
    return arg;
}

static void check_threads(void) {
    struct timespec past = {0, 0};
    check(pthread_rwlock_clockrdlock(&lock, CLOCK_MONOTONIC, &past) == 0);
    check(pthread_rwlock_tryrdlock(&lock) == 0);
    check(pthread_rwlock_timedwrlock(&lock, &past) == ETIMEDOUT);
    check(pthread_rwlock_destroy(&lock) == EBUSY);
    pthread_t tid;
    check(pthread_create(&tid, 0, writer, &value) == 0);
    while (!atomic_load(&ready)) {
        const struct timespec pause = {0, 1000000};
        check(nanosleep(&pause, 0) == 0);
    }
    check(pthread_rwlock_unlock(&lock) == 0 && value == 0);
    check(pthread_rwlock_trywrlock(&lock) == EBUSY);
    check(pthread_rwlock_unlock(&lock) == 0);
    void *result;
    check(pthread_join(tid, &result) == 0 && result == &value);
    check(pthread_rwlock_rdlock(&lock) == 0 && value == 42);
    check(pthread_rwlock_unlock(&lock) == 0);
    check(pthread_rwlock_trywrlock(&lock) == 0);
    check(pthread_rwlock_tryrdlock(&lock) == EBUSY);
    check(pthread_rwlock_timedrdlock(&lock, &past) == ETIMEDOUT);
    check(pthread_rwlock_clockrdlock(&lock, CLOCK_MONOTONIC, &past) == ETIMEDOUT);
    check(pthread_rwlock_unlock(&lock) == 0);
    check(pthread_rwlock_clockwrlock(&lock, CLOCK_MONOTONIC, &past) == 0);
    check(pthread_rwlock_unlock(&lock) == 0);
    check(pthread_rwlock_destroy(&lock) == 0);
}

struct shared { pthread_rwlock_t lock; int payload; };

static void check_processes(void) {
    size_t page = sysconf(_SC_PAGESIZE);
    struct shared *s = mmap(0, page, PROT_READ | PROT_WRITE, MAP_SHARED | MAP_ANONYMOUS, -1, 0);
    check(s != MAP_FAILED);
    pthread_rwlockattr_t attr;
    int mode;
    check(pthread_rwlockattr_init(&attr) == 0);
    check(pthread_rwlockattr_getpshared(&attr, &mode) == 0 && mode == PTHREAD_PROCESS_PRIVATE);
    check(pthread_rwlockattr_setpshared(&attr, -1) == EINVAL);
    check(pthread_rwlockattr_setpshared(&attr, PTHREAD_PROCESS_SHARED) == 0);
    check(pthread_rwlockattr_getpshared(&attr, &mode) == 0 && mode == PTHREAD_PROCESS_SHARED);
    check(pthread_rwlock_init(&s->lock, &attr) == 0);
    check(pthread_rwlockattr_destroy(&attr) == 0);
    check(pthread_rwlock_wrlock(&s->lock) == 0);
    int notification[2];
    check(pipe(notification) == 0);
    pid_t pid = fork();
    check(pid >= 0);
    if (!pid) {
        struct timespec past = {0, 0};
        check(pthread_rwlock_clockrdlock(&s->lock, CLOCK_MONOTONIC, &past) == ETIMEDOUT);
        check(write(notification[1], "r", 1) == 1);
        check(pthread_rwlock_rdlock(&s->lock) == 0 && s->payload == 99);
        check(pthread_rwlock_unlock(&s->lock) == 0);
        _Exit(0);
    }
    char ready;
    check(read(notification[0], &ready, 1) == 1 && ready == 'r');
    s->payload = 99;
    check(pthread_rwlock_unlock(&s->lock) == 0);
    int status;
    check(waitpid(pid, &status, 0) == pid && status == 0);
    check(pthread_rwlock_destroy(&s->lock) == 0);
    check(close(notification[0]) == 0 && close(notification[1]) == 0);
    check(munmap(s, page) == 0);
}

void _start(void) {
    check(sysconf(_SC_READER_WRITER_LOCKS) == _POSIX_READER_WRITER_LOCKS);
    check_threads();
    check_processes();
    write(1, "rwlock ok\n", 10);
    _Exit(0);
}

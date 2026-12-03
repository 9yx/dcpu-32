#include <errno.h>
#include <fcntl.h>
#include <pthread.h>
#include <stdlib.h>
#include <stdatomic.h>
#include <sys/mman.h>
#include <sys/wait.h>
#include <unistd.h>

static void check(int ok) { if (!ok) _Exit(99); }

struct shared {
    pthread_mutex_t lock;
    int payload;
};

static atomic_int ran;

static void *competitor(void *arg) {
    atomic_store(&ran, 1);
    return arg;
}

static void check_shared_mutex(pthread_mutexattr_t *attr, int inherit) {
    int fd = shm_open("/mutex-protocol", O_CREAT | O_EXCL | O_RDWR, 0600);
    check(fd >= 0);
    check(ftruncate(fd, sizeof(struct shared)) == 0);
    struct shared *parent = mmap(0, sizeof(*parent), PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0);
    struct shared *child = mmap(0, sizeof(*child), PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0);
    check(parent != MAP_FAILED && child != MAP_FAILED && parent != child);
    check(shm_unlink("/mutex-protocol") == 0 && close(fd) == 0);
    check(pthread_mutexattr_setpshared(attr, PTHREAD_PROCESS_SHARED) == 0);
    check(pthread_mutex_init(&parent->lock, attr) == 0);

    int policy, locked_policy;
    struct sched_param initial, locked;
    check(pthread_getschedparam(pthread_self(), &policy, &initial) == 0);
    check(pthread_mutex_lock(&parent->lock) == 0);
    check(pthread_getschedparam(pthread_self(), &locked_policy, &locked) == 0);
    check(policy == locked_policy && initial.sched_priority == locked.sched_priority);

    int notify[2], allow[2];
    check(pipe(notify) == 0 && pipe(allow) == 0);
    pid_t pid = fork();
    check(pid >= 0);
    if (pid == 0) {
        char start;
        check(read(allow[0], &start, 1) == 1);
        check(munmap(parent, sizeof(*parent)) == 0);
        if (inherit) {
            struct sched_param high = {20};
            check(sched_setscheduler(0, SCHED_FIFO, &high) == SCHED_OTHER);
        }
        check(pthread_mutex_trylock(&child->lock) == EBUSY);
        check(write(notify[1], "r", 1) == 1);
        check(pthread_mutex_lock(&child->lock) == 0 && child->payload == 42);
        check(pthread_mutex_unlock(&child->lock) == 0);
        _Exit(0);
    }

    char ready;
    check(munmap(child, sizeof(*child)) == 0);
    check(write(allow[1], "s", 1) == 1);
    check(close(allow[0]) == 0 && close(allow[1]) == 0);
    check(close(notify[1]) == 0);
    check(read(notify[0], &ready, 1) == 1 && ready == 'r');
    pthread_t medium;
    if (inherit) {
        pthread_attr_t thread_attr;
        struct sched_param param = {10};
        check(pthread_attr_init(&thread_attr) == 0);
        check(pthread_attr_setinheritsched(&thread_attr, PTHREAD_EXPLICIT_SCHED) == 0);
        check(pthread_attr_setschedpolicy(&thread_attr, SCHED_FIFO) == 0);
        check(pthread_attr_setschedparam(&thread_attr, &param) == 0);
        atomic_store(&ran, 0);
        check(pthread_create(&medium, &thread_attr, competitor, 0) == 0);
        check(pthread_attr_destroy(&thread_attr) == 0);
        check(!atomic_load(&ran));
    }
    parent->payload = 42;
    check(pthread_mutex_unlock(&parent->lock) == 0);
    if (inherit) {
        check(pthread_join(medium, 0) == 0 && atomic_load(&ran));
    }
    int status;
    check(waitpid(pid, &status, 0) == pid && status == 0);
    check(close(notify[0]) == 0 && pthread_mutex_destroy(&parent->lock) == 0);
    check(munmap(parent, sizeof(*parent)) == 0);
}

static void *abandon_ceiling_mutex(void *arg) {
    check(pthread_mutex_lock(arg) == 0);
    return 0;
}

static void check_ceiling_mutex(void) {
    pthread_mutexattr_t attr;
    pthread_mutex_t mutex;
    int ceiling, old;
    check(pthread_mutexattr_init(&attr) == 0);
    check(pthread_mutexattr_getprioceiling(&attr, &ceiling) == 0);
    check(ceiling == sched_get_priority_min(SCHED_FIFO));
    check(pthread_mutexattr_setprioceiling(&attr, 0) == EINVAL);
    check(pthread_mutexattr_setprioceiling(&attr, 20) == 0);
    check(pthread_mutexattr_settype(&attr, PTHREAD_MUTEX_RECURSIVE) == 0);
    check(pthread_mutexattr_setprotocol(&attr, PTHREAD_PRIO_PROTECT) == 0);
    check(pthread_mutex_init(&mutex, &attr) == 0);
    check(pthread_mutex_getprioceiling(&mutex, &ceiling) == 0 && ceiling == 20);
    check(pthread_mutex_lock(&mutex) == 0);
    check(pthread_mutex_trylock(&mutex) == 0);
    check(pthread_mutex_setprioceiling(&mutex, 15, &old) == 0 && old == 20);
    check(pthread_mutex_unlock(&mutex) == 0);
    check(pthread_mutex_getprioceiling(&mutex, &ceiling) == 0 && ceiling == 15);

    pthread_attr_t thread_attr;
    struct sched_param medium_priority = {10};
    pthread_t medium;
    check(pthread_attr_init(&thread_attr) == 0);
    check(pthread_attr_setinheritsched(&thread_attr, PTHREAD_EXPLICIT_SCHED) == 0);
    check(pthread_attr_setschedpolicy(&thread_attr, SCHED_FIFO) == 0);
    check(pthread_attr_setschedparam(&thread_attr, &medium_priority) == 0);
    atomic_store(&ran, 0);
    check(pthread_create(&medium, &thread_attr, competitor, 0) == 0);
    check(pthread_attr_destroy(&thread_attr) == 0 && !atomic_load(&ran));

    pthread_cond_t cond = PTHREAD_COND_INITIALIZER;
    struct timespec past = {0, 0};
    check(pthread_cond_timedwait(&cond, &mutex, &past) == ETIMEDOUT);
    check(atomic_load(&ran));
    check(pthread_mutex_unlock(&mutex) == 0);
    check(pthread_join(medium, 0) == 0);
    check(pthread_cond_destroy(&cond) == 0);

    struct sched_param high = {17};
    check(sched_setscheduler(0, SCHED_FIFO, &high) == SCHED_OTHER);
    check(pthread_mutex_trylock(&mutex) == EINVAL);
    high.sched_priority = 0;
    check(sched_setscheduler(0, SCHED_OTHER, &high) == SCHED_FIFO);
    pid_t child = fork();
    check(child >= 0);
    if (!child) {
        check(setuid(2000) == 0);
        check(pthread_mutex_trylock(&mutex) == EPERM);
        _Exit(0);
    }
    int status;
    check(waitpid(child, &status, 0) == child && status == 0);
    check(pthread_mutex_destroy(&mutex) == 0);

    check(pthread_mutexattr_setrobust(&attr, PTHREAD_MUTEX_ROBUST) == 0);
    check(pthread_mutex_init(&mutex, &attr) == 0);
    pthread_t owner;
    check(pthread_create(&owner, 0, abandon_ceiling_mutex, &mutex) == 0);
    check(pthread_join(owner, 0) == 0);
    old = -1;
    check(pthread_mutex_setprioceiling(&mutex, 15, &old) == EOWNERDEAD && old == -1);
    check(pthread_mutex_getprioceiling(&mutex, &ceiling) == 0 && ceiling == 20);
    check(pthread_mutex_consistent(&mutex) == 0);
    check(pthread_mutex_unlock(&mutex) == 0);
    check(pthread_mutex_destroy(&mutex) == 0);

    check_shared_mutex(&attr, 0);
    check(pthread_mutexattr_destroy(&attr) == 0);
}

void _start(void) {
    pthread_mutexattr_t attr;
    int protocol = -1;
    check(pthread_mutexattr_init(&attr) == 0);
    errno = EBUSY;
    check(pthread_mutexattr_getprotocol(&attr, &protocol) == 0 && protocol == PTHREAD_PRIO_NONE);
    check(pthread_mutexattr_setprotocol(&attr, PTHREAD_PRIO_NONE) == 0);
    check(pthread_mutexattr_setprotocol(&attr, PTHREAD_PRIO_INHERIT) == 0);
    check(pthread_mutexattr_setprotocol(&attr, 42) == EINVAL);
    check(pthread_mutexattr_setprotocol(&attr, -1) == EINVAL);
    check(pthread_mutexattr_getprotocol(&attr, &protocol) == 0 && protocol == PTHREAD_PRIO_INHERIT);
    check(sysconf(_SC_THREAD_ROBUST_PRIO_INHERIT) == _POSIX_THREAD_ROBUST_PRIO_INHERIT);
    check(sysconf(_SC_THREAD_PRIO_INHERIT) == _POSIX_THREAD_PRIO_INHERIT);
    check(sysconf(_SC_THREAD_PRIO_PROTECT) == _POSIX_THREAD_PRIO_PROTECT);
    check(sysconf(_SC_THREAD_ROBUST_PRIO_PROTECT) == _POSIX_THREAD_ROBUST_PRIO_PROTECT);
    check(errno == EBUSY);

    check_shared_mutex(&attr, 1);
    check(pthread_mutexattr_setrobust(&attr, PTHREAD_MUTEX_ROBUST) == 0);
    check_shared_mutex(&attr, 1);
    check(pthread_mutexattr_setprotocol(&attr, PTHREAD_PRIO_NONE) == 0);
    check_shared_mutex(&attr, 0);
    check(pthread_mutexattr_destroy(&attr) == 0);
    check_ceiling_mutex();
    static const char message[] = "mutex-protocol ok\n";
    check(write(1, message, sizeof(message) - 1) == sizeof(message) - 1);
    _Exit(0);
}

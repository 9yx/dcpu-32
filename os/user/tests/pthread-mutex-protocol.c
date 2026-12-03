#include <errno.h>
#include <fcntl.h>
#include <pthread.h>
#include <stdlib.h>
#include <sys/mman.h>
#include <sys/wait.h>
#include <unistd.h>

static void check(int ok) { if (!ok) _Exit(99); }

struct shared {
    pthread_mutex_t lock;
    int payload;
};

static void check_shared_mutex(pthread_mutexattr_t *attr) {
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

    int notify[2];
    check(pipe(notify) == 0);
    pid_t pid = fork();
    check(pid >= 0);
    if (pid == 0) {
        check(pthread_mutex_trylock(&child->lock) == EBUSY);
        check(write(notify[1], "r", 1) == 1);
        check(pthread_mutex_lock(&child->lock) == 0 && child->payload == 42);
        check(pthread_mutex_unlock(&child->lock) == 0);
        _Exit(0);
    }

    char ready;
    check(close(notify[1]) == 0);
    check(read(notify[0], &ready, 1) == 1 && ready == 'r');
    parent->payload = 42;
    check(pthread_mutex_unlock(&parent->lock) == 0);
    int status;
    check(waitpid(pid, &status, 0) == pid && status == 0);
    check(close(notify[0]) == 0 && pthread_mutex_destroy(&parent->lock) == 0);
    check(munmap(child, sizeof(*child)) == 0 && munmap(parent, sizeof(*parent)) == 0);
}

void _start(void) {
    pthread_mutexattr_t attr;
    int protocol = -1;
    check(pthread_mutexattr_init(&attr) == 0);
    errno = EBUSY;
    check(pthread_mutexattr_getprotocol(&attr, &protocol) == 0 && protocol == PTHREAD_PRIO_NONE);
    check(pthread_mutexattr_setprotocol(&attr, PTHREAD_PRIO_NONE) == 0);
    check(pthread_mutexattr_setprotocol(&attr, PTHREAD_PRIO_INHERIT) == ENOTSUP);
    check(pthread_mutexattr_setprotocol(&attr, PTHREAD_PRIO_PROTECT) == ENOTSUP);
    check(pthread_mutexattr_setprotocol(&attr, -1) == EINVAL);
    check(pthread_mutexattr_getprotocol(&attr, &protocol) == 0 && protocol == PTHREAD_PRIO_NONE);
    check(sysconf(_SC_THREAD_PRIO_INHERIT) == _POSIX_THREAD_PRIO_INHERIT);
    check(sysconf(_SC_THREAD_PRIO_PROTECT) == _POSIX_THREAD_PRIO_PROTECT);
    check(errno == EBUSY);

    check_shared_mutex(&attr);
    check(pthread_mutexattr_destroy(&attr) == 0);
    static const char message[] = "mutex-protocol ok\n";
    check(write(1, message, sizeof(message) - 1) == sizeof(message) - 1);
    _Exit(0);
}

#include <errno.h>
#include <pthread.h>
#include <sched.h>
#include <stdlib.h>
#include <sys/mman.h>
#include <sys/wait.h>
#include <unistd.h>

struct counter { pthread_spinlock_t lock; int total; };
static struct counter local;
static void check(int ok) { if (!ok) _Exit(99); }
static void *increment(void *arg) {
    struct counter *c = arg;
    for (int i = 0; i < 32; ++i) {
        check(pthread_spin_lock(&c->lock) == 0);
        int before = c->total;
        sched_yield();
        c->total = before + 1;
        check(pthread_spin_unlock(&c->lock) == 0);
    }
    return arg;
}
static void *busy(void *arg) {
    check(pthread_spin_trylock(&local.lock) == EBUSY);
    return arg;
}
void _start(void) {
    pthread_t workers[3];
    check(sysconf(_SC_SPIN_LOCKS) == _POSIX_SPIN_LOCKS);
    check(pthread_spin_init(&local.lock, 42) == EINVAL);
    check(pthread_spin_init(&local.lock, PTHREAD_PROCESS_PRIVATE) == 0);
    check(pthread_spin_trylock(&local.lock) == 0);
    check(pthread_create(workers, 0, busy, 0) == 0 && pthread_join(workers[0], 0) == 0);
    check(pthread_spin_unlock(&local.lock) == 0);
    for (int i = 0; i < 3; ++i) check(pthread_create(&workers[i], 0, increment, &local) == 0);
    for (int i = 0; i < 3; ++i) check(pthread_join(workers[i], 0) == 0);
    check(local.total == 96 && pthread_spin_destroy(&local.lock) == 0);
    struct counter *c = mmap(0, 4096, PROT_READ | PROT_WRITE, MAP_SHARED | MAP_ANONYMOUS, -1, 0);
    check(c != MAP_FAILED && pthread_spin_init(&c->lock, PTHREAD_PROCESS_SHARED) == 0);
    pid_t pid = fork();
    check(pid >= 0);
    increment(c);
    if (!pid) _Exit(0);
    int status;
    check(waitpid(pid, &status, 0) == pid && status == 0 && c->total == 64);
    check(pthread_spin_destroy(&c->lock) == 0 && munmap(c, 4096) == 0);
    write(1, "spin ok\n", 8);
    _Exit(0);
}

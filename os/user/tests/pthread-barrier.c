#include <errno.h>
#include <pthread.h>
#include <sched.h>
#include <stdlib.h>
#include <sys/mman.h>
#include <sys/wait.h>
#include <unistd.h>

static void check(int ok) { if (!ok) _Exit(99); }
enum { rounds = 24, parties = 3 };
static pthread_barrier_t gate;
static int progress[parties], serial[rounds];

static void *runner(void *arg) {
    int id = *(int *)arg;
    for (int i = 0; i < rounds; ++i) {
        progress[id] = i + 1;
        if (id == i % parties) sched_yield();
        int rc = pthread_barrier_wait(&gate);
        check(rc == 0 || rc == PTHREAD_BARRIER_SERIAL_THREAD);
        if (rc == PTHREAD_BARRIER_SERIAL_THREAD) ++serial[i];
        for (int j = 0; j < parties; ++j) check(progress[j] == i + 1);
        rc = pthread_barrier_wait(&gate);
        check(rc == 0 || rc == PTHREAD_BARRIER_SERIAL_THREAD);
    }
    return arg;
}

void _start(void) {
    check(sysconf(_SC_BARRIERS) == _POSIX_BARRIERS);
    check(pthread_barrier_init(&gate, 0, 0) == EINVAL);
    check(pthread_barrier_init(&gate, 0, 1) == 0);
    check(pthread_barrier_wait(&gate) == PTHREAD_BARRIER_SERIAL_THREAD);
    check(pthread_barrier_destroy(&gate) == 0);
    int ids[] = {0, 1, 2};
    pthread_t workers[parties];
    check(pthread_barrier_init(&gate, 0, parties) == 0);
    for (int i = 0; i < parties; ++i)
        check(pthread_create(&workers[i], 0, runner, &ids[i]) == 0);
    for (int i = 0; i < parties; ++i) check(pthread_join(workers[i], 0) == 0);
    for (int i = 0; i < rounds; ++i) check(serial[i] == 1);
    check(pthread_barrier_destroy(&gate) == 0);

    pthread_barrierattr_t attr;
    int mode;
    check(pthread_barrierattr_init(&attr) == 0);
    check(pthread_barrierattr_getpshared(&attr, &mode) == 0 && mode == PTHREAD_PROCESS_PRIVATE);
    check(pthread_barrierattr_setpshared(&attr, 99) == EINVAL);
    check(pthread_barrierattr_setpshared(&attr, PTHREAD_PROCESS_SHARED) == 0);
    struct shared { pthread_barrier_t barrier; int value, child_serial; };
    struct shared *s = mmap(0, 4096, PROT_READ | PROT_WRITE, MAP_SHARED | MAP_ANONYMOUS, -1, 0);
    check(s != MAP_FAILED && pthread_barrier_init(&s->barrier, &attr, 2) == 0);
    check(pthread_barrierattr_destroy(&attr) == 0);
    pid_t pid = fork();
    check(pid >= 0);
    if (!pid) {
        s->value = 42;
        int rc = pthread_barrier_wait(&s->barrier);
        check(rc == 0 || rc == PTHREAD_BARRIER_SERIAL_THREAD);
        s->child_serial = rc == PTHREAD_BARRIER_SERIAL_THREAD;
        _Exit(0);
    }
    int rc = pthread_barrier_wait(&s->barrier);
    check((rc == 0 || rc == PTHREAD_BARRIER_SERIAL_THREAD) && s->value == 42);
    int status;
    check(waitpid(pid, &status, 0) == pid && status == 0);
    check((rc == PTHREAD_BARRIER_SERIAL_THREAD) + s->child_serial == 1);
    check(pthread_barrier_destroy(&s->barrier) == 0 && munmap(s, 4096) == 0);
    write(1, "barrier ok\n", 11);
    _Exit(0);
}

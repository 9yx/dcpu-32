#include <assert.h>
#include <limits.h>
#include <poll.h>
#include <pthread.h>
#include <sched.h>
#include <stdatomic.h>
#include <stdlib.h>
#include <unistd.h>

_Static_assert(_POSIX_THREADS == 202405L, "Issue 8 threads option");

#define WORKERS (_POSIX_THREAD_THREADS_MAX - 1)

static pthread_barrier_t started, finished;
static atomic_int polling;
static int channel[2];

struct worker_context {
    pthread_t identity;
    int check_poll;
};

static void meet(pthread_barrier_t *barrier) {
    int status = pthread_barrier_wait(barrier);
    assert(status == 0 || status == PTHREAD_BARRIER_SERIAL_THREAD);
}

static void *worker(void *argument) {
    struct worker_context *worker = argument;
    worker->identity = pthread_self();
    meet(&started);
    if (worker->check_poll) {
        struct pollfd read_end = { .fd = channel[0], .events = POLLIN };
        atomic_store(&polling, 1);
        assert(poll(&read_end, 1, -1) == 1 && (read_end.revents & POLLIN));
        char byte;
        assert(read(channel[0], &byte, 1) == 1 && byte == 'x');
    }
    meet(&finished);
    return argument;
}

void _start(void) {
    pthread_t threads[WORKERS];
    struct worker_context workers[WORKERS] = {0};
    pthread_attr_t attributes;
    assert(sysconf(_SC_THREADS) == _POSIX_THREADS);
    assert(pipe(channel) == 0);
    assert(pthread_barrier_init(&started, NULL, _POSIX_THREAD_THREADS_MAX) == 0);
    assert(pthread_barrier_init(&finished, NULL, _POSIX_THREAD_THREADS_MAX) == 0);
    assert(pthread_attr_init(&attributes) == 0);
    for (unsigned i = 0; i < WORKERS; ++i) {
        if (i == WORKERS - 1) {
            workers[i].check_poll = 1;
            const struct sched_param priority = { .sched_priority = 1 };
            assert(pthread_attr_setinheritsched(&attributes, PTHREAD_EXPLICIT_SCHED) == 0);
            assert(pthread_attr_setschedpolicy(&attributes, SCHED_FIFO) == 0);
            assert(pthread_attr_setschedparam(&attributes, &priority) == 0);
        }
        assert(pthread_create(&threads[i], &attributes, worker, &workers[i]) == 0);
    }
    meet(&started);
    while (!atomic_load(&polling)) sched_yield();
    for (unsigned i = 0; i < WORKERS; ++i) {
        assert(pthread_equal(threads[i], workers[i].identity));
        assert(!pthread_equal(threads[i], pthread_self()));
        for (unsigned j = 0; j < i; ++j)
            assert(!pthread_equal(threads[i], threads[j]));
    }
    assert(write(channel[1], "x", 1) == 1);
    meet(&finished);
    for (unsigned i = 0; i < WORKERS; ++i) {
        void *result;
        assert(pthread_join(threads[i], &result) == 0 && result == &workers[i]);
    }
    assert(pthread_attr_destroy(&attributes) == 0);
    assert(pthread_barrier_destroy(&started) == 0);
    assert(pthread_barrier_destroy(&finished) == 0);
    static const char message[] = "pthread-capacity: 64 threads ok\n";
    assert(write(STDOUT_FILENO, message, sizeof(message) - 1) == sizeof(message) - 1);
    _Exit(0);
}

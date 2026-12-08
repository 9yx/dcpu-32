#include <assert.h>
#include <errno.h>
#include <pthread.h>
#include <stdint.h>
#include <stdlib.h>
#include <sys/wait.h>
#include <unistd.h>

static _Alignas(64) _Thread_local int values[2] = {17, 42};
static _Thread_local int zero;
static pthread_key_t key;
static pthread_barrier_t barrier;

extern int *rust_tls_value(void);

struct worker {
    uintptr_t address;
    int number;
};

static void check_barrier(void) {
    int status = pthread_barrier_wait(&barrier);
    assert(status == 0 || status == PTHREAD_BARRIER_SERIAL_THREAD);
}

static void destroy(void *argument) {
    struct worker *worker = argument;
    assert((uintptr_t)values == worker->address);
    assert(values[0] == 17 && values[1] == worker->number);
    assert(zero == worker->number);
    assert(*rust_tls_value() == worker->number);
    worker->number = 0;
}

static void *run(void *argument) {
    struct worker *worker = argument;
    check_barrier();
    errno = EINVAL;
    assert(values[0] == 17 && values[1] == 42 && zero == 0);
    assert(*rust_tls_value() == 73);
    assert(errno == EINVAL);
    worker->address = (uintptr_t)values;
    assert(worker->address % 64 == 0);
    values[1] = zero = worker->number;
    *rust_tls_value() = worker->number;
    assert(pthread_setspecific(key, worker) == 0);
    check_barrier();
    check_barrier();
    assert(values[1] == worker->number && zero == worker->number);
    assert(*rust_tls_value() == worker->number);
    return NULL;
}

void _start(void) {
    pthread_t threads[2];
    struct worker workers[2] = {{0, 51}, {0, 52}};
    assert(pthread_key_create(&key, destroy) == 0);
    assert(pthread_barrier_init(&barrier, NULL, 3) == 0);
    for (int i = 0; i < 2; ++i)
        assert(pthread_create(&threads[i], NULL, run, &workers[i]) == 0);
    check_barrier();
    assert(values[0] == 17 && values[1] == 42 && zero == 0);
    assert(*rust_tls_value() == 73);
    values[1] = zero = 99;
    *rust_tls_value() = 99;
    check_barrier();
    assert(workers[0].address != workers[1].address);
    for (int i = 0; i < 2; ++i)
        assert(workers[i].address != (uintptr_t)values);
    check_barrier();
    for (int i = 0; i < 2; ++i) {
        assert(pthread_join(threads[i], NULL) == 0);
        assert(workers[i].number == 0);
    }
    assert(pthread_barrier_destroy(&barrier) == 0);
    assert(pthread_key_delete(key) == 0);

    pid_t child = fork();
    assert(child >= 0);
    if (child == 0) {
        assert(values[1] == 99 && zero == 99);
        assert(*rust_tls_value() == 99);
        values[1] = zero = 100;
        *rust_tls_value() = 100;
        _Exit(0);
    }
    int status;
    assert(waitpid(child, &status, 0) == child && WIFEXITED(status) && WEXITSTATUS(status) == 0);
    assert(values[1] == 99 && zero == 99);
    assert(*rust_tls_value() == 99);

    static const char message[] = "pthread-emutls: ok\n";
    assert(write(STDOUT_FILENO, message, sizeof(message) - 1) == sizeof(message) - 1);
    _Exit(0);
}

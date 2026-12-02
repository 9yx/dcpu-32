#include <errno.h>
#include <limits.h>
#include <pthread.h>
#include <stdlib.h>
#include <unistd.h>
#include <sys/wait.h>

static pthread_key_t key;
static int main_value, worker_value, calls, cleaned;

static void check(int ok) {
    if (!ok) _Exit(1);
}

static void cleanup(void *arg) {
    check(pthread_getspecific(key) == arg);
    cleaned = 1;
}

static void destroy(void *arg) {
    check(arg == &worker_value && pthread_getspecific(key) == 0 && cleaned);
    ++calls;
    check(pthread_setspecific(key, arg) == 0);
}

static void *worker(void *explicit_exit) {
    check(pthread_getspecific(key) == 0);
    check(pthread_setspecific(key, &worker_value) == 0);
    pthread_cleanup_push(cleanup, &worker_value);
    if (explicit_exit) pthread_exit(explicit_exit);
    pthread_cleanup_pop(1);
    return 0;
}

void _start(void) {
    pthread_key_t keys[PTHREAD_KEYS_MAX], extra;
    check(sysconf(_SC_THREAD_KEYS_MAX) == PTHREAD_KEYS_MAX);
    check(sysconf(_SC_THREAD_DESTRUCTOR_ITERATIONS) == PTHREAD_DESTRUCTOR_ITERATIONS);
    check(pthread_key_create(&key, destroy) == 0);
    check(pthread_setspecific(key, &main_value) == 0);
    for (int i = 0; i < 2; ++i) {
        pthread_t thread;
        void *arg = i ? &main_value : 0, *result;
        cleaned = calls = 0;
        check(pthread_create(&thread, 0, worker, arg) == 0);
        check(pthread_join(thread, &result) == 0 && result == arg);
        check(calls == PTHREAD_DESTRUCTOR_ITERATIONS && pthread_getspecific(key) == &main_value);
    }
    pid_t child = fork();
    check(child >= 0);
    if (child == 0) {
        check(pthread_getspecific(key) == &main_value);
        check(pthread_setspecific(key, &worker_value) == 0);
        check(pthread_key_delete(key) == 0);
        _Exit(0);
    }
    int status;
    check(waitpid(child, &status, 0) == child && WIFEXITED(status) && WEXITSTATUS(status) == 0);
    check(pthread_getspecific(key) == &main_value);
    check(pthread_key_delete(key) == 0 && calls == PTHREAD_DESTRUCTOR_ITERATIONS);
    for (int i = 0; i < PTHREAD_KEYS_MAX; ++i) {
        check(pthread_key_create(&keys[i], 0) == 0);
        check(pthread_getspecific(keys[i]) == 0);
    }
    check(pthread_key_create(&extra, 0) == EAGAIN);
    for (int i = 0; i < PTHREAD_KEYS_MAX; ++i) check(pthread_key_delete(keys[i]) == 0);
    write(1, "keys ok\n", 8);
    _Exit(0);
}

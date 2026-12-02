#include <pthread.h>
#include <stdlib.h>
#include <unistd.h>

static int trace;

static void append(void *digit) {
    trace = trace * 10 + *(int *)digit;
}

static void *worker(void *result) {
    int one = 1, two = 2, three = 3;
    pthread_cleanup_push(append, &one);
    pthread_cleanup_push(append, &two);
    pthread_cleanup_pop(1);
    pthread_cleanup_push(append, &three);
    pthread_exit(result);
    pthread_cleanup_pop(0);
    pthread_cleanup_pop(0);
}

void _start(void) {
    int four = 4;
    int success;
    pthread_t tid;
    void *result = 0;
    pthread_cleanup_push(append, &four);
    success = pthread_create(&tid, 0, worker, &four) == 0 &&
              pthread_join(tid, &result) == 0 && result == &four && trace == 231;
    pthread_cleanup_push(append, &four);
    pthread_cleanup_pop(0);
    pthread_cleanup_pop(1);
    if (success && trace == 2314)
        write(1, "cleanup ok\n", 11);
    _Exit(0);
}

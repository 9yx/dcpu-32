#include <errno.h>
#include <pthread.h>
#include <semaphore.h>
#include <stdint.h>
#include <stdlib.h>
#include <unistd.h>

static sem_t semaphore;
static pthread_mutex_t mutex;
static pthread_cond_t condition = PTHREAD_COND_INITIALIZER;
static int entered[2], cleaned;
static const struct timespec distant = { INT64_MAX, 0 };

#define STRINGIFY_INNER(line) #line
#define STRINGIFY(line) STRINGIFY_INNER(line)
#define check(condition) do { \
    if (!(condition)) { \
        static const char message[] = "cancel waits check failed at line " STRINGIFY(__LINE__) "\n"; \
        write(1, message, sizeof(message) - 1); \
        _Exit(1); \
    } \
} while (0)

static void notify(void) { check(write(entered[1], "x", 1) == 1); }
static void receive(void) {
    char byte;
    check(read(entered[0], &byte, 1) == 1);
}

static void join_canceled(pthread_t thread) {
    void *result;
    check(pthread_join(thread, &result) == 0 && result == PTHREAD_CANCELED);
}

static void *semaphore_waiter(void *argument) {
    int mode = *(int *)argument;
    notify();
    if (mode == 3) check(pthread_cancel(pthread_self()) == 0);
    switch (mode) {
    case 1: sem_timedwait(&semaphore, &distant); break;
    case 2: sem_clockwait(&semaphore, CLOCK_MONOTONIC, &distant); break;
    default: sem_wait(&semaphore); break;
    }
    write(1, "semaphore wait returned after cancellation\n", sizeof("semaphore wait returned after cancellation\n") - 1);
    _Exit(2);
}

static void cleanup_mutex(void *argument) {
    int recursive = *(int *)argument == 2;
    check(pthread_mutex_unlock(&mutex) == 0);
    if (recursive) check(pthread_mutex_unlock(&mutex) == 0);
    ++cleaned;
}

static void *condition_waiter(void *argument) {
    int mode = *(int *)argument;
    check(pthread_mutex_lock(&mutex) == 0);
    if (mode == 2) check(pthread_mutex_lock(&mutex) == 0);
    pthread_cleanup_push(cleanup_mutex, argument);
    notify();
    if (mode == 0) {
        check(pthread_cond_wait(&condition, &mutex) == 0);
    } else {
        pthread_cond_clockwait(&condition, &mutex, CLOCK_MONOTONIC, &distant);
        _Exit(3);
    }
    pthread_cleanup_pop(0);
    check(pthread_mutex_unlock(&mutex) == 0);
    return argument;
}

void _start(void) {
    check(pipe(entered) == 0 && sem_init(&semaphore, 0, 0) == 0);
    pthread_t waiter;
    int modes[] = { 3, 0, 1, 2 };
    for (unsigned index = 0; index < sizeof(modes) / sizeof(modes[0]); ++index) {
        int mode = modes[index];
        if (mode == 3) check(sem_post(&semaphore) == 0);
        check(pthread_create(&waiter, NULL, semaphore_waiter, &mode) == 0);
        receive();
        if (mode != 3) check(pthread_cancel(waiter) == 0);
        join_canceled(waiter);
        if (mode != 3) check(sem_post(&semaphore) == 0);
        check(sem_trywait(&semaphore) == 0);
        check(sem_trywait(&semaphore) == -1 && errno == EAGAIN);
    }
    check(sem_destroy(&semaphore) == 0);

    pthread_mutexattr_t attr;
    check(pthread_mutexattr_init(&attr) == 0);
    check(pthread_mutexattr_settype(&attr, PTHREAD_MUTEX_ERRORCHECK) == 0);
    check(pthread_mutex_init(&mutex, &attr) == 0);
    int normal = 0, timed = 1, recursive = 2;
    pthread_t survivor;
    check(pthread_create(&waiter, NULL, condition_waiter, &timed) == 0);
    receive();
    check(pthread_create(&survivor, NULL, condition_waiter, &normal) == 0);
    receive();
    check(pthread_mutex_lock(&mutex) == 0);
    check(pthread_cancel(waiter) == 0);
    check(pthread_cond_signal(&condition) == 0);
    check(pthread_mutex_unlock(&mutex) == 0);
    join_canceled(waiter);
    void *result;
    check(pthread_join(survivor, &result) == 0 && result == &normal && cleaned == 1);
    check(pthread_mutex_destroy(&mutex) == 0);

    check(pthread_mutexattr_settype(&attr, PTHREAD_MUTEX_RECURSIVE) == 0);
    check(pthread_mutex_init(&mutex, &attr) == 0);
    check(pthread_create(&waiter, NULL, condition_waiter, &recursive) == 0);
    receive();
    check(pthread_cancel(waiter) == 0);
    join_canceled(waiter);
    check(cleaned == 2 && pthread_mutex_destroy(&mutex) == 0);
    check(pthread_cond_destroy(&condition) == 0 && pthread_mutexattr_destroy(&attr) == 0);
    check(write(1, "cancel-waits ok\n", sizeof("cancel-waits ok\n") - 1) == sizeof("cancel-waits ok\n") - 1);
    _Exit(0);
}

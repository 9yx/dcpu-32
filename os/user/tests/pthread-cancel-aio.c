#include <aio.h>
#include <errno.h>
#include <fcntl.h>
#include <pthread.h>
#include <sched.h>
#include <stdatomic.h>
#include <stdlib.h>
#include <unistd.h>

#define LINE_TEXT_(line) #line
#define LINE_TEXT(line) LINE_TEXT_(line)
#define check(condition) do { \
    if (!(condition)) { \
        static const char message[] = "cancel aio failed at line " LINE_TEXT(__LINE__) "\n"; \
        write(1, message, sizeof(message) - 1); \
        _Exit(1); \
    } \
} while (0)

static struct aiocb request;
static struct aiocb batch;
static atomic_int entered;
static int cleaned;

static void cleanup(void *arg) {
    (void)arg;
    ++cleaned;
}

static void *suspend_io(void *cancel_before_wait) {
    const struct aiocb *list[] = { NULL, &request };
    const struct timespec timeout = { .tv_sec = 1 };
    pthread_cleanup_push(cleanup, NULL);
    if (cancel_before_wait != NULL)
        check(pthread_cancel(pthread_self()) == 0);
    atomic_store(&entered, 1);
    aio_suspend(list, 2, &timeout);
    pthread_cleanup_pop(0);
    return (void *)1;
}

static void *wait_batch(void *cancel_before_submit) {
    struct aiocb *list[] = { &batch };
    pthread_cleanup_push(cleanup, NULL);
    if (cancel_before_submit != NULL)
        check(pthread_cancel(pthread_self()) == 0);
    lio_listio(LIO_WAIT, list, 1, NULL);
    pthread_cleanup_pop(0);
    return (void *)1;
}

static void check_batch_cancellation(int file, const pthread_attr_t *attr) {
    char first, second;
    struct aiocb seed = {
        .aio_fildes = file, .aio_buf = &first, .aio_nbytes = 1,
        .aio_sigevent = { .sigev_notify = SIGEV_NONE },
    };
    batch = (struct aiocb) {
        .aio_fildes = file, .aio_buf = &second, .aio_nbytes = 1, .aio_lio_opcode = LIO_READ,
        .aio_sigevent = { .sigev_notify = SIGEV_NONE },
    };
    long capacity = sysconf(_SC_AIO_MAX);
    check(capacity > 1);
    for (long round = 0; round <= capacity; ++round) {
        struct sched_param priority = { .sched_priority = 1 };
        check(sched_setscheduler(0, SCHED_FIFO, &priority) >= 0);
        first = second = 0;
        // The first request starts a lower-priority worker for the batch.
        check(aio_read(&seed) == 0);
        priority.sched_priority = 2;
        check(sched_setscheduler(0, SCHED_FIFO, &priority) == SCHED_FIFO);
        pthread_t waiter;
        void *result;
        check(pthread_create(&waiter, attr, wait_batch, NULL) == 0);
        check(aio_error(&batch) == EINPROGRESS);
        check(pthread_cancel(waiter) == 0);
        check(pthread_join(waiter, &result) == 0 && result == PTHREAD_CANCELED);
        check(cleaned == 3 + round && aio_error(&batch) == EINPROGRESS);
        const struct aiocb *list[] = { &batch };
        check(aio_suspend(list, 1, NULL) == 0 && aio_error(&batch) == 0);
        check(aio_error(&seed) == 0 && aio_return(&seed) == 1 && aio_return(&batch) == 1);
        check(first == 'A' && second == 'A');
    }

    struct sched_param priority = { 0 };
    check(sched_setscheduler(0, SCHED_OTHER, &priority) == SCHED_FIFO);
    pthread_t waiter;
    void *result;
    check(pthread_create(&waiter, NULL, wait_batch, &batch) == 0);
    check(pthread_join(waiter, &result) == 0 && result == PTHREAD_CANCELED);
    check(cleaned == 4 + capacity);
    check(aio_error(&batch) == -1 && errno == EINVAL);
}

void _start(void) {
    const char *path = "/tmp/cancel-aio";
    int file = open(path, O_CREAT | O_EXCL | O_RDWR, 0600);
    check(file >= 0 && write(file, "A", 1) == 1);
    char byte = 0;
    request.aio_fildes = file;
    request.aio_buf = &byte;
    request.aio_nbytes = 1;
    request.aio_sigevent.sigev_notify = SIGEV_NONE;

    // Queue the I/O at lower priority than the controller and the waiter.
    struct sched_param priority = { .sched_priority = 1 };
    check(sched_setscheduler(0, SCHED_FIFO, &priority) == SCHED_OTHER);
    check(aio_read(&request) == 0);
    priority.sched_priority = 2;
    check(sched_setscheduler(0, SCHED_FIFO, &priority) == SCHED_FIFO);
    pthread_attr_t attr;
    check(pthread_attr_init(&attr) == 0);
    check(pthread_attr_setinheritsched(&attr, PTHREAD_EXPLICIT_SCHED) == 0);
    check(pthread_attr_setschedpolicy(&attr, SCHED_FIFO) == 0);
    priority.sched_priority = 3;
    check(pthread_attr_setschedparam(&attr, &priority) == 0);
    pthread_t waiter;
    check(pthread_create(&waiter, &attr, suspend_io, NULL) == 0);
    check(atomic_load(&entered) && aio_error(&request) == EINPROGRESS);
    check(pthread_cancel(waiter) == 0);
    void *result;
    check(pthread_join(waiter, &result) == 0 && result == PTHREAD_CANCELED);
    check(cleaned == 1 && aio_error(&request) == EINPROGRESS);

    const struct aiocb *list[] = { &request };
    check(aio_suspend(list, 1, NULL) == 0 && aio_error(&request) == 0 && byte == 'A');
    priority.sched_priority = 0;
    check(sched_setscheduler(0, SCHED_OTHER, &priority) == SCHED_FIFO);
    check(pthread_create(&waiter, NULL, suspend_io, &request) == 0);
    check(pthread_join(waiter, &result) == 0 && result == PTHREAD_CANCELED && cleaned == 2);
    check(aio_return(&request) == 1);
    check_batch_cancellation(file, &attr);
    check(pthread_attr_destroy(&attr) == 0);
    check(close(file) == 0 && unlink(path) == 0);
    static const char ok[] = "cancel-aio ok\n";
    check(write(1, ok, sizeof(ok) - 1) == sizeof(ok) - 1);
    _Exit(0);
}

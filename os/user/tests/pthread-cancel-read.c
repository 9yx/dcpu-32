#include <pthread.h>
#include <sched.h>
#include <stdlib.h>
#include <sys/uio.h>
#include <unistd.h>

#define LINE_TEXT_(line) #line
#define LINE_TEXT(line) LINE_TEXT_(line)
#define check(condition) do { \
    if (!(condition)) { \
        static const char message[] = "cancel read failed at line " LINE_TEXT(__LINE__) "\n"; \
        pthread_setcancelstate(PTHREAD_CANCEL_DISABLE, NULL); \
        write(1, message, sizeof(message) - 1); \
        _Exit(1); \
    } \
} while (0)

enum operation { EARLY, INLINE_READ, BUFFERED_READ, VECTOR_READ };
static int data[2], entered[2], cleaned;

static void cleanup(void *arg) {
    (void)arg;
    ++cleaned;
}

static void *reader(void *arg) {
    enum operation operation = *(enum operation *)arg;
    char buffer[32];
    pthread_cleanup_push(cleanup, NULL);
    check(write(entered[1], "x", 1) == 1);
    if (operation == EARLY)
        check(pthread_cancel(pthread_self()) == 0);
    if (operation == VECTOR_READ) {
        struct iovec vec[] = {{ buffer, 12 }, { buffer + 12, 20 }};
        readv(data[0], vec, 2);
    } else {
        read(data[0], buffer, operation == INLINE_READ ? 1 : sizeof buffer);
    }
    check(0);
    pthread_cleanup_pop(0);
    return NULL;
}

void _start(void) {
    check(pipe(data) == 0 && pipe(entered) == 0);
    for (enum operation operation = EARLY; operation <= VECTOR_READ; ++operation) {
        if (operation == EARLY) check(write(data[1], "Q", 1) == 1);
        pthread_t thread;
        check(pthread_create(&thread, NULL, reader, &operation) == 0);
        char byte;
        check(read(entered[0], &byte, 1) == 1);
        if (operation != EARLY) {
            // Let the reader reach the server's wait queue before cancellation.
            for (int turn = 0; turn < 4; ++turn) check(sched_yield() == 0);
            check(pthread_cancel(thread) == 0);
        }
        void *result;
        check(pthread_join(thread, &result) == 0 && result == PTHREAD_CANCELED);
        check(cleaned == operation + 1);
        if (operation != EARLY) check(write(data[1], "Q", 1) == 1);
        check(read(data[0], &byte, 1) == 1 && byte == 'Q');
    }
    static const char ok[] = "cancel-read ok\n";
    check(write(1, ok, sizeof(ok) - 1) == sizeof(ok) - 1);
    _Exit(0);
}

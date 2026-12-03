#include <poll.h>
#include <pthread.h>
#include <sched.h>
#include <stdlib.h>
#include <sys/uio.h>
#include <unistd.h>

#define LINE_TEXT_(line) #line
#define LINE_TEXT(line) LINE_TEXT_(line)
#define check(condition) do { \
    if (!(condition)) { \
        static const char message[] = "cancel write failed at line " LINE_TEXT(__LINE__) "\n"; \
        pthread_setcancelstate(PTHREAD_CANCEL_DISABLE, NULL); \
        write(1, message, sizeof(message) - 1); \
        _Exit(1); \
    } \
} while (0)

enum operation { EARLY, INLINE_WRITE, BUFFERED_WRITE, VECTOR_WRITE, PARTIAL_WRITE, PARTIAL_VECTOR };
enum { PIPE_CAPACITY = 4096 };
static int data[2], entered[2], cleaned;
static ssize_t returned;
static char payload[PIPE_CAPACITY + 512], received[PIPE_CAPACITY];

static void cleanup(void *arg) {
    (void)arg;
    ++cleaned;
}

static void *writer(void *arg) {
    enum operation operation = *(enum operation *)arg;
    pthread_cleanup_push(cleanup, NULL);
    check(write(entered[1], "x", 1) == 1);
    if (operation == EARLY)
        check(pthread_cancel(pthread_self()) == 0);

    ssize_t count;
    if (operation == VECTOR_WRITE || operation == PARTIAL_VECTOR) {
        size_t tail = operation == VECTOR_WRITE ? 32 : sizeof payload - 32;
        struct iovec vec[] = {{ payload, 32 }, { payload + 32, tail }};
        count = writev(data[1], vec, 2);
    } else {
        size_t size = operation == PARTIAL_WRITE ? sizeof payload : operation == BUFFERED_WRITE ? 64 : 1;
        count = write(data[1], payload, size);
    }
    returned = count;
    check(operation >= PARTIAL_WRITE && count == PIPE_CAPACITY);
    pthread_testcancel();
    check(0);
    pthread_cleanup_pop(0);
    return NULL;
}

void _start(void) {
    check(pipe(entered) == 0);
    for (size_t i = 0; i < sizeof payload; ++i) payload[i] = 'Q';

    for (enum operation operation = EARLY; operation <= PARTIAL_VECTOR; ++operation) {
        check(pipe(data) == 0);
        if (operation > EARLY && operation < PARTIAL_WRITE) {
            for (size_t i = 0; i < sizeof received; ++i) received[i] = 'F';
            check(write(data[1], received, sizeof received) == sizeof received);
        }
        returned = -1;
        pthread_t thread;
        check(pthread_create(&thread, NULL, writer, &operation) == 0);
        char byte;
        check(read(entered[0], &byte, 1) == 1);
        if (operation != EARLY) {
            struct pollfd output = { data[1], POLLOUT, 0 };
            while (poll(&output, 1, 0) == 1) check(sched_yield() == 0);
            for (int turn = 0; turn < 4; ++turn) check(sched_yield() == 0);
            check(pthread_cancel(thread) == 0);
        }
        void *result;
        check(pthread_join(thread, &result) == 0 && result == PTHREAD_CANCELED);
        check(cleaned == operation + 1);
        check(returned == (operation >= PARTIAL_WRITE ? PIPE_CAPACITY : -1));
        check(close(data[1]) == 0);
        if (operation != EARLY) {
            check(read(data[0], received, sizeof received) == sizeof received);
            char expected = operation >= PARTIAL_WRITE ? 'Q' : 'F';
            for (size_t i = 0; i < sizeof received; ++i) check(received[i] == expected);
        }
        check(read(data[0], &byte, 1) == 0 && close(data[0]) == 0);
    }

    static const char ok[] = "cancel-write ok\n";
    check(write(1, ok, sizeof(ok) - 1) == sizeof(ok) - 1);
    _Exit(0);
}

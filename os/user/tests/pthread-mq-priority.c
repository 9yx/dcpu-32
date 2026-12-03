#include <fcntl.h>
#include <mqueue.h>
#include <pthread.h>
#include <sched.h>
#include <stdlib.h>
#include <unistd.h>

#define LINE_TEXT_(line) #line
#define LINE_TEXT(line) LINE_TEXT_(line)
#define check(condition) do { \
    if (!(condition)) { \
        static const char message[] = "mqueue priority failed at line " LINE_TEXT(__LINE__) "\n"; \
        write(1, message, sizeof(message) - 1); \
        _Exit(1); \
    } \
} while (0)

static int entered[2];
static mqd_t queue;

static void *receive_byte(void *data) {
    check(write(entered[1], "x", 1) == 1);
    check(mq_receive(queue, data, 1, NULL) == 1);
    return NULL;
}

static void *send_byte(void *data) {
    check(write(entered[1], "x", 1) == 1);
    check(mq_send(queue, data, 1, 0) == 0);
    return NULL;
}

static pthread_t park(void *(*entry)(void *), char *value) {
    pthread_t thread;
    check(pthread_create(&thread, NULL, entry, value) == 0);
    char byte;
    check(read(entered[0], &byte, 1) == 1);
    for (int turn = 0; turn < 4; ++turn) check(sched_yield() == 0);
    return thread;
}

static void set_priority(pthread_t thread, int priority) {
    struct sched_param params = { .sched_priority = priority };
    check(pthread_setschedparam(thread, SCHED_FIFO, &params) == 0);
}

void _start(void) {
    static const char name[] = "/mqueue-priority";
    struct mq_attr limits = { .mq_maxmsg = 1, .mq_msgsize = 1 };
    queue = mq_open(name, O_CREAT | O_EXCL | O_RDWR, 0600, &limits);
    check(queue != (mqd_t)-1 && pipe(entered) == 0);

    char first, second;
    pthread_t older = park(receive_byte, &first);
    pthread_t newer = park(receive_byte, &second);
    set_priority(older, 1);
    set_priority(newer, 3);
    check(mq_send(queue, "H", 1, 0) == 0);
    check(mq_send(queue, "L", 1, 0) == 0);
    check(pthread_join(older, NULL) == 0 && pthread_join(newer, NULL) == 0);
    check(first == 'L' && second == 'H');

    check(mq_send(queue, "Q", 1, 0) == 0);
    char low = 'L', high = 'H', byte;
    older = park(send_byte, &low);
    newer = park(send_byte, &high);
    set_priority(newer, 3);
    check(mq_receive(queue, &byte, 1, NULL) == 1 && byte == 'Q');
    check(mq_receive(queue, &byte, 1, NULL) == 1 && byte == 'H');
    check(mq_receive(queue, &byte, 1, NULL) == 1 && byte == 'L');
    check(pthread_join(older, NULL) == 0 && pthread_join(newer, NULL) == 0);

    check(mq_close(queue) == 0 && mq_unlink(name) == 0);
    static const char ok[] = "mq-priority ok\n";
    check(write(1, ok, sizeof(ok) - 1) == sizeof(ok) - 1);
    _Exit(0);
}

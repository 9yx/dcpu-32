#include <errno.h>
#include <fcntl.h>
#include <mqueue.h>
#include <pthread.h>
#include <sched.h>
#include <stdlib.h>
#include <time.h>
#include <unistd.h>

#define LINE_TEXT_(line) #line
#define LINE_TEXT(line) LINE_TEXT_(line)
#define check(condition) do { \
    if (!(condition)) { \
        static const char message[] = "cancel mqueue failed at line " LINE_TEXT(__LINE__) "\n"; \
        pthread_setcancelstate(PTHREAD_CANCEL_DISABLE, NULL); \
        write(1, message, sizeof(message) - 1); \
        _Exit(1); \
    } \
} while (0)

enum operation { EARLY_SEND, RECEIVE, TIMED_RECEIVE, SEND, TIMED_SEND };
static mqd_t queue, nonblocking;
static int entered[2], cleaned;
static struct timespec deadline;

static void cleanup(void *arg) {
    check(*(const char *)arg == 'Z');
    ++cleaned;
}

static void *blocked_waiter(void *arg) {
    enum operation operation = *(enum operation *)arg;
    char byte = 'Z';
    pthread_cleanup_push(cleanup, &byte);
    check(write(entered[1], "x", 1) == 1);
    switch (operation) {
    case EARLY_SEND:
        check(pthread_cancel(pthread_self()) == 0);
        mq_send(queue, "x", 1, 0);
        break;
    case RECEIVE:
        mq_receive(queue, &byte, 1, NULL);
        break;
    case TIMED_RECEIVE:
        mq_timedreceive(queue, &byte, 1, NULL, &deadline);
        break;
    case SEND:
        mq_send(queue, "x", 1, 0);
        break;
    case TIMED_SEND:
        mq_timedsend(queue, "x", 1, 0, &deadline);
        break;
    }
    check(0);
    pthread_cleanup_pop(0);
    return NULL;
}

static void *other_receiver(void *arg) {
    (void)arg;
    struct sched_param params;
    int policy;
    check(pthread_getschedparam(pthread_self(), &policy, &params) == 0);
    check(policy == SCHED_SPORADIC && params.sched_priority == 9);
    char byte;
    unsigned priority;
    check(write(entered[1], "y", 1) == 1);
    check(mq_receive(queue, &byte, 1, &priority) == 1 && byte == 'Q' && priority == 3);
    return NULL;
}

void _start(void) {
    static const char name[] = "/cancel-mqueue";
    struct mq_attr limits = { .mq_maxmsg = 1, .mq_msgsize = 1 };
    queue = mq_open(name, O_CREAT | O_EXCL | O_RDWR, 0600, &limits);
    nonblocking = mq_open(name, O_RDONLY | O_NONBLOCK);
    check(queue != (mqd_t)-1 && nonblocking != (mqd_t)-1 && pipe(entered) == 0);
    check(clock_gettime(CLOCK_REALTIME, &deadline) == 0);
    deadline.tv_sec += 1000;
    pthread_attr_t sporadic;
    struct sched_param params = {
        .sched_priority = 9,
        .sched_ss_low_priority = 2,
        .sched_ss_repl_period = { .tv_nsec = 20000000 },
        .sched_ss_init_budget = { .tv_nsec = 2000000 },
        .sched_ss_max_repl = 4,
    };
    check(pthread_attr_init(&sporadic) == 0);
    check(pthread_attr_setschedpolicy(&sporadic, SCHED_SPORADIC) == 0);
    check(pthread_attr_setschedparam(&sporadic, &params) == 0);
    check(pthread_attr_setinheritsched(&sporadic, PTHREAD_EXPLICIT_SCHED) == 0);

    for (enum operation operation = EARLY_SEND; operation <= TIMED_SEND; ++operation) {
        int receiving = operation == RECEIVE || operation == TIMED_RECEIVE;
        int full = operation == SEND || operation == TIMED_SEND;
        if (full) check(mq_send(queue, "A", 1, 1) == 0);
        pthread_t blocked, other;
        check(pthread_create(&blocked, NULL, blocked_waiter, &operation) == 0);
        if (receiving) check(pthread_create(&other, &sporadic, other_receiver, NULL) == 0);
        char byte;
        check(read(entered[0], &byte, 1) == 1);
        if (receiving) check(read(entered[0], &byte, 1) == 1);
        if (operation != EARLY_SEND) {
            for (int turn = 0; turn < 4; ++turn) check(sched_yield() == 0);
            check(pthread_cancel(blocked) == 0);
        }
        void *result;
        check(pthread_join(blocked, &result) == 0 && result == PTHREAD_CANCELED);
        check(cleaned == operation + 1);
        if (receiving) {
            check(mq_send(queue, "Q", 1, 3) == 0);
            check(pthread_join(other, &result) == 0 && result == NULL);
        }
        if (full) {
            unsigned priority;
            check(mq_receive(nonblocking, &byte, 1, &priority) == 1 && byte == 'A' && priority == 1);
        }
        check(mq_receive(nonblocking, &byte, 1, NULL) == -1 && errno == EAGAIN);
    }
    check(mq_close(nonblocking) == 0 && mq_close(queue) == 0 && mq_unlink(name) == 0);
    check(pthread_attr_destroy(&sporadic) == 0);
    static const char ok[] = "cancel-mqueue ok\n";
    check(write(1, ok, sizeof(ok) - 1) == sizeof(ok) - 1);
    _Exit(0);
}

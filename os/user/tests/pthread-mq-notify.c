#include <errno.h>
#include <fcntl.h>
#include <mqueue.h>
#include <pthread.h>
#include <sched.h>
#include <semaphore.h>
#include <signal.h>
#include <stdatomic.h>
#include <stdlib.h>
#include <unistd.h>

#define LINE_TEXT_(line) #line
#define LINE_TEXT(line) LINE_TEXT_(line)
#define check(condition) do { \
    if (!(condition)) { \
        static const char message[] = "mq notify failed at line " LINE_TEXT(__LINE__) "\n"; \
        write(STDOUT_FILENO, message, sizeof(message) - 1); \
        _Exit(1); \
    } \
} while (0)

static sem_t delivered;
static atomic_int notifications, receiving;
static pthread_t registrar;

static void notify(union sigval value) {
    check(value.sival_ptr == &delivered);
    check(!pthread_equal(registrar, pthread_self()));
    int policy;
    struct sched_param priority;
    check(pthread_getschedparam(pthread_self(), &policy, &priority) == 0);
    check(policy == SCHED_FIFO && priority.sched_priority == 2);
    atomic_fetch_add(&notifications, 1);
    check(sem_post(&delivered) == 0);
}

static void *receive(void *arg) {
    mqd_t queue = *(mqd_t *)arg;
    char data[8];
    atomic_store(&receiving, 1);
    return mq_receive(queue, data, sizeof(data), NULL) == 1 && data[0] == 'r' ? arg : NULL;
}

void _start(void) {
    registrar = pthread_self();
    struct sched_param priority = { .sched_priority = 1 };
    check(sched_setscheduler(0, SCHED_FIFO, &priority) == SCHED_OTHER);
    pthread_attr_t attrs;
    check(pthread_attr_init(&attrs) == 0);
    check(pthread_attr_setinheritsched(&attrs, PTHREAD_EXPLICIT_SCHED) == 0);
    check(pthread_attr_setschedpolicy(&attrs, SCHED_FIFO) == 0);
    priority.sched_priority = 2;
    check(pthread_attr_setschedparam(&attrs, &priority) == 0);
    check(sem_init(&delivered, 0, 0) == 0);

    const char name[] = "/thread-notify";
    struct mq_attr limits = { .mq_maxmsg = 2, .mq_msgsize = 8 };
    mqd_t queue = mq_open(name, O_CREAT | O_EXCL | O_RDWR, 0600, &limits);
    check(queue >= 0);
    struct sigevent event = {
        .sigev_notify = SIGEV_THREAD,
        .sigev_value.sival_ptr = &delivered,
        .sigev_notify_attributes = &attrs,
        .sigev_notify_function = notify,
    };
    check(mq_notify(queue, &event) == 0);
    event.sigev_notify_function = NULL;
    check(mq_notify(queue, &event) == -1 && errno == EINVAL);
    event.sigev_notify_function = notify;
    check(mq_notify(queue, &event) == -1 && errno == EBUSY);

    pthread_t reader;
    check(pthread_create(&reader, &attrs, receive, &queue) == 0 && atomic_load(&receiving));
    check(mq_send(queue, "r", 1, 0) == 0);
    void *result;
    check(pthread_join(reader, &result) == 0 && result == &queue);
    check(mq_notify(queue, &event) == -1 && errno == EBUSY);

    check(mq_send(queue, "a", 1, 0) == 0 && sem_wait(&delivered) == 0);
    check(atomic_load(&notifications) == 1);
    check(mq_notify(queue, &event) == 0);
    check(mq_send(queue, "b", 1, 0) == 0);
    check(mq_notify(queue, &event) == -1 && errno == EBUSY);
    char data[8];
    check(mq_receive(queue, data, sizeof(data), NULL) == 1 && data[0] == 'a');
    check(mq_receive(queue, data, sizeof(data), NULL) == 1 && data[0] == 'b');
    check(mq_send(queue, "c", 1, 0) == 0 && sem_wait(&delivered) == 0);
    check(atomic_load(&notifications) == 2);
    check(mq_receive(queue, data, sizeof(data), NULL) == 1 && data[0] == 'c');

    check(mq_notify(queue, &event) == 0 && mq_notify(queue, NULL) == 0);
    check(mq_send(queue, "d", 1, 0) == 0);
    check(mq_receive(queue, data, sizeof(data), NULL) == 1 && data[0] == 'd');
    check(mq_notify(queue, &event) == 0 && mq_close(queue) == 0);
    queue = mq_open(name, O_RDWR);
    check(queue >= 0 && mq_send(queue, "e", 1, 0) == 0);
    check(mq_receive(queue, data, sizeof(data), NULL) == 1 && data[0] == 'e');
    check(mq_notify(queue, &event) == 0);
    check(mq_send(queue, "f", 1, 0) == 0 && sem_wait(&delivered) == 0);
    check(atomic_load(&notifications) == 3);
    check(mq_close(queue) == 0 && mq_unlink(name) == 0);
    check(sem_destroy(&delivered) == 0 && pthread_attr_destroy(&attrs) == 0);
    static const char ok[] = "mq-notify ok\n";
    check(write(STDOUT_FILENO, ok, sizeof(ok) - 1) == sizeof(ok) - 1);
    _Exit(0);
}

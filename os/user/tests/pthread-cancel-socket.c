#include <errno.h>
#include <fcntl.h>
#include <pthread.h>
#include <sched.h>
#include <stdatomic.h>
#include <stdlib.h>
#include <sys/socket.h>
#include <sys/un.h>
#include <unistd.h>

#define LINE_TEXT_(line) #line
#define LINE_TEXT(line) LINE_TEXT_(line)
#define check(condition) do { \
    if (!(condition)) { \
        static const char message[] = "cancel socket failed at line " LINE_TEXT(__LINE__) "\n"; \
        write(1, message, sizeof(message) - 1); \
        _Exit(1); \
    } \
} while (0)

static const struct sockaddr_un address = { .sun_family = AF_UNIX, .sun_path = "/tmp/cancel-socket" };
static int listener, connector, cleaned;
static atomic_int entered, returned;

static void cleanup(void *arg) {
    (void)arg;
    ++cleaned;
}

static void *blocked_socket(void *connecting) {
    pthread_cleanup_push(cleanup, NULL);
    atomic_store(&entered, 1);
    if (connecting)
        connect(connector, (const struct sockaddr *)&address, sizeof address);
    else
        accept4(listener, NULL, NULL, SOCK_CLOEXEC);
    atomic_store(&returned, 1);
    pthread_cleanup_pop(0);
    return NULL;
}

static void cancel_waiter(const pthread_attr_t *attr, void *operation) {
    pthread_t waiter;
    atomic_store(&entered, 0);
    atomic_store(&returned, 0);
    check(pthread_create(&waiter, attr, blocked_socket, operation) == 0);
    check(atomic_load(&entered) && !atomic_load(&returned));
    check(pthread_cancel(waiter) == 0);
    void *result;
    check(pthread_join(waiter, &result) == 0 && result == PTHREAD_CANCELED);
    check(!atomic_load(&returned));
}

void _start(void) {
    listener = socket(AF_UNIX, SOCK_STREAM, 0);
    check(listener >= 0);
    check(bind(listener, (const struct sockaddr *)&address, sizeof address) == 0);
    check(listen(listener, 1) == 0);

    struct sched_param priority = { .sched_priority = 1 };
    check(sched_setscheduler(0, SCHED_FIFO, &priority) == SCHED_OTHER);
    pthread_attr_t attr;
    check(pthread_attr_init(&attr) == 0);
    check(pthread_attr_setinheritsched(&attr, PTHREAD_EXPLICIT_SCHED) == 0);
    check(pthread_attr_setschedpolicy(&attr, SCHED_FIFO) == 0);
    priority.sched_priority = 2;
    check(pthread_attr_setschedparam(&attr, &priority) == 0);

    cancel_waiter(&attr, NULL);
    check(cleaned == 1);
    int first = socket(AF_UNIX, SOCK_STREAM, 0);
    check(first >= 0 && connect(first, (const struct sockaddr *)&address, sizeof address) == 0);
    connector = socket(AF_UNIX, SOCK_STREAM, 0);
    check(connector >= 0);
    cancel_waiter(&attr, &connector);
    check(cleaned == 2);
    check(connect(connector, (const struct sockaddr *)&address, sizeof address) == -1 && errno == EALREADY);

    int accepted = accept4(listener, NULL, NULL, SOCK_CLOEXEC);
    check(accepted >= 0 && fcntl(accepted, F_GETFD) == FD_CLOEXEC);
    check(close(accepted) == 0 && close(first) == 0);
    accepted = accept(listener, NULL, NULL);
    check(accepted >= 0 && send(connector, "X", 1, 0) == 1);
    char byte;
    check(recv(accepted, &byte, 1, 0) == 1 && byte == 'X');
    check(close(accepted) == 0 && close(connector) == 0 && close(listener) == 0);
    check(unlink(address.sun_path) == 0 && pthread_attr_destroy(&attr) == 0);
    static const char ok[] = "cancel-socket ok\n";
    check(write(1, ok, sizeof(ok) - 1) == sizeof(ok) - 1);
    _Exit(0);
}

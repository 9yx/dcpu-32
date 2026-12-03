#include <errno.h>
#include <pthread.h>
#include <sched.h>
#include <stdlib.h>
#include <sys/ipc.h>
#include <sys/msg.h>
#include <unistd.h>

#define LINE_TEXT_(line) #line
#define LINE_TEXT(line) LINE_TEXT_(line)
#define check(condition) do { \
    if (!(condition)) { \
        static const char message[] = "cancel sysv queue failed at line " LINE_TEXT(__LINE__) "\n"; \
        pthread_setcancelstate(PTHREAD_CANCEL_DISABLE, NULL); \
        write(1, message, sizeof(message) - 1); \
        _Exit(1); \
    } \
} while (0)

enum operation { EARLY_SEND, RECEIVE, SEND };
struct message { long kind; char byte; };
static int queue, entered[2], cleaned;

static void cleanup(void *arg) {
    const struct message *message = arg;
    check(message->kind == 7 && message->byte == 'Z');
    ++cleaned;
}

static void *blocked_waiter(void *arg) {
    enum operation operation = *(enum operation *)arg;
    struct message message = { 7, 'Z' };
    pthread_cleanup_push(cleanup, &message);
    check(write(entered[1], "x", 1) == 1);
    if (operation == EARLY_SEND) {
        check(pthread_cancel(pthread_self()) == 0);
        msgsnd(queue, &message, 1, IPC_NOWAIT);
    } else if (operation == SEND) {
        msgsnd(queue, &message, 1, 0);
    } else {
        msgrcv(queue, &message, 1, 5, 0);
    }
    check(0);
    pthread_cleanup_pop(0);
    return NULL;
}

static void *other_receiver(void *arg) {
    (void)arg;
    struct message message;
    check(write(entered[1], "y", 1) == 1);
    check(msgrcv(queue, &message, 1, 5, 0) == 1 && message.kind == 5 && message.byte == 'Q');
    return NULL;
}

void _start(void) {
    queue = msgget(IPC_PRIVATE, 0600);
    check(queue >= 0 && pipe(entered) == 0);
    struct msqid_ds stats;
    check(msgctl(queue, IPC_STAT, &stats) == 0);
    stats.msg_qbytes = 1;
    check(msgctl(queue, IPC_SET, &stats) == 0);

    for (enum operation operation = EARLY_SEND; operation <= SEND; ++operation) {
        if (operation == SEND) check(msgsnd(queue, &(struct message){ 1, 'A' }, 1, 0) == 0);
        pthread_t blocked, other;
        check(pthread_create(&blocked, NULL, blocked_waiter, &operation) == 0);
        if (operation == RECEIVE) check(pthread_create(&other, NULL, other_receiver, NULL) == 0);
        char byte;
        check(read(entered[0], &byte, 1) == 1);
        if (operation == RECEIVE) check(read(entered[0], &byte, 1) == 1);
        if (operation != EARLY_SEND) {
            for (int turn = 0; turn < 4; ++turn) check(sched_yield() == 0);
            check(pthread_cancel(blocked) == 0);
        }
        void *result;
        check(pthread_join(blocked, &result) == 0 && result == PTHREAD_CANCELED);
        check(cleaned == operation + 1);
        struct message message;
        if (operation == RECEIVE) {
            check(msgsnd(queue, &(struct message){ 5, 'Q' }, 1, 0) == 0);
            check(pthread_join(other, &result) == 0 && result == NULL);
            check(msgctl(queue, IPC_STAT, &stats) == 0);
            check(stats.msg_lrpid == getpid());
        }
        if (operation == SEND)
            check(msgrcv(queue, &message, 1, 0, IPC_NOWAIT) == 1 && message.kind == 1 && message.byte == 'A');
        check(msgrcv(queue, &message, 1, 0, IPC_NOWAIT) == -1 && errno == ENOMSG);
    }
    check(msgctl(queue, IPC_RMID, NULL) == 0);
    static const char ok[] = "cancel-sysv ok\n";
    check(write(1, ok, sizeof(ok) - 1) == sizeof(ok) - 1);
    _Exit(0);
}

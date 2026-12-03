#include <errno.h>
#include <fcntl.h>
#include <pthread.h>
#include <sched.h>
#include <stdlib.h>
#include <sys/wait.h>
#include <unistd.h>

#define LINE_TEXT_(line) #line
#define LINE_TEXT(line) LINE_TEXT_(line)
#define check(condition) do { \
    if (!(condition)) { \
        static const char message[] = "cancel lock failed at line " LINE_TEXT(__LINE__) "\n"; \
        pthread_setcancelstate(PTHREAD_CANCEL_DISABLE, NULL); \
        write(1, message, sizeof(message) - 1); \
        _Exit(1); \
    } \
} while (0)

enum operation { POSIX_LOCK, DESCRIPTION_LOCK, LOCKF };
static int fd, ready[2], release[2], entered[2], cleaned;

static int set_lock(int descriptor, int command, short type, off_t start, off_t length) {
    struct flock range = { .l_type = type, .l_whence = SEEK_SET, .l_start = start, .l_len = length };
    return fcntl(descriptor, command, &range);
}

static void cleanup(void *arg) {
    (void)arg;
    ++cleaned;
}

static void *blocked_waiter(void *arg) {
    enum operation operation = *(enum operation *)arg;
    pthread_cleanup_push(cleanup, NULL);
    check(write(entered[1], "x", 1) == 1);
    if (operation == LOCKF)
        lockf(fd, F_LOCK, 1);
    else
        set_lock(fd, operation == POSIX_LOCK ? F_SETLKW : F_OFD_SETLKW, F_WRLCK, 0, 1);
    check(0);
    pthread_cleanup_pop(0);
    return NULL;
}

static void *other_waiter(void *arg) {
    (void)arg;
    check(write(entered[1], "y", 1) == 1);
    check(set_lock(fd, F_SETLKW, F_WRLCK, 10, 1) == 0);
    return NULL;
}

void _start(void) {
    check(pipe(ready) == 0 && pipe(release) == 0 && pipe(entered) == 0);
    static const char path[] = "/tmp/cancel-lock";
    fd = open(path, O_CREAT | O_EXCL | O_RDWR, 0600);
    int examiner = open(path, O_RDWR);
    check(fd >= 0 && examiner >= 0);
    for (enum operation operation = POSIX_LOCK; operation <= LOCKF; ++operation) {
        pid_t holder = fork();
        check(holder >= 0);
        char byte;
        if (holder == 0) {
            check(set_lock(fd, F_SETLK, F_WRLCK, 0, 0) == 0);
            check(write(ready[1], "r", 1) == 1);
            check(read(release[0], &byte, 1) == 1);
            _Exit(0);
        }
        check(read(ready[0], &byte, 1) == 1);
        pthread_t blocked, other;
        check(pthread_create(&blocked, NULL, blocked_waiter, &operation) == 0);
        check(pthread_create(&other, NULL, other_waiter, NULL) == 0);
        check(read(entered[0], &byte, 1) == 1 && read(entered[0], &byte, 1) == 1);
        for (int turn = 0; turn < 4; ++turn) check(sched_yield() == 0);
        check(pthread_cancel(blocked) == 0);
        void *result;
        check(pthread_join(blocked, &result) == 0 && result == PTHREAD_CANCELED);
        check(cleaned == operation + 1);
        check(write(release[1], "r", 1) == 1);
        int status;
        check(waitpid(holder, &status, 0) == holder && WIFEXITED(status) && WEXITSTATUS(status) == 0);
        check(pthread_join(other, &result) == 0 && result == NULL);
        check(set_lock(examiner, F_OFD_SETLK, F_WRLCK, 0, 1) == 0);
        check(set_lock(examiner, F_OFD_SETLK, F_WRLCK, 10, 1) == -1 && errno == EAGAIN);
        check(set_lock(examiner, F_OFD_SETLK, F_UNLCK, 0, 1) == 0);
        check(set_lock(fd, F_SETLK, F_UNLCK, 10, 1) == 0);
    }
    check(close(examiner) == 0 && close(fd) == 0 && unlink(path) == 0);
    static const char ok[] = "cancel-lock ok\n";
    check(write(1, ok, sizeof(ok) - 1) == sizeof(ok) - 1);
    _Exit(0);
}

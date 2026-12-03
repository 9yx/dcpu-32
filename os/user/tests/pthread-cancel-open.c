#include <errno.h>
#include <fcntl.h>
#include <pthread.h>
#include <sched.h>
#include <stdlib.h>
#include <sys/stat.h>
#include <unistd.h>

#define LINE_TEXT_(line) #line
#define LINE_TEXT(line) LINE_TEXT_(line)
#define check(condition) do { \
    if (!(condition)) { \
        static const char message[] = "cancel open failed at line " LINE_TEXT(__LINE__) "\n"; \
        pthread_setcancelstate(PTHREAD_CANCEL_DISABLE, NULL); \
        write(1, message, sizeof(message) - 1); \
        _Exit(1); \
    } \
} while (0)

enum operation { EARLY_CREAT, OPEN_READER, OPENAT_WRITER };
static int entered[2], directory, cleaned;
static const char fifo[] = "/tmp/cancel-open-fifo";
static const char unexpected[] = "/tmp/cancel-created-file";

static void cleanup(void *arg) {
    (void)arg;
    ++cleaned;
}

static void *opener(void *arg) {
    enum operation operation = *(enum operation *)arg;
    pthread_cleanup_push(cleanup, NULL);
    check(write(entered[1], "x", 1) == 1);
    switch (operation) {
    case EARLY_CREAT:
        check(pthread_cancel(pthread_self()) == 0);
        creat(unexpected, 0600);
        break;
    case OPEN_READER:
        open(fifo, O_RDONLY);
        break;
    case OPENAT_WRITER:
        openat(directory, "cancel-open-fifo", O_WRONLY);
        break;
    }
    check(0);
    pthread_cleanup_pop(0);
    return NULL;
}

void _start(void) {
    check(pipe(entered) == 0);
    check(mkfifo(fifo, 0600) == 0);
    directory = open("/tmp", O_RDONLY | O_DIRECTORY);
    check(directory >= 0);
    int available = dup(0);
    check(available >= 0 && close(available) == 0);

    for (enum operation operation = EARLY_CREAT; operation <= OPENAT_WRITER; ++operation) {
        pthread_t thread;
        check(pthread_create(&thread, NULL, opener, &operation) == 0);
        char byte;
        check(read(entered[0], &byte, 1) == 1);
        if (operation != EARLY_CREAT) {
            for (int turn = 0; turn < 4; ++turn) check(sched_yield() == 0);
            check(pthread_cancel(thread) == 0);
        }
        void *result;
        check(pthread_join(thread, &result) == 0 && result == PTHREAD_CANCELED);
        check(cleaned == operation + 1);
        switch (operation) {
        case EARLY_CREAT:
            check(access(unexpected, F_OK) == -1 && errno == ENOENT);
            break;
        case OPEN_READER:
            check(openat(directory, "cancel-open-fifo", O_WRONLY | O_NONBLOCK) == -1 && errno == ENXIO);
            break;
        case OPENAT_WRITER: {
            int fd = open(fifo, O_RDONLY | O_NONBLOCK);
            check(fd == available && read(fd, &byte, 1) == 0 && close(fd) == 0);
            break;
        }
        }
        check(dup(0) == available && close(available) == 0);
    }
    check(close(directory) == 0 && unlink(fifo) == 0);
    static const char ok[] = "cancel-open ok\n";
    check(write(1, ok, sizeof(ok) - 1) == sizeof(ok) - 1);
    _Exit(0);
}

#include <errno.h>
#include <fcntl.h>
#include <pthread.h>
#include <stdlib.h>
#include <unistd.h>

#define LINE_TEXT_(line) #line
#define LINE_TEXT(line) LINE_TEXT_(line)
#define check(condition) do { \
    if (!(condition)) { \
        static const char message[] = "cancel close failed at line " LINE_TEXT(__LINE__) "\n"; \
        pthread_setcancelstate(PTHREAD_CANCEL_DISABLE, NULL); \
        write(1, message, sizeof(message) - 1); \
        _Exit(1); \
    } \
} while (0)

enum operation { CLOSE, POSIX_CLOSE, DISABLED, EXPLICIT_EXIT, RETURN_FROM_THREAD };
static int file, cleaned, exit_state, cleanup_result, sentinel;
static pthread_key_t key;

static void mark_cleanup(void *arg) {
    (void)arg;
    ++cleaned;
}

static void close_on_exit(void *arg) {
    (void)arg;
    check(pthread_cancel(pthread_self()) == 0);
    cleanup_result = close(file);
    check(pthread_setcancelstate(PTHREAD_CANCEL_DISABLE, &exit_state) == 0);
    ++cleaned;
}

static void *worker(void *arg) {
    enum operation operation = *(enum operation *)arg;
    if (operation == RETURN_FROM_THREAD) {
        check(pthread_setspecific(key, &sentinel) == 0);
        return &sentinel;
    }
    if (operation == EXPLICIT_EXIT) {
        pthread_cleanup_push(close_on_exit, NULL);
        pthread_exit(&sentinel);
        pthread_cleanup_pop(0);
    }

    pthread_cleanup_push(mark_cleanup, NULL);
    if (operation == DISABLED)
        check(pthread_setcancelstate(PTHREAD_CANCEL_DISABLE, NULL) == 0);
    check(pthread_cancel(pthread_self()) == 0);
    switch (operation) {
    case CLOSE: close(file); break;
    case POSIX_CLOSE: posix_close(file, POSIX_CLOSE_RESTART); break;
    case DISABLED:
        check(posix_close(file, 1) == -1 && errno == EINVAL);
        break;
    default: _Exit(2);
    }
    pthread_cleanup_pop(0);
    return &sentinel;
}

void _start(void) {
    const char *path = "/tmp/cancel-close";
    check(pthread_key_create(&key, close_on_exit) == 0);
    for (enum operation operation = CLOSE; operation <= RETURN_FROM_THREAD; ++operation) {
        file = open(path, O_CREAT | O_RDWR, 0600);
        check(file >= 0);
        cleaned = 0;
        exit_state = -1;
        cleanup_result = -1;
        pthread_t thread;
        void *result;
        check(pthread_create(&thread, NULL, worker, &operation) == 0);
        check(pthread_join(thread, &result) == 0);
        if (operation <= POSIX_CLOSE) {
            check(result == PTHREAD_CANCELED && cleaned == 1);
            check(fcntl(file, F_GETFD) >= 0 && close(file) == 0);
        } else {
            check(result == &sentinel);
            check(fcntl(file, F_GETFD) == -1 && errno == EBADF);
            if (operation == DISABLED)
                check(cleaned == 0);
            else
                check(cleaned == 1 && cleanup_result == 0 && exit_state == PTHREAD_CANCEL_DISABLE);
        }
    }
    check(unlink(path) == 0 && pthread_key_delete(key) == 0);
    static const char ok[] = "cancel-close ok\n";
    check(write(1, ok, sizeof(ok) - 1) == sizeof(ok) - 1);
    _Exit(0);
}

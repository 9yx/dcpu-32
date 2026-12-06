#include <fcntl.h>
#include <pthread.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <sys/uio.h>
#include <unistd.h>

#define LINE_TEXT_(line) #line
#define LINE_TEXT(line) LINE_TEXT_(line)
#define check(condition) do { \
    if (!(condition)) { \
        static const char message[] = "cancel positioned failed at line " LINE_TEXT(__LINE__) "\n"; \
        pthread_setcancelstate(PTHREAD_CANCEL_DISABLE, NULL); \
        write(1, message, sizeof(message) - 1); \
        _Exit(1); \
    } \
} while (0)

enum operation { SCALAR_READ, SCALAR_WRITE, VECTOR_READ, VECTOR_WRITE, CANCEL_DISABLED, PRIVATE_MAPPING };
static int file, cleaned;
static char received;

static void cleanup(void *arg) {
    (void)arg;
    ++cleaned;
}

static void *worker(void *arg) {
    enum operation operation = *(enum operation *)arg;
    pthread_cleanup_push(cleanup, NULL);
    if (operation == CANCEL_DISABLED)
        check(pthread_setcancelstate(PTHREAD_CANCEL_DISABLE, NULL) == 0);
    check(pthread_cancel(pthread_self()) == 0);

    char source = 'X';
    struct iovec input = { &received, 1 };
    struct iovec output = { &source, 1 };
    switch (operation) {
    case SCALAR_READ: pread(file, &received, 1, 0); break;
    case SCALAR_WRITE: pwrite(file, &source, 1, 0); break;
    case VECTOR_READ: preadv(file, &input, 1, 0); break;
    case VECTOR_WRITE: pwritev(file, &output, 1, 0); break;
    case CANCEL_DISABLED:
        check(pread(file, &received, 1, 0) == 1 && received == 'A');
        check(pthread_setcancelstate(PTHREAD_CANCEL_ENABLE, NULL) == 0);
        pwrite(file, &source, 1, 0);
        break;
    case PRIVATE_MAPPING: {
        const char *mapping = mmap(NULL, 4096, PROT_READ, MAP_PRIVATE, file, 0);
        check(mapping != MAP_FAILED && mapping[0] == 'A' && mapping[1] == 'B');
        check(munmap((void *)mapping, 4096) == 0);
        received = 'A';
        pthread_testcancel();
        break;
    }
    }
    pthread_cleanup_pop(0);
    return (void *)1;
}

void _start(void) {
    const char *path = "/tmp/cancel-positioned";
    file = open(path, O_CREAT | O_EXCL | O_RDWR, 0600);
    check(file >= 0 && write(file, "AB", 2) == 2);
    for (enum operation operation = SCALAR_READ; operation <= PRIVATE_MAPPING; ++operation) {
        pthread_t thread;
        void *result;
        received = '0';
        check(pthread_create(&thread, NULL, worker, &operation) == 0);
        check(pthread_join(thread, &result) == 0 && result == PTHREAD_CANCELED);
        check(cleaned == operation + 1);
        check(received == (operation == CANCEL_DISABLED || operation == PRIVATE_MAPPING ? 'A' : '0'));
        char contents[2];
        check(pread(file, contents, sizeof contents, 0) == 2 && memcmp(contents, "AB", 2) == 0);
        check(lseek(file, 0, SEEK_CUR) == 2);
    }
    check(close(file) == 0 && unlink(path) == 0);
    static const char ok[] = "cancel-positioned ok\n";
    check(write(1, ok, sizeof(ok) - 1) == sizeof(ok) - 1);
    _Exit(0);
}

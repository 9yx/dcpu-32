#include <fcntl.h>
#include <pthread.h>
#include <stdlib.h>
#include <sys/mman.h>
#include <unistd.h>

#define LINE_TEXT_(line) #line
#define LINE_TEXT(line) LINE_TEXT_(line)
#define check(condition) do { \
    if (!(condition)) { \
        static const char message[] = "cancel sync failed at line " LINE_TEXT(__LINE__) "\n"; \
        pthread_setcancelstate(PTHREAD_CANCEL_DISABLE, NULL); \
        write(1, message, sizeof(message) - 1); \
        _Exit(1); \
    } \
} while (0)

enum operation { FILE_SYNC, DATA_SYNC, MAP_SYNC, MAP_ASYNC, CANCEL_DISABLED };
static int file, cleaned, completed;
static size_t length;
static char *mapping;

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

    switch (operation) {
    case FILE_SYNC: fsync(file); break;
    case DATA_SYNC: fdatasync(file); break;
    case MAP_SYNC: msync(mapping, length, MS_SYNC); break;
    case MAP_ASYNC: msync(mapping, length, MS_ASYNC); break;
    case CANCEL_DISABLED:
        mapping[0] = 'B';
        check(fsync(file) == 0 && fdatasync(file) == 0 && msync(mapping, length, MS_SYNC) == 0);
        completed = 1;
        check(pthread_setcancelstate(PTHREAD_CANCEL_ENABLE, NULL) == 0);
        fsync(file);
        break;
    }
    pthread_cleanup_pop(0);
    return (void *)1;
}

void _start(void) {
    long page = sysconf(_SC_PAGESIZE);
    check(page > 0);
    length = (size_t)page;
    const char *path = "/tmp/cancel-sync";
    file = open(path, O_CREAT | O_EXCL | O_RDWR, 0600);
    check(file >= 0 && ftruncate(file, length) == 0);
    mapping = mmap(NULL, length, PROT_READ | PROT_WRITE, MAP_SHARED, file, 0);
    check(mapping != MAP_FAILED);
    mapping[0] = 'A';

    for (enum operation operation = FILE_SYNC; operation <= CANCEL_DISABLED; ++operation) {
        pthread_t thread;
        void *result;
        check(pthread_create(&thread, NULL, worker, &operation) == 0);
        check(pthread_join(thread, &result) == 0 && result == PTHREAD_CANCELED);
        check(cleaned == operation + 1);
        check(completed == (operation == CANCEL_DISABLED));
    }
    char byte;
    check(pread(file, &byte, 1, 0) == 1 && byte == 'B');
    check(munmap(mapping, length) == 0 && close(file) == 0 && unlink(path) == 0);
    static const char ok[] = "cancel-sync ok\n";
    check(write(1, ok, sizeof(ok) - 1) == sizeof(ok) - 1);
    _Exit(0);
}

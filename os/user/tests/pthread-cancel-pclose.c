#include <errno.h>
#include <fcntl.h>
#include <pthread.h>
#include <sched.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <sys/stat.h>
#include <sys/wait.h>
#include <unistd.h>
#include <wchar.h>

#define TEXT_(n) #n
#define TEXT(n) TEXT_(n)
#define check(condition) do { \
    if (!(condition)) { \
        static const char message[] = "cancel-pclose failed at line " TEXT(__LINE__) "\n"; \
        write(2, message, sizeof(message) - 1); \
        _Exit(99); \
    } \
} while (0)

enum operation { PIPE_CLOSE, FILE_CLOSE, REOPEN };
struct request { FILE *file; enum operation op; };

static void *closer(void *arg) {
    struct request *request = arg;
    switch (request->op) {
    case PIPE_CLOSE: pclose(request->file); break;
    case FILE_CLOSE: fclose(request->file); break;
    case REOPEN: freopen("/tmp/unexpected-reopen", "w", request->file); break;
    }
    check(0 && "close returned before cancellation");
    return NULL;
}

static void check_close(enum operation op) {
    const char *fifo = "/tmp/pclose-ready";
    check(mkfifo(fifo, 0600) == 0);
    struct request request = {popen("true >/tmp/pclose-ready; read value; exit 23", "r"), op};
    check(request.file != NULL);
    int ready = open(fifo, O_RDONLY);
    char byte;
    check(ready >= 0 && read(ready, &byte, 1) == 0);
    check(close(ready) == 0 && unlink(fifo) == 0);
    int descriptor = fileno(request.file);
    uintptr_t slot = (uintptr_t)request.file;
    check(descriptor >= 0);
    pthread_t thread;
    check(pthread_create(&thread, NULL, closer, &request) == 0);
    // The shell cannot exit until it sees input or the writer closes.
    while (fcntl(descriptor, F_GETFD) >= 0) sched_yield();
    check(errno == EBADF && waitpid(-1, NULL, WNOHANG) == 0);
    check(pthread_cancel(thread) == 0);
    void *result;
    check(pthread_join(thread, &result) == 0 && result == PTHREAD_CANCELED);

    // Open the same slot and exercise its lock before checking the wait result.
    FILE *next = tmpfile();
    check(next != NULL && (uintptr_t)next == slot && fclose(next) == 0);
    check(waitpid(-1, NULL, WNOHANG) == -1 && errno == ECHILD);
    check(access("/tmp/unexpected-reopen", F_OK) == -1 && errno == ENOENT);
}

static void arrive(pthread_barrier_t *barrier) {
    int result = pthread_barrier_wait(barrier);
    check(result == 0 || result == PTHREAD_BARRIER_SERIAL_THREAD);
}

static void *concurrent_pipe(void *argument) {
    pthread_barrier_t *barrier = argument;
    arrive(barrier);
    FILE *stream = popen("while read line; do :; done", "w");
    check(stream != NULL);
    arrive(barrier);
    check(fwide(stream, 1) < 0);
    check(pclose(stream) == 0);
    return NULL;
}

static void check_concurrent_pipes(void) {
    pthread_barrier_t barrier;
    pthread_t first, second;
    check(pthread_barrier_init(&barrier, NULL, 2) == 0);
    check(pthread_create(&first, NULL, concurrent_pipe, &barrier) == 0);
    check(pthread_create(&second, NULL, concurrent_pipe, &barrier) == 0);
    check(pthread_join(first, NULL) == 0 && pthread_join(second, NULL) == 0);
    check(pthread_barrier_destroy(&barrier) == 0);
}

void _start(void) {
    check_concurrent_pipes();
    int input[2];
    check(pipe(input) == 0 && dup2(input[0], STDIN_FILENO) == STDIN_FILENO);
    check(close(input[0]) == 0);
    check_close(PIPE_CLOSE);
    check_close(FILE_CLOSE);
    check_close(REOPEN);
    check(close(input[1]) == 0 && close(STDIN_FILENO) == 0);
    FILE *file = popen("exit 37", "r");
    check(file != NULL && fwide(file, 0) < 0 && pclose(file) == (37 << 8));
    static const char ok[] = "cancel-pclose ok\n";
    check(write(1, ok, sizeof(ok) - 1) == sizeof(ok) - 1);
    _Exit(0);
}

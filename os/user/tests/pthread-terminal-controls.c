#include <pthread.h>
#include <sched.h>
#include <stdatomic.h>
#include <stdlib.h>
#include <termios.h>
#include <unistd.h>

#define LINE_TEXT_(line) #line
#define LINE_TEXT(line) LINE_TEXT_(line)
#define check(condition) do { \
    if (!(condition)) { \
        static const char message[] = "terminal controls failed at line " LINE_TEXT(__LINE__) "\n"; \
        tcflow(STDOUT_FILENO, TCOON); \
        write(STDOUT_FILENO, message, sizeof(message) - 1); \
        _Exit(1); \
    } \
} while (0)

static atomic_int writing, written;

static void *configure_terminal(void *arg) {
    int fd = *(const int *)arg;
    struct termios original, changed, observed;
    struct winsize size, resized = { .ws_row = 31, .ws_col = 97 }, window;
    if (tcgetattr(fd, &original) != 0 || tcgetwinsize(fd, &size) != 0)
        return NULL;
    changed = original;
    changed.c_lflag ^= ECHO;
    if (tcsetattr(fd, TCSANOW, &changed) != 0
        || tcgetattr(fd, &observed) != 0 || observed.c_lflag != changed.c_lflag
        || tcsetattr(fd, TCSANOW, &original) != 0)
        return NULL;
    if (tcsetwinsize(fd, &resized) != 0 || tcgetwinsize(fd, &window) != 0
        || window.ws_row != resized.ws_row || window.ws_col != resized.ws_col
        || tcsetwinsize(fd, &size) != 0)
        return NULL;
    return tcsendbreak(fd, 0) == 0 && tcflush(fd, TCIOFLUSH) == 0
        && tcflow(fd, TCOOFF) == 0 ? arg : NULL;
}

static void *write_console(void *arg) {
    int fd = *(const int *)arg;
    atomic_store(&writing, 1);
    int status = write(fd, "held\n", 5) == 5;
    atomic_store(&written, 1);
    return status ? arg : NULL;
}

static void *resume_terminal(void *arg) {
    return tcflow(*(const int *)arg, TCOON) == 0 ? arg : NULL;
}

void _start(void) {
    struct sched_param priority = { .sched_priority = 1 };
    check(sched_setscheduler(0, SCHED_FIFO, &priority) == SCHED_OTHER);
    pthread_attr_t attr;
    check(pthread_attr_init(&attr) == 0);
    check(pthread_attr_setinheritsched(&attr, PTHREAD_EXPLICIT_SCHED) == 0);
    check(pthread_attr_setschedpolicy(&attr, SCHED_FIFO) == 0);
    priority.sched_priority = 2;
    check(pthread_attr_setschedparam(&attr, &priority) == 0);

    int fd = STDOUT_FILENO;
    pthread_t controller, writer;
    void *result;
    check(pthread_create(&controller, &attr, configure_terminal, &fd) == 0);
    check(pthread_join(controller, &result) == 0 && result == &fd);
    check(pthread_create(&writer, &attr, write_console, &fd) == 0);
    check(atomic_load(&writing) && !atomic_load(&written));
    check(pthread_create(&controller, &attr, resume_terminal, &fd) == 0);
    check(pthread_join(controller, &result) == 0 && result == &fd);
    check(pthread_join(writer, &result) == 0 && result == &fd);
    check(atomic_load(&written) && pthread_attr_destroy(&attr) == 0);

    static const char ok[] = "terminal-controls ok\n";
    check(write(fd, ok, sizeof(ok) - 1) == sizeof(ok) - 1);
    _Exit(0);
}

#include <errno.h>
#include <fcntl.h>
#include <pthread.h>
#include <sched.h>
#include <stdlib.h>
#include <sys/uio.h>
#include <termios.h>
#include <unistd.h>

#define LINE_TEXT_(line) #line
#define LINE_TEXT(line) LINE_TEXT_(line)
#define check(condition) do { \
    if (!(condition)) { \
        static const char message[] = "pty-deferred failed at line " LINE_TEXT(__LINE__) "\n"; \
        write(1, message, sizeof(message) - 1); \
        _Exit(1); \
    } \
} while (0)

static int slave, entered[2];

static void *read_terminal(void *arg) {
    int eof = *(int *)arg;
    char bytes[2] = {0, 0};
    struct iovec vec[] = {
        { .iov_base = &bytes[0], .iov_len = 1 },
        { .iov_base = &bytes[1], .iov_len = 1 },
    };
    check(write(entered[1], "r", 1) == 1);
    if (eof) {
        check(read(slave, bytes, sizeof(bytes)) == 0);
    } else {
        check(readv(slave, vec, 2) == 2);
        check(bytes[0] == 'X' && bytes[1] == '\n');
    }
    return arg;
}

static void *send_to_master(void *arg) {
    int flow = *(int *)arg;
    check(write(entered[1], "w", 1) == 1);
    check(flow ? tcflow(slave, TCIOFF) == 0 : write(slave, "Y", 1) == 1);
    return arg;
}

void _start(void) {
    int master = posix_openpt(O_RDWR | O_NOCTTY);
    check(master >= 0);
    check(grantpt(master) == 0 && unlockpt(master) == 0);
    const char *name = ptsname(master);
    check(name != NULL);
    slave = open(name, O_RDWR | O_NOCTTY);
    check(slave >= 0 && pipe(entered) == 0);

    struct termios attrs;
    check(tcgetattr(slave, &attrs) == 0);
    attrs.c_lflag = ICANON;
    check(tcsetattr(slave, TCSANOW, &attrs) == 0);

    pthread_attr_t sporadic;
    struct sched_param params = {
        .sched_priority = 9,
        .sched_ss_low_priority = 2,
        .sched_ss_repl_period = { .tv_nsec = 20000000 },
        .sched_ss_init_budget = { .tv_nsec = 2000000 },
        .sched_ss_max_repl = 4,
    };
    check(pthread_attr_init(&sporadic) == 0);
    check(pthread_attr_setschedpolicy(&sporadic, SCHED_SPORADIC) == 0);
    check(pthread_attr_setschedparam(&sporadic, &params) == 0);
    check(pthread_attr_setinheritsched(&sporadic, PTHREAD_EXPLICIT_SCHED) == 0);

    int line = 0;
    pthread_t canceled;
    check(pthread_create(&canceled, &sporadic, read_terminal, &line) == 0);
    char entered_byte;
    check(read(entered[0], &entered_byte, 1) == 1 && entered_byte == 'r');
    check(pthread_cancel(canceled) == 0);
    void *result;
    check(pthread_join(canceled, &result) == 0 && result == PTHREAD_CANCELED);

    for (int eof = 0; eof <= 1; ++eof) {
        pthread_t reader;
        check(pthread_create(&reader, &sporadic, read_terminal, &eof) == 0);
        check(read(entered[0], &entered_byte, 1) == 1 && entered_byte == 'r');
        if (eof) {
            char marker = attrs.c_cc[VEOF];
            check(write(master, &marker, 1) == 1);
        } else {
            check(write(master, "X\n", 2) == 2);
        }
        check(pthread_join(reader, &result) == 0 && result == &eof);
    }
    check(fcntl(slave, F_SETFL, O_NONBLOCK) == 0);
    char byte;
    check(read(slave, &byte, 1) == -1 && errno == EAGAIN);
    check(fcntl(slave, F_SETFL, 0) == 0);
    check(tcflow(slave, TCOOFF) == 0);
    int flow = 0;
    pthread_t writer;
    check(pthread_create(&writer, &sporadic, send_to_master, &flow) == 0);
    check(read(entered[0], &entered_byte, 1) == 1 && entered_byte == 'w');
    check(tcflow(slave, TCOON) == 0);
    check(pthread_join(writer, &result) == 0 && result == &flow);
    check(read(master, &byte, 1) == 1 && byte == 'Y');

    char block[256];
    for (unsigned i = 0; i < sizeof(block); ++i) block[i] = 'Z';
    check(fcntl(slave, F_SETFL, O_NONBLOCK) == 0);
    unsigned queued = 0;
    while (write(slave, block, sizeof(block)) == (ssize_t)sizeof(block)) {
        queued += sizeof(block);
        check(queued <= 8192);
    }
    check(queued != 0 && errno == EAGAIN);
    check(fcntl(slave, F_SETFL, 0) == 0);
    flow = 1;
    check(pthread_create(&writer, &sporadic, send_to_master, &flow) == 0);
    check(read(entered[0], &entered_byte, 1) == 1 && entered_byte == 'w');
    check(read(master, block, sizeof(block)) == (ssize_t)sizeof(block));
    check(pthread_join(writer, &result) == 0 && result == &flow);
    for (unsigned remaining = queued - sizeof(block); remaining != 0; remaining -= sizeof(block)) {
        check(read(master, block, sizeof(block)) == (ssize_t)sizeof(block));
    }
    check(read(master, &byte, 1) == 1 && byte == (char)attrs.c_cc[VSTOP]);
    check(pthread_attr_destroy(&sporadic) == 0);
    check(close(entered[0]) == 0 && close(entered[1]) == 0);
    check(close(slave) == 0 && close(master) == 0);
    static const char ok[] = "pthread-pty-deferred ok\n";
    check(write(1, ok, sizeof(ok) - 1) == sizeof(ok) - 1);
    _Exit(0);
}

#include <poll.h>
#include <sched.h>
#include <signal.h>
#include <stdlib.h>
#include <sys/wait.h>
#include <termios.h>
#include <unistd.h>

#define LINE_TEXT_(line) #line
#define LINE_TEXT(line) LINE_TEXT_(line)
#define check(condition) do { \
    if (!(condition)) { \
        static const char message[] = "console job failed at line " LINE_TEXT(__LINE__) "\n"; \
        tcflow(STDOUT_FILENO, TCOON); \
        write(STDOUT_FILENO, message, sizeof(message) - 1); \
        _Exit(1); \
    } \
} while (0)

enum operation { DRAIN, FLUSH, WRITE };

static pid_t start_job(enum operation operation, const struct termios *attrs) {
    int start[2], ready[2];
    check(pipe(start) == 0 && pipe(ready) == 0);
    pid_t job = fork();
    check(job >= 0);
    if (job == 0) {
        struct sched_param priority = { .sched_priority = 2 };
        check(sched_setscheduler(0, SCHED_FIFO, &priority) >= 0);
        check(signal(SIGTTOU, SIG_DFL) != SIG_ERR);
        check(close(start[1]) == 0 && close(ready[0]) == 0);
        char byte;
        check(read(start[0], &byte, 1) == 1 && write(ready[1], "r", 1) == 1);
        switch (operation) {
        case DRAIN:
            check(tcdrain(STDOUT_FILENO) == 0);
            break;
        case FLUSH:
            check(tcsetattr(STDOUT_FILENO, TCSAFLUSH, attrs) == 0);
            break;
        case WRITE:
            check(write(STDOUT_FILENO, "job wrote\n", 10) == 10);
            break;
        }
        _Exit(0);
    }

    check(close(start[0]) == 0 && close(ready[1]) == 0);
    check(setpgid(job, job) == 0 && tcsetpgrp(STDOUT_FILENO, job) == 0);
    check(write(start[1], "g", 1) == 1 && close(start[1]) == 0);
    char byte;
    check(read(ready[0], &byte, 1) == 1 && close(ready[0]) == 0);
    int status;
    check(waitpid(job, &status, WNOHANG | WUNTRACED) == 0);
    return job;
}

void _start(void) {
    struct sched_param priority = { .sched_priority = 1 };
    check(sched_setscheduler(0, SCHED_FIFO, &priority) == SCHED_OTHER);
    check(signal(SIGTTOU, SIG_IGN) != SIG_ERR);
    pid_t shell = getpgrp();
    struct termios before, after, seen;
    check(tcgetattr(STDIN_FILENO, &before) == 0);
    before.c_lflag |= TOSTOP;
    check(tcsetattr(STDIN_FILENO, TCSANOW, &before) == 0);
    after = before;
    after.c_lflag &= ~ECHO;

    check(tcflow(STDOUT_FILENO, TCOOFF) == 0);
    char line[2];
    check(read(STDIN_FILENO, line, sizeof(line)) == 2 && line[0] == 'A' && line[1] == '\n');
    pid_t jobs[] = { start_job(DRAIN, NULL), start_job(FLUSH, &after), start_job(WRITE, NULL) };
    check(tcsetpgrp(STDOUT_FILENO, shell) == 0 && tcflow(STDOUT_FILENO, TCOON) == 0);

    int status;
    for (unsigned i = 0; i < sizeof jobs / sizeof jobs[0]; i++) {
        check(waitpid(jobs[i], &status, WUNTRACED) == jobs[i] && WIFSTOPPED(status) && WSTOPSIG(status) == SIGTTOU);
    }
    check(tcgetattr(STDIN_FILENO, &seen) == 0 && (seen.c_lflag & ECHO));
    struct pollfd input = { .fd = STDIN_FILENO, .events = POLLIN };
    check(poll(&input, 1, 0) == 1 && (input.revents & POLLIN));

    for (unsigned i = 0; i < sizeof jobs / sizeof jobs[0]; i++) {
        check(tcsetpgrp(STDOUT_FILENO, jobs[i]) == 0 && kill(jobs[i], SIGCONT) == 0);
        check(waitpid(jobs[i], &status, 0) == jobs[i] && WIFEXITED(status) && WEXITSTATUS(status) == 0);
    }
    check(tcsetpgrp(STDOUT_FILENO, shell) == 0);
    check(tcgetattr(STDIN_FILENO, &seen) == 0 && !(seen.c_lflag & ECHO));
    check(poll(&input, 1, 0) == 0);

    after.c_lflag &= ~TOSTOP;
    check(tcsetattr(STDIN_FILENO, TCSANOW, &after) == 0);
    check(tcflow(STDOUT_FILENO, TCOOFF) == 0);
    pid_t unguarded = start_job(WRITE, NULL);
    check(tcsetpgrp(STDOUT_FILENO, shell) == 0 && tcflow(STDOUT_FILENO, TCOON) == 0);
    check(waitpid(unguarded, &status, WUNTRACED) == unguarded && WIFEXITED(status) && WEXITSTATUS(status) == 0);

    static const char ok[] = "console-job ok\n";
    check(write(STDOUT_FILENO, ok, sizeof(ok) - 1) == sizeof(ok) - 1);
    _Exit(0);
}

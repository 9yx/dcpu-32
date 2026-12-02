#include <pthread.h>
#include <sched.h>
#include <stdlib.h>
#include <sys/wait.h>
#include <unistd.h>

static int normal[3], quick[3], phase, report;

static void check(int ok) { if (!ok) _Exit(99); }
static void n0(void) { ++normal[0]; }
static void n1(void) { ++normal[1]; }
static void n2(void) { ++normal[2]; }
static void q0(void) { ++quick[0]; }
static void q1(void) { ++quick[1]; }
static void q2(void) { ++quick[2]; }

static void *register_handlers(void *arg) {
    void (*ns[])(void) = {n0, n1, n2};
    void (*qs[])(void) = {q0, q1, q2};
    int index = *(int *)arg;
    for (int i = 0; i < 10; ++i) {
        check(atexit(ns[index]) == 0 && at_quick_exit(qs[index]) == 0);
        sched_yield();
    }
    return 0;
}

static void nested(void) {
    for (int i = 0; i < 3; ++i) check(normal[i] == 0 && quick[i] == 0);
    check(phase == 1);
    phase = 2;
}

static void normal_top(void) { phase = 1; check(atexit(nested) == 0); }
static void quick_top(void) { phase = 1; check(at_quick_exit(nested) == 0); }
static void normal_bottom(void) {
    check(phase == 2);
    for (int i = 0; i < 3; ++i) check(normal[i] == 10 && quick[i] == 0);
    check(write(report, "N", 1) == 1);
}
static void quick_bottom(void) {
    check(phase == 2);
    for (int i = 0; i < 3; ++i) check(quick[i] == 10 && normal[i] == 0);
    check(write(report, "Q", 1) == 1);
}

void _start(void) {
    int ids[] = {0, 1, 2};
    pthread_t workers[3];
    check(atexit(normal_bottom) == 0 && at_quick_exit(quick_bottom) == 0);
    for (int i = 0; i < 3; ++i)
        check(pthread_create(&workers[i], 0, register_handlers, &ids[i]) == 0);
    for (int i = 0; i < 3; ++i) check(pthread_join(workers[i], 0) == 0);
    check(atexit(normal_top) == 0 && at_quick_exit(quick_top) == 0);
    check(atexit(nested) != 0 && at_quick_exit(nested) != 0);
    for (int fast = 0; fast <= 1; ++fast) {
        int fds[2];
        check(pipe(fds) == 0);
        report = fds[1];
        pid_t child = fork();
        check(child >= 0);
        if (!child) {
            if (fast) quick_exit(12);
            exit(11);
        }
        check(close(report) == 0);
        int status;
        check(waitpid(child, &status, 0) == child && WIFEXITED(status) && WEXITSTATUS(status) == 11 + fast);
        char marker;
        check(read(fds[0], &marker, 1) == 1 && marker == (fast ? 'Q' : 'N'));
        check(close(fds[0]) == 0);
    }
    write(1, "termination ok\n", 15);
    _Exit(0);
}

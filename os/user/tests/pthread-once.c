#include <pthread.h>
#include <sched.h>
#include <stdlib.h>
#include <sys/wait.h>
#include <unistd.h>

static pthread_once_t once = PTHREAD_ONCE_INIT, retry = PTHREAD_ONCE_INIT;
static pthread_once_t inherited = PTHREAD_ONCE_INIT;
static int runs, tries, entered[2], resume[2];

static void check(int ok) { if (!ok) _Exit(99); }
static void initialize(void) { ++runs; sched_yield(); }
static void *worker(void *arg) {
    check(pthread_once(&once, initialize) == 0 && runs == 1);
    return arg;
}
static void leave_once(void) {
    if (++tries == 1) pthread_exit(&tries);
}
static void *leaving(void *arg) {
    check(pthread_once(&retry, leave_once) == 0);
    return arg;
}
static void blocked(void) {
    char c;
    check(write(entered[1], "I", 1) == 1);
    check(read(resume[0], &c, 1) == 1);
}
static void *block_thread(void *arg) {
    check(pthread_once(&inherited, blocked) == 0);
    return arg;
}
static pthread_once_t surviving = PTHREAD_ONCE_INIT;
static pid_t nested_pid;
static pthread_t nested_worker;
static int nested_runs;

static void duplicate(void) { _Exit(98); }
static void *join_survivor(void *arg) {
    check(write(entered[1], "S", 1) == 1);
    check(pthread_once(&surviving, duplicate) == 0 && nested_runs == 1);
    return arg;
}
static void fork_inside(void) {
    ++nested_runs;
    nested_pid = fork();
    check(nested_pid >= 0);
    if (!nested_pid) {
        char c;
        check(pthread_create(&nested_worker, 0, join_survivor, 0) == 0);
        check(read(entered[0], &c, 1) == 1);
        sched_yield();
    }
}

void _start(void) {
    pthread_t workers[3];
    for (int i = 0; i < 3; ++i) check(pthread_create(&workers[i], 0, worker, 0) == 0);
    for (int i = 0; i < 3; ++i) check(pthread_join(workers[i], 0) == 0);
    check(pthread_once(&once, initialize) == 0 && runs == 1);
    check(pthread_create(workers, 0, leaving, 0) == 0);
    void *result;
    check(pthread_join(workers[0], &result) == 0 && result == &tries);
    check(pthread_once(&retry, leave_once) == 0 && tries == 2);
    check(pipe(entered) == 0 && pipe(resume) == 0);
    check(pthread_create(workers, 0, block_thread, 0) == 0);
    char c;
    check(read(entered[0], &c, 1) == 1);
    pid_t pid = fork();
    check(pid >= 0);
    if (!pid) {
        check(pthread_once(&once, initialize) == 0 && runs == 1);
        check(pthread_once(&inherited, initialize) == 0 && runs == 2);
        _Exit(0);
    }
    int status;
    check(waitpid(pid, &status, 0) == pid && status == 0);
    check(write(resume[1], "R", 1) == 1 && pthread_join(workers[0], 0) == 0);
    check(pthread_once(&surviving, fork_inside) == 0);
    if (!nested_pid) { check(pthread_join(nested_worker, 0) == 0); _Exit(0); }
    check(waitpid(nested_pid, &status, 0) == nested_pid && status == 0);
    write(1, "once ok\n", 8);
    _Exit(0);
}

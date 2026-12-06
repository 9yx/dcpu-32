#include <errno.h>
#include <fcntl.h>
#include <limits.h>
#include <stdatomic.h>
#include <pthread.h>
#include <poll.h>
#include <stdlib.h>
#include <sys/wait.h>
#include <unistd.h>

static void check(int ok) { if (!ok) _Exit(99); }
static pthread_mutex_t gate = PTHREAD_MUTEX_INITIALIZER;
static atomic_int finished, stop, round_robin_started[2];

static void *peer(void *arg) {
    check(pthread_mutex_lock(&gate) == 0);
    atomic_store(&finished, 1);
    check(pthread_mutex_unlock(&gate) == 0);
    return arg;
}

static void *competitor(void *arg) {
    while (!atomic_load(&stop)) {}
    return arg;
}

static void *round_robin_peer(void *arg) {
    unsigned index = (unsigned)(size_t)arg;
    struct sched_param param;
    int policy;
    check(pthread_getschedparam(pthread_self(), &policy, &param) == 0);
    check(policy == SCHED_RR && param.sched_priority == 12);
    atomic_store(&round_robin_started[index], 1);
    while (!atomic_load(&round_robin_started[1 - index])) {}
    return arg;
}

static void realtime(void) {
    pthread_attr_t attr;
    struct sched_param param = {10};
    pthread_t tid;
    int policy;
    check(sched_get_priority_min(SCHED_FIFO) == 1 && sched_get_priority_max(SCHED_RR) >= 32);
    check(pthread_attr_init(&attr) == 0);
    check(pthread_attr_setinheritsched(&attr, PTHREAD_EXPLICIT_SCHED) == 0);
    check(pthread_attr_setschedpolicy(&attr, SCHED_FIFO) == 0);
    check(pthread_attr_setschedparam(&attr, &param) == 0);
    check(pthread_mutex_lock(&gate) == 0);
    check(pthread_create(&tid, &attr, peer, 0) == 0);
    check(sched_setscheduler(0, SCHED_FIFO, &param) == SCHED_OTHER);
    check(pthread_getschedparam(tid, &policy, &param) == 0 && policy == SCHED_FIFO && param.sched_priority == 10);
    check(pthread_mutex_unlock(&gate) == 0);
    check(atomic_load(&finished) == 0);
    check(sched_yield() == 0);
    check(atomic_load(&finished) == 1);
    check(pthread_join(tid, 0) == 0);

    param.sched_priority = 9;
    check(pthread_attr_setschedparam(&attr, &param) == 0);
    check(pthread_create(&tid, &attr, competitor, 0) == 0);
    int fd = open("/tmp/realtime-scheduling", O_CREAT | O_RDWR, 0600);
    check(fd >= 0);
    check(write(fd, "9P", 2) == 2 && lseek(fd, 0, SEEK_SET) == 0);
    char bytes[2];
    check(read(fd, bytes, sizeof(bytes)) == 2 && bytes[0] == '9' && bytes[1] == 'P');
    check(close(fd) == 0 && unlink("/tmp/realtime-scheduling") == 0);
    int pipefd[2];
    check(pipe(pipefd) == 0);
    struct pollfd watch = {pipefd[0], POLLIN, 0};
    check(poll(&watch, 1, 5) == 0 && watch.revents == 0);
    check(close(pipefd[0]) == 0 && close(pipefd[1]) == 0);
    atomic_store(&stop, 1);
    check(pthread_join(tid, 0) == 0);
    check(pthread_attr_destroy(&attr) == 0);

    param.sched_priority = 12;
    check(sched_setscheduler(0, SCHED_RR, &param) == SCHED_FIFO);
    check(sched_getscheduler(0) == SCHED_RR);
    struct timespec quantum;
    check(sched_rr_get_interval(0, &quantum) == 0 && quantum.tv_sec == 0 && quantum.tv_nsec == 10000000);
    param.sched_priority = 13;
    check(sched_setscheduler(0, SCHED_FIFO, &param) == SCHED_RR);
    check(pthread_attr_init(&attr) == 0);
    check(pthread_attr_setinheritsched(&attr, PTHREAD_EXPLICIT_SCHED) == 0);
    check(pthread_attr_setschedpolicy(&attr, SCHED_RR) == 0);
    param.sched_priority = 12;
    check(pthread_attr_setschedparam(&attr, &param) == 0);
    pthread_t rr[2];
    for (size_t i = 0; i < 2; ++i)
        check(pthread_create(&rr[i], &attr, round_robin_peer, (void *)i) == 0);
    check(pthread_attr_destroy(&attr) == 0);
    for (size_t i = 0; i < 2; ++i)
        check(pthread_join(rr[i], 0) == 0);

    param.sched_priority = 0;
    check(sched_setscheduler(0, SCHED_OTHER, &param) == SCHED_FIFO);
}

static void *worker(void *arg) {
    struct sched_param param = {-1};
    int policy = -1;
    check(pthread_getschedparam(pthread_self(), &policy, &param) == 0);
    check(policy == SCHED_OTHER && param.sched_priority == 0);
    check(pthread_mutex_lock(&gate) == 0);
    check(pthread_mutex_unlock(&gate) == 0);
    return arg;
}

static void *check_start_policy(void *arg) {
    const int expected = *(const int *)arg;
    struct sched_param actual;
    int policy;
    check(pthread_getschedparam(pthread_self(), &policy, &actual) == 0);
    check(policy == expected);
    if (expected == SCHED_SPORADIC) {
        check(actual.sched_priority == 9 && actual.sched_ss_low_priority == 2);
        check(actual.sched_ss_repl_period.tv_nsec == 20000000);
        check(actual.sched_ss_init_budget.tv_nsec == 2000000 && actual.sched_ss_max_repl == SS_REPL_MAX);
    }
    return arg;
}

static void sporadic_start(void) {
    static _Alignas(16) unsigned char caller_stack[64 * 1024];
    pthread_attr_t attr;
    pthread_t tid;
    int sporadic = SCHED_SPORADIC, ordinary = SCHED_OTHER;
    struct sched_param params = {
        .sched_priority = 9,
        .sched_ss_low_priority = 2,
        .sched_ss_repl_period = { .tv_nsec = 20000000 },
        .sched_ss_init_budget = { .tv_nsec = 2000000 },
        .sched_ss_max_repl = SS_REPL_MAX,
    };
    check(sysconf(_SC_SS_REPL_MAX) == SS_REPL_MAX);
    check(pthread_attr_init(&attr) == 0);
    check(pthread_attr_setschedpolicy(&attr, SCHED_SPORADIC) == 0);
    check(pthread_attr_setinheritsched(&attr, PTHREAD_EXPLICIT_SCHED) == 0);
    check(pthread_create(&tid, &attr, check_start_policy, &sporadic) == EINVAL);
    check(pthread_attr_setschedparam(&attr, &params) == 0);
    params.sched_ss_max_repl++;
    check(pthread_attr_setschedparam(&attr, &params) == EINVAL);
    check(pthread_attr_getschedparam(&attr, &params) == 0 && params.sched_ss_max_repl == SS_REPL_MAX);
    check(pthread_create(&tid, &attr, check_start_policy, &sporadic) == 0);
    check(pthread_join(tid, 0) == 0);
    check(pthread_attr_setstack(&attr, caller_stack, sizeof(caller_stack)) == 0);
    check(pthread_create(&tid, &attr, check_start_policy, &sporadic) == 0);
    check(pthread_join(tid, 0) == 0);
    check(pthread_attr_setinheritsched(&attr, PTHREAD_INHERIT_SCHED) == 0);
    check(pthread_create(&tid, &attr, check_start_policy, &ordinary) == 0);
    check(pthread_join(tid, 0) == 0);
    check(pthread_attr_setinheritsched(&attr, PTHREAD_EXPLICIT_SCHED) == 0);
    pid_t child = fork();
    check(child >= 0);
    if (!child) {
        check(setuid(2000) == 0);
        check(pthread_create(&tid, &attr, check_start_policy, &sporadic) == EPERM);
        _Exit(0);
    }
    int status;
    check(waitpid(child, &status, 0) == child && status == 0);
    check(pthread_attr_destroy(&attr) == 0);
}

struct fork_schedule {
    int process_policy;
    int worker_policy;
};

static void *fork_with_process_schedule(void *argument) {
    const struct fork_schedule *expected = argument;
    struct sched_param param;
    int policy;
    check(pthread_getschedparam(pthread_self(), &policy, &param) == 0);
    check(policy == expected->worker_policy && param.sched_priority == 7);
    int barrier[2];
    check(pipe(barrier) == 0);
    pid_t child = fork();
    check(child >= 0);
    if (!child) {
        char byte;
        _Exit(read(barrier[0], &byte, 1) == 1 ? 0 : 1);
    }
    policy = sched_getscheduler(child);
    int parameter_status = sched_getparam(child, &param);
    check(write(barrier[1], "x", 1) == 1);
    int status;
    check(waitpid(child, &status, 0) == child && status == 0);
    check(close(barrier[0]) == 0 && close(barrier[1]) == 0);
    check(policy == expected->process_policy);
    check(parameter_status == 0 && param.sched_priority == 10);
    return 0;
}

static void fork_scheduling(void) {
    struct fork_schedule combinations[] = {{SCHED_FIFO, SCHED_RR}, {SCHED_RR, SCHED_FIFO}};
    struct sched_param process = {10}, worker = {7};
    pthread_attr_t attr;
    check(pthread_attr_init(&attr) == 0);
    check(pthread_attr_setinheritsched(&attr, PTHREAD_EXPLICIT_SCHED) == 0);
    for (size_t i = 0; i < sizeof(combinations) / sizeof(combinations[0]); ++i) {
        check(sched_setscheduler(0, combinations[i].process_policy, &process) >= 0);
        check(pthread_attr_setschedpolicy(&attr, combinations[i].worker_policy) == 0);
        check(pthread_attr_setschedparam(&attr, &worker) == 0);
        pthread_t thread;
        check(pthread_create(&thread, &attr, fork_with_process_schedule, &combinations[i]) == 0);
        check(pthread_join(thread, 0) == 0);
    }
    process.sched_priority = 0;
    check(sched_setscheduler(0, SCHED_OTHER, &process) == SCHED_RR);
    check(pthread_attr_destroy(&attr) == 0);
}

void _start(void) {
    struct sched_param param = {-1};
    check(sched_getscheduler(0) == SCHED_OTHER);
    check(sched_getparam(getpid(), &param) == 0 && param.sched_priority == 0);
    check(sched_get_priority_min(SCHED_OTHER) == 0 && sched_get_priority_max(SCHED_OTHER) == 0);
    check(sched_setscheduler(0, SCHED_OTHER, &param) == SCHED_OTHER);
    check(sched_setparam(0, &param) == 0);
    check(sched_setscheduler(0, SCHED_FIFO, &param) == -1 && errno == EINVAL);
    param.sched_priority = 1;
    check(sched_setparam(0, &param) == -1 && errno == EINVAL);

    struct timespec before, after;
    check(sched_rr_get_interval(0, &before) == 0);
    check(nice(5) == 5);
    check(sched_rr_get_interval(getpid(), &after) == 0);
    check(before.tv_sec == 0 && after.tv_sec == 0);
    check(before.tv_nsec - after.tv_nsec == 2000000);

    pthread_attr_t attr;
    int value;
    check(pthread_attr_init(&attr) == 0);
    check(pthread_attr_getinheritsched(&attr, &value) == 0 && value == PTHREAD_INHERIT_SCHED);
    check(pthread_attr_setinheritsched(&attr, PTHREAD_EXPLICIT_SCHED) == 0);
    check(pthread_attr_getinheritsched(&attr, &value) == 0 && value == PTHREAD_EXPLICIT_SCHED);
    check(pthread_attr_getdetachstate(&attr, &value) == 0 && value == PTHREAD_CREATE_JOINABLE);
    check(pthread_attr_getscope(&attr, &value) == 0 && value == PTHREAD_SCOPE_SYSTEM);
    check(pthread_attr_setscope(&attr, PTHREAD_SCOPE_PROCESS) == ENOTSUP);
    check(pthread_attr_setscope(&attr, PTHREAD_SCOPE_SYSTEM) == 0);
    check(pthread_attr_setschedpolicy(&attr, -1) == EINVAL);
    check(pthread_attr_setschedpolicy(&attr, SCHED_OTHER) == 0);
    check(pthread_attr_getschedpolicy(&attr, &value) == 0 && value == SCHED_OTHER);
    check(pthread_attr_setschedparam(&attr, &param) == EINVAL);
    check(pthread_attr_getschedparam(&attr, &param) == 0 && param.sched_priority == 0);
    check(pthread_attr_setschedparam(&attr, &param) == 0);

    check(pthread_mutex_lock(&gate) == 0);
    pthread_t tid;
    check(pthread_create(&tid, &attr, worker, &gate) == 0);
    check(pthread_attr_destroy(&attr) == 0);
    check(pthread_getschedparam(tid, &value, &param) == 0);
    check(value == SCHED_OTHER && param.sched_priority == 0);
    check(pthread_setschedparam(tid, SCHED_OTHER, &param) == 0);
    check(pthread_setschedparam(tid, SCHED_RR, &param) == EINVAL);
    check(pthread_setschedprio(tid, 0) == 0);
    check(pthread_setschedprio(tid, 1) == EINVAL);
    check(pthread_mutex_unlock(&gate) == 0);
    void *result;
    check(pthread_join(tid, &result) == 0 && result == &gate);
    errno = EBUSY;
    check(pthread_getschedparam(tid, &value, &param) == ESRCH && errno == EBUSY);

    pid_t parent = getpid();
    pid_t child = fork();
    check(child >= 0);
    if (!child) {
        check(sched_getscheduler(parent) == SCHED_OTHER);
        check(setuid(2000) == 0);
        param.sched_priority = 1;
        check(sched_setscheduler(0, SCHED_FIFO, &param) == -1 && errno == EPERM);
        param.sched_priority = 0;
        check(sched_getscheduler(parent) == -1 && errno == EPERM);
        check(sched_setscheduler(parent, SCHED_OTHER, &param) == -1 && errno == EPERM);
        _Exit(0);
    }
    int status;
    check(waitpid(child, &status, 0) == child && status == 0);
    check(sched_getscheduler(child) == -1 && errno == ESRCH);
    realtime();
    sporadic_start();
    fork_scheduling();
    write(1, "scheduling ok\n", 14);
    _Exit(0);
}

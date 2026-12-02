#include <errno.h>
#include <pthread.h>
#include <stdlib.h>
#include <sys/wait.h>
#include <unistd.h>

static void check(int ok) { if (!ok) _Exit(99); }
static pthread_mutex_t gate = PTHREAD_MUTEX_INITIALIZER;

static void *worker(void *arg) {
    struct sched_param param = {-1};
    int policy = -1;
    check(pthread_getschedparam(pthread_self(), &policy, &param) == 0);
    check(policy == SCHED_OTHER && param.sched_priority == 0);
    check(pthread_mutex_lock(&gate) == 0);
    check(pthread_mutex_unlock(&gate) == 0);
    return arg;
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
    check(pthread_attr_setschedpolicy(&attr, SCHED_RR) == ENOTSUP);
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
    check(pthread_setschedparam(tid, SCHED_RR, &param) == ENOTSUP);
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
        check(sched_getscheduler(parent) == -1 && errno == EPERM);
        check(sched_setscheduler(parent, SCHED_OTHER, &param) == -1 && errno == EPERM);
        _Exit(0);
    }
    int status;
    check(waitpid(child, &status, 0) == child && status == 0);
    check(sched_getscheduler(child) == -1 && errno == ESRCH);
    write(1, "scheduling ok\n", 14);
    _Exit(0);
}

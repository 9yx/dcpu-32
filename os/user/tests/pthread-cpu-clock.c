#include <errno.h>
#include <pthread.h>
#include <signal.h>
#include <stdatomic.h>
#include <stdlib.h>
#include <sys/wait.h>
#include <unistd.h>

static void check(int ok) { if (!ok) _Exit(99); }

static pthread_mutex_t hold = PTHREAD_MUTEX_INITIALIZER;
static atomic_int ready;
static timer_t self_timer;

static long long cpu_ns(clockid_t clock) {
    struct timespec time;
    check(clock_gettime(clock, &time) == 0);
    return time.tv_sec * 1000000000LL + time.tv_nsec;
}

static void *spend_cpu(void *arg) {
    const struct sigevent silent = {.sigev_notify = SIGEV_NONE};
    const struct itimerspec budget = {{0, 0}, {0, 2000000}};
    check(timer_create(CLOCK_THREAD_CPUTIME_ID, &silent, &self_timer) == 0);
    check(timer_settime(self_timer, 0, &budget, 0) == 0);
    long long begin = cpu_ns(CLOCK_THREAD_CPUTIME_ID);
    while (cpu_ns(CLOCK_THREAD_CPUTIME_ID) - begin < 5000000) {}
    struct itimerspec remaining;
    check(timer_gettime(self_timer, &remaining) == 0);
    check(remaining.it_value.tv_sec == 0 && remaining.it_value.tv_nsec == 0);
    atomic_store(&ready, 1);
    check(pthread_mutex_lock(&hold) == 0);
    check(pthread_mutex_unlock(&hold) == 0);
    return arg;
}

void _start(void) {
    clockid_t self;
    check(pthread_getcpuclockid(pthread_self(), &self) == 0);
    const struct timespec nap = {0, 1000000};
    check(clock_nanosleep(CLOCK_THREAD_CPUTIME_ID, 0, &nap, 0) == EINVAL);
    check(clock_nanosleep(self, 0, &nap, 0) == EINVAL);
    long long named = cpu_ns(CLOCK_THREAD_CPUTIME_ID);
    check(named <= cpu_ns(self));
    long long before = cpu_ns(CLOCK_PROCESS_CPUTIME_ID);
    check(pthread_mutex_lock(&hold) == 0);
    pthread_t tid;
    check(pthread_create(&tid, 0, spend_cpu, &hold) == 0);
    clockid_t worker;
    check(pthread_getcpuclockid(tid, &worker) == 0 && worker != self);
    struct timespec resolution;
    check(clock_getres(worker, &resolution) == 0 && resolution.tv_sec == 0 && resolution.tv_nsec == 1000);
    check(clock_nanosleep(worker, 0, &nap, 0) == ENOTSUP);
    while (!atomic_load(&ready)) check(nanosleep(&nap, 0) == 0);
    long long worker_time = cpu_ns(worker);
    check(worker_time >= 5000000);
    check(cpu_ns(CLOCK_PROCESS_CPUTIME_ID) - before >= worker_time);
    const struct sigevent silent = {.sigev_notify = SIGEV_NONE};
    const struct itimerspec budget = {{1, 0}, {10, 0}};
    timer_t worker_timer;
    struct itimerspec remaining;
    check(timer_create(worker, &silent, &worker_timer) == 0);
    check(timer_settime(worker_timer, 0, &budget, 0) == 0);
    check(timer_gettime(worker_timer, &remaining) == 0);
    check(remaining.it_value.tv_sec == 10 && remaining.it_value.tv_nsec == 0);
    check(pthread_mutex_unlock(&hold) == 0);
    void *result;
    check(pthread_join(tid, &result) == 0 && result == &hold);
    check(timer_gettime(worker_timer, &remaining) == 0);
    check(remaining.it_value.tv_sec == 0 && remaining.it_value.tv_nsec == 0);
    check(remaining.it_interval.tv_sec == 1);
    check(timer_settime(worker_timer, 0, &budget, 0) == -1 && errno == EINVAL);
    check(timer_delete(worker_timer) == 0 && timer_delete(self_timer) == 0);
    clockid_t untouched = 0;
    errno = EBUSY;
    check(pthread_getcpuclockid(tid, &untouched) == ESRCH && untouched == 0 && errno == EBUSY);
    check(clock_gettime(worker, &resolution) == -1 && errno == EINVAL);
    check(clock_getres(worker, &resolution) == -1 && errno == EINVAL);

    pthread_t parent = pthread_self();
    pid_t pid = fork();
    check(pid >= 0);
    if (!pid) {
        check(pthread_getcpuclockid(parent, &untouched) == ESRCH);
        check(clock_gettime(self, &resolution) == -1 && errno == EINVAL);
        check(pthread_getcpuclockid(pthread_self(), &untouched) == 0);
        check(cpu_ns(untouched) >= 0);
        _Exit(0);
    }
    int status;
    check(waitpid(pid, &status, 0) == pid && status == 0);
    write(1, "cpu-clock ok\n", 13);
    _Exit(0);
}

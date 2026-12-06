#include <errno.h>
#include <pthread.h>
#include <sched.h>
#include <semaphore.h>
#include <signal.h>
#include <stdatomic.h>
#include <stdlib.h>
#include <sys/wait.h>
#include <time.h>
#include <unistd.h>

#define CHECK(expr) do { \
    if (!(expr)) { \
        static const char message[] = "timer thread failed: " #expr "\n"; \
        write(2, message, sizeof message - 1); \
        _Exit(__LINE__); \
    } \
} while (0)

static sem_t delivered;
static sem_t marked;
static pthread_t creator;
static atomic_uint callbacks;
static atomic_uint timer_bitmap;

static void callback(union sigval value) {
    CHECK(value.sival_ptr == &delivered);
    CHECK(!pthread_equal(pthread_self(), creator));
    atomic_fetch_add(&callbacks, 1);
    CHECK(sem_post(&delivered) == 0);
    pthread_exit(NULL);
}

static void wait_callback(sem_t *semaphore) {
    struct timespec deadline;
    CHECK(clock_gettime(CLOCK_REALTIME, &deadline) == 0);
    deadline.tv_sec += 5;
    CHECK(sem_timedwait(semaphore, &deadline) == 0);
}

static void mark_timer(union sigval value) {
    CHECK((unsigned)value.sival_int < 32);
    atomic_fetch_or(&timer_bitmap, 1u << (unsigned)value.sival_int);
    CHECK(sem_post(&marked) == 0);
}

static void check_shared_dispatcher(void) {
    enum { timer_count = 32 };
    timer_t timers[timer_count];
    struct sigevent event = {
        .sigev_notify = SIGEV_THREAD,
        .sigev_notify_function = mark_timer,
    };
    CHECK(sem_init(&marked, 0, 0) == 0);
    for (unsigned i = 0; i < timer_count; ++i) {
        event.sigev_value.sival_int = (int)i;
        CHECK(timer_create(CLOCK_MONOTONIC, &event, &timers[i]) == 0);
    }
    timer_t excess;
    CHECK(timer_create(CLOCK_MONOTONIC, &event, &excess) == -1 && errno == EAGAIN);
    struct itimerspec schedule = { .it_value = { .tv_nsec = 1000000 } };
    for (unsigned i = 0; i < timer_count; ++i) {
        CHECK(timer_settime(timers[i], 0, &schedule, NULL) == 0);
    }
    for (unsigned i = 0; i < timer_count; ++i) {
        wait_callback(&marked);
    }
    CHECK(atomic_load(&timer_bitmap) == 0xffffffffu);
    for (unsigned i = 0; i < timer_count; ++i) {
        CHECK(timer_delete(timers[i]) == 0);
    }
}

void _start(void) {
    CHECK(sem_init(&delivered, 0, 0) == 0);
    creator = pthread_self();
    pthread_attr_t attributes;
    CHECK(pthread_attr_init(&attributes) == 0);
    struct sigevent event = {
        .sigev_notify = SIGEV_THREAD,
        .sigev_value = { .sival_ptr = &delivered },
        .sigev_notify_function = callback,
        .sigev_notify_attributes = &attributes,
    };
    timer_t timer;
    CHECK(timer_create(CLOCK_MONOTONIC, &event, &timer) == 0);
    CHECK(pthread_attr_destroy(&attributes) == 0);
    struct itimerspec schedule = { .it_value = { .tv_nsec = 1000000 } };
    pid_t child = fork();
    CHECK(child >= 0);
    if (child == 0) {
        struct itimerspec state;
        CHECK(timer_gettime(timer, &state) == -1 && errno == EINVAL);
        event.sigev_notify_attributes = NULL;
        creator = pthread_self();
        CHECK(timer_create(CLOCK_MONOTONIC, &event, &timer) == 0);
        CHECK(timer_settime(timer, 0, &schedule, NULL) == 0);
        wait_callback(&delivered);
        CHECK(timer_delete(timer) == 0);
        _Exit(0);
    }
    int status;
    CHECK(waitpid(child, &status, 0) == child && status == 0);
    CHECK(timer_settime(timer, 0, &schedule, NULL) == 0);
    wait_callback(&delivered);
    CHECK(atomic_load(&callbacks) == 1);
    CHECK(timer_delete(timer) == 0);

    event.sigev_notify_attributes = NULL;
    CHECK(timer_create(CLOCK_MONOTONIC, &event, &timer) == 0);
    schedule.it_interval = schedule.it_value;
    CHECK(timer_settime(timer, 0, &schedule, NULL) == 0);
    wait_callback(&delivered);
    wait_callback(&delivered);
    CHECK(atomic_load(&callbacks) >= 3);
    CHECK(timer_delete(timer) == 0);
    check_shared_dispatcher();

    for (unsigned i = 0; i < 40; ++i) {
        CHECK(timer_create(CLOCK_MONOTONIC, &event, &timer) == 0);
        CHECK(sched_yield() == 0);
        CHECK(timer_delete(timer) == 0);
        CHECK(sched_yield() == 0);
    }
    CHECK(write(1, "timer-thread ok\n", 16) == 16);
    _Exit(0);
}

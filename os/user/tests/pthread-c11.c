#include <threads.h>
#include <errno.h>
#include <limits.h>
#include <stdatomic.h>
#include <stdlib.h>
#include <unistd.h>

static void check(int ok) { if (!ok) _Exit(99); }

static once_flag initialize = ONCE_FLAG_INIT;
static tss_t key;
static mtx_t gate;
static cnd_t changed;
static atomic_int destructions;
static atomic_int detached_done;
static int initialized, entered, leaving;
static int payload;
static thrd_t identities[2];

static void setup(void) { ++initialized; }
static void destroy_value(void *value) {
    check(value == &payload);
    atomic_fetch_add(&destructions, 1);
}

static int worker(void *arg) {
    unsigned index = arg != 0;
    call_once(&initialize, setup);
    check(initialized == 1 && tss_get(key) == 0);
    check(tss_set(key, &payload) == thrd_success && tss_get(key) == &payload);
    check(mtx_lock(&gate) == thrd_success);
    identities[index] = thrd_current();
    ++entered;
    check(cnd_broadcast(&changed) == thrd_success);
    while (!leaving) check(cnd_wait(&changed, &gate) == thrd_success);
    check(mtx_unlock(&gate) == thrd_success);
    if (index) thrd_exit(-8123);
    return INT_MIN;
}

static int try_gate(void *unused) {
    (void)unused;
    struct timespec past = {0, 0};
    check(mtx_trylock(&gate) == thrd_busy);
    check(mtx_timedlock(&gate, &past) == thrd_timedout);
    return 0;
}

static int detached(void *unused) {
    (void)unused;
    atomic_store(&detached_done, 1);
    return 0;
}

void _start(void) {
    _Static_assert(TSS_DTOR_ITERATIONS == PTHREAD_DESTRUCTOR_ITERATIONS, "C and POSIX share destructors");
    check(tss_create(&key, destroy_value) == thrd_success);
    check(mtx_init(&gate, mtx_timed) == thrd_success);
    check(cnd_init(&changed) == thrd_success);
    check(mtx_lock(&gate) == thrd_success);
    thrd_t threads[2];
    check(thrd_create(&threads[0], try_gate, 0) == thrd_success);
    check(thrd_join(threads[0], 0) == thrd_success);
    struct timespec past = {0, 0};
    check(cnd_timedwait(&changed, &gate, &past) == thrd_timedout);
    check(thrd_create(&threads[0], worker, 0) == thrd_success);
    check(thrd_create(&threads[1], worker, &payload) == thrd_success);
    while (entered != 2) check(cnd_wait(&changed, &gate) == thrd_success);
    check(thrd_equal(identities[0], threads[0]) && thrd_equal(identities[1], threads[1]));
    check(!thrd_equal(thrd_current(), threads[0]) && tss_get(key) == 0);
    leaving = 1;
    check(cnd_broadcast(&changed) == thrd_success);
    check(mtx_unlock(&gate) == thrd_success);
    int status;
    check(thrd_join(threads[0], &status) == thrd_success && status == INT_MIN);
    check(thrd_join(threads[1], &status) == thrd_success && status == -8123);
    check(initialized == 1 && atomic_load(&destructions) == 2);
    tss_delete(key);

    check(cnd_signal(&changed) == thrd_success);
    cnd_destroy(&changed);
    mtx_destroy(&gate);
    check(mtx_init(&gate, mtx_timed | mtx_recursive) == thrd_success);
    check(mtx_timedlock(&gate, &past) == thrd_success);
    check(mtx_trylock(&gate) == thrd_success);
    check(mtx_unlock(&gate) == thrd_success && mtx_unlock(&gate) == thrd_success);
    mtx_destroy(&gate);

    check(thrd_create(&threads[0], detached, 0) == thrd_success);
    check(thrd_detach(threads[0]) == thrd_success);
    while (!atomic_load(&detached_done)) thrd_yield();
    check(thrd_sleep(&past, &past) == 0);
    past.tv_nsec = 1000000000;
    check(thrd_sleep(&past, 0) < 0 && errno == EINVAL);
    write(1, "c11 ok\n", 7);
    _Exit(0);
}

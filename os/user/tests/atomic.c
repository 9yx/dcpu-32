#include <stdatomic.h>
#include <pthread.h>
#include <stdlib.h>
#include <unistd.h>

/* Taking addresses exercises the libc ABI as well as compiler intrinsics. */
static _Bool (*volatile take)(volatile atomic_flag *) = atomic_flag_test_and_set;
static _Bool (*volatile try_take)(volatile atomic_flag *, memory_order) = atomic_flag_test_and_set_explicit;
static void (*volatile drop)(volatile atomic_flag *) = atomic_flag_clear;
static void (*volatile release)(volatile atomic_flag *, memory_order) = atomic_flag_clear_explicit;
static void (*volatile cpu_fence)(memory_order) = atomic_thread_fence;
static void (*volatile compiler_fence)(memory_order) = atomic_signal_fence;

static struct { unsigned char left; atomic_flag flag; unsigned char right; } gate =
    { 0x55, ATOMIC_FLAG_INIT, 0xaa };
static atomic_ushort halves[2];
static atomic_uint counter;
static int protected_count;

static void check(int ok) { if (!ok) _Exit(99); }

static void *increment(void *unused) {
    for (unsigned i = 0; i < 64; ++i) {
        while (try_take(&gate.flag, memory_order_acquire)) {}
        ++protected_count;
        release(&gate.flag, memory_order_release);
        atomic_fetch_add_explicit(&counter, 1, memory_order_relaxed);
    }
    return unused;
}

void _start(void) {
    atomic_ullong wide;
    check(ATOMIC_LLONG_LOCK_FREE == 0 && !atomic_is_lock_free(&wide));
    check(ATOMIC_INT_LOCK_FREE == 2 && atomic_is_lock_free(&counter));
    check(atomic_is_lock_free(&halves[0]) && atomic_is_lock_free(&gate.flag));
    check(!take(&gate.flag) && atomic_flag_test_and_set(&gate.flag));
    drop(&gate.flag);
    check(!atomic_flag_test_and_set_explicit(&gate.flag, memory_order_acquire));
    atomic_flag_clear_explicit(&gate.flag, memory_order_release);
    atomic_store(&halves[0], 0x1234);
    atomic_store(&halves[1], 0xabcd);
    unsigned short expected = 0;
    check(!atomic_compare_exchange_strong(&halves[1], &expected, 1) && expected == 0xabcd);
    check(atomic_compare_exchange_strong(&halves[1], &expected, 1));
    check(atomic_load(&halves[0]) == 0x1234 && atomic_load(&halves[1]) == 1);

    pthread_t thread;
    check(pthread_create(&thread, 0, increment, 0) == 0);
    increment(0);
    check(pthread_join(thread, 0) == 0);
    cpu_fence(memory_order_seq_cst);
    compiler_fence(memory_order_acq_rel);
    check(protected_count == 128 && atomic_load(&counter) == 128);
    check(gate.left == 0x55 && gate.right == 0xaa);
    write(1, "atomic ok\n", 10);
    _Exit(0);
}

#include <errno.h>
#include <limits.h>
#include <pthread.h>
#include <stdint.h>
#include <stdlib.h>
#include <sys/mman.h>
#include <unistd.h>

static void check(int ok) { if (!ok) _Exit(1); }

static uintptr_t first_page, last_page;

/* Keep each page live across the recursive call. */
static __attribute__((noinline)) unsigned touch(unsigned depth) {
    volatile unsigned char page[4096];
    if (depth == 19) first_page = (uintptr_t)page;
    if (depth == 0) last_page = (uintptr_t)page;
    page[depth] = depth;
    page[sizeof(page) - 1 - depth] = depth + 1;
    unsigned sum = depth ? touch(depth - 1) : 0;
    return sum + page[depth] + page[sizeof(page) - 1 - depth];
}

static void *worker(void *argument) {
    check(touch(19) == 400);
    return argument;
}

void _start(void) {
    pthread_attr_t attr;
    size_t size, requested = 96 * 1024 + 1;
    int state;
    check(sysconf(_SC_THREAD_STACK_MIN) == PTHREAD_STACK_MIN);
    check(sysconf(_SC_THREAD_ATTR_STACKSIZE) == _POSIX_THREAD_ATTR_STACKSIZE);
    check(pthread_attr_init(&attr) == 0);
    check(pthread_attr_getstacksize(&attr, &size) == 0 && size == 65536);
    check(pthread_attr_setdetachstate(&attr, PTHREAD_CREATE_DETACHED) == 0);
    check(pthread_attr_setstacksize(&attr, PTHREAD_STACK_MIN) == 0);
    check(pthread_attr_setstacksize(&attr, PTHREAD_STACK_MIN - 1) == EINVAL);
    check(pthread_attr_setstacksize(&attr, (size_t)-1) == EINVAL);
    check(pthread_attr_getstacksize(&attr, &size) == 0 && size == PTHREAD_STACK_MIN);
    check(pthread_attr_getdetachstate(&attr, &state) == 0 && state == PTHREAD_CREATE_DETACHED);
    check(pthread_attr_setstacksize(&attr, requested) == 0);
    check(pthread_attr_setdetachstate(&attr, PTHREAD_CREATE_JOINABLE) == 0);
    check(pthread_attr_getstacksize(&attr, &size) == 0 && size == requested);
    pthread_t thread;
    void *result;
    check(pthread_create(&thread, &attr, worker, &size) == 0);
    check(pthread_attr_destroy(&attr) == 0);
    check(pthread_join(thread, &result) == 0 && result == &size);
    check(first_page > last_page && first_page - last_page > 65536);
    size_t page = sysconf(_SC_PAGESIZE);
    check(mprotect((void *)(last_page - last_page % page), page, PROT_READ) == -1 && errno == ENOMEM);
    write(1, "stack ok\n", 9);
    _Exit(0);
}

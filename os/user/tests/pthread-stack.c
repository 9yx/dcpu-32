#include <errno.h>
#include <limits.h>
#include <pthread.h>
#include <signal.h>
#include <stdint.h>
#include <stdlib.h>
#include <sys/mman.h>
#include <sys/wait.h>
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

static void *write_stack_page(void *argument) {
    volatile unsigned char local = 0;
    uintptr_t top_page = (uintptr_t)&local & ~(uintptr_t)4095;
    volatile unsigned char *bottom = (void *)(top_page - (uintptr_t)argument * 4096);
    *bottom = 42;
    return argument;
}

static void check_guard(size_t guard, uintptr_t pages_below_top, int protected) {
    pid_t child = fork();
    check(child >= 0);
    if (!child) {
        pthread_attr_t attr;
        size_t observed;
        pthread_t thread;
        void *result;
        check(pthread_attr_init(&attr) == 0);
        check(pthread_attr_setstacksize(&attr, PTHREAD_STACK_MIN) == 0);
        check(pthread_attr_setguardsize(&attr, guard) == 0);
        check(pthread_attr_getguardsize(&attr, &observed) == 0 && observed == guard);
        check(pthread_create(&thread, &attr, write_stack_page, (void *)pages_below_top) == 0);
        check(pthread_join(thread, &result) == 0 && result == (void *)pages_below_top);
        _Exit(0);
    }
    int status;
    check(waitpid(child, &status, 0) == child);
    check(protected ? WIFSIGNALED(status) && WTERMSIG(status) == SIGSEGV
                    : WIFEXITED(status) && WEXITSTATUS(status) == 0);
}

void _start(void) {
    pthread_attr_t attr;
    size_t size, requested = 96 * 1024 + 1;
    int state;
    check(sysconf(_SC_THREAD_STACK_MIN) == PTHREAD_STACK_MIN);
    check(sysconf(_SC_THREAD_ATTR_STACKADDR) == _POSIX_THREAD_ATTR_STACKADDR);
    check(sysconf(_SC_THREAD_ATTR_STACKSIZE) == _POSIX_THREAD_ATTR_STACKSIZE);
    check(pthread_attr_init(&attr) == 0);
    size_t page = sysconf(_SC_PAGESIZE);
    check(pthread_attr_getguardsize(&attr, &size) == 0 && size == page);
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
    check(mprotect((void *)(last_page - last_page % page), page, PROT_READ) == -1 && errno == ENOMEM);

    check(page == 4096);
    check_guard(0, 4, 0);
    check_guard(page + 1, 6, 1);

    size_t length = 96 * 1024;
    unsigned char *stack = mmap(0, length, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
    check(stack != MAP_FAILED);
    check(pthread_attr_init(&attr) == 0);
    check(pthread_attr_setguardsize(&attr, length) == 0);
    check(pthread_attr_setstack(&attr, stack + 1, length) == EINVAL);
    check(pthread_attr_setstack(&attr, stack, length) == 0);
    void *base;
    check(pthread_attr_getstack(&attr, &base, &size) == 0 && base == stack && size == length);
    check(pthread_create(&thread, &attr, write_stack_page, (void *)(length / page - 1)) == 0);
    check(pthread_join(thread, &result) == 0 && result == (void *)(length / page - 1));
    check(stack[0] == 42);
    check(pthread_create(&thread, &attr, worker, stack) == 0);
    check(pthread_join(thread, &result) == 0 && result == stack);
    check(last_page >= (uintptr_t)stack && first_page < (uintptr_t)stack + length);
    check(pthread_attr_destroy(&attr) == 0);
    check(munmap(stack, length) == 0);
    write(1, "stack ok\n", 9);
    _Exit(0);
}

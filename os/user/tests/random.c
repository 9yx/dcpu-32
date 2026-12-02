#include <pthread.h>
#include <stdlib.h>
#include <sys/wait.h>
#include <unistd.h>

static void check(int ok) { if (!ok) _Exit(99); }

static void *draw_half(void *buffer) {
    int *out = buffer;
    for (unsigned i = 0; i < 16; ++i) out[i] = rand();
    return buffer;
}

static int compare_ints(const void *left, const void *right) {
    int a = *(const int *)left, b = *(const int *)right;
    return (a > b) - (a < b);
}

void _start(void) {
    int sequence[32];
    for (unsigned i = 0; i < 32; ++i) {
        sequence[i] = rand();
        check(sequence[i] >= 0 && sequence[i] <= RAND_MAX);
    }
    srand(1);
    for (unsigned i = 0; i < 32; ++i) check(rand() == sequence[i]);

    /* After half the state cycle the counter differs by its high bit.
       Distinguishing these outputs rules out every shorter period. */
    srand(0);
    int zero = rand();
    srand(0x80000000u);
    check(rand() != zero);

    srand(1);
    pid_t child = fork();
    check(child >= 0);
    if (!child) {
        for (unsigned i = 0; i < 32; ++i) check(rand() == sequence[i]);
        _Exit(0);
    }
    int status;
    check(waitpid(child, &status, 0) == child && status == 0);
    check(rand() == sequence[0]);

    srand(1);
    pthread_t worker;
    int parallel[32];
    check(pthread_create(&worker, 0, draw_half, parallel) == 0);
    draw_half(parallel + 16);
    check(pthread_join(worker, 0) == 0);
    qsort(sequence, 32, sizeof(int), compare_ints);
    qsort(parallel, 32, sizeof(int), compare_ints);
    for (unsigned i = 0; i < 32; ++i) check(parallel[i] == sequence[i]);
    write(1, "random ok\n", 10);
    _Exit(0);
}

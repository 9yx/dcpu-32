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

static void check_rand48(void) {
    unsigned short a[3] = {0x330e, 0x5678, 0x1234};
    unsigned short b[3] = {0x330e, 0x5678, 0x1234};
    srand48(0x12345678);
    check(drand48() == 0x1.70a807e8a2020p-1);
    check(jrand48(a) == -1202453516L);
    check(a[0] == 0x5101 && a[1] == 0x03f4 && a[2] == 0xb854);
    check(nrand48(a) == 132701532L && erand48(b) == 0x1.70a807e8a2020p-1);
    check(lrand48() == 132701532L && mrand48() == 43045613L);

    unsigned short params[7] = {0xffff, 0xffff, 0xffff, 2, 0, 0, 3};
    lcong48(params);
    check(drand48() == 0x1p-48);
    unsigned short independent[3] = {7, 0, 0};
    check(erand48(independent) == 17 * 0x1p-48);
    unsigned short *old = seed48(b);
    check(old[0] == 1 && old[1] == 0 && old[2] == 0);
    check(lrand48() == 132701532L);
    /* Restore directly from the saved buffer, which seed48 also overwrites. */
    old = seed48(old);
    check(old[0] == 0x6378 && old[1] == 0xbab9 && old[2] == 0x0fd1);
    check(drand48() == 0x5deece678ULL * 0x1p-48);
    unsigned short all_bits[3] = {0xffff, 0xffff, 0xffff};
    unsigned short constant[7] = {0xffff, 0xffff, 0xffff, 1, 0, 0, 0};
    lcong48(constant);
    check(erand48(all_bits) == 0x1.fffffffffffep-1);
    check(lrand48() == 2147483647L && mrand48() == -1L);
    srand48(0x12345678);
    check(mrand48() == -1202453516L);
}

static void check_random_states(void) {
    long first = random();
    long second = random();
    srandom(1);
    check(random() == first && random() == second);
    check(first == 1804289383L && second == 846930886L);
    char states[2][258];
    char *a = states[0] + 1;
    char *b = states[1] + 1;
    const size_t sizes[] = {8, 31, 32, 63, 64, 127, 128, 255, 256, 257};
    for (unsigned i = 0; i < sizeof(sizes) / sizeof(sizes[0]); ++i) {
        char *original = initstate(1234, a, sizes[i]);
        check(original && setstate(a) == a);
        first = random();
        check(initstate(1234, b, sizes[i]) == a);
        check(random() == first);
        second = random();
        check(setstate(a) == b && random() == second);
        check(!initstate(5, b, 7));
        check(setstate(b) == a);
        if (sizes[i] == 256) {
            pid_t child = fork();
            check(child >= 0);
            if (!child) _Exit((int)(random() & 63));
            int status;
            check(waitpid(child, &status, 0) == child);
            check(WIFEXITED(status) && WEXITSTATUS(status) == (random() & 63));
        }
        check(setstate(original) == b);
    }
}

void _start(void) {
    check_random_states();
    check_rand48();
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
    srand48(0x12345678);
    pid_t child = fork();
    check(child >= 0);
    if (!child) {
        check(lrand48() == 1546256890L);
        for (unsigned i = 0; i < 32; ++i) check(rand() == sequence[i]);
        _Exit(0);
    }
    int status;
    check(waitpid(child, &status, 0) == child && status == 0);
    check(rand() == sequence[0]);
    check(lrand48() == 1546256890L);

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

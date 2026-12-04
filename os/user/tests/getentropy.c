#include <errno.h>
#include <fcntl.h>
#include <limits.h>
#include <pthread.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <sys/random.h>
#include <sys/mman.h>
#include <unistd.h>

#define CHECK(condition) do { if (!(condition)) _Exit(__LINE__); } while (0)
_Static_assert(GETENTROPY_MAX == 256, "guest entropy request limit");

static _Alignas(4096) unsigned char storage[4096 + GETENTROPY_MAX + 1];

static void *worker(void *output) {
    return getentropy(output, GETENTROPY_MAX) == 0 ? output : NULL;
}

void _start(void) {
    unsigned char *const output = storage + 4093;
    unsigned char fresh[GETENTROPY_MAX];
    output[-1] = 0xA5;
    output[GETENTROPY_MAX] = 0x5A;

    errno = EBUSY;
    CHECK(getentropy(NULL, 0) == 0 && errno == EBUSY);
    CHECK(getentropy(output, GETENTROPY_MAX) == 0 && errno == EBUSY);
    CHECK(output[-1] == 0xA5 && output[GETENTROPY_MAX] == 0x5A);
    memcpy(fresh, output, sizeof fresh);
    CHECK(getentropy(output, GETENTROPY_MAX + 1) == -1 && errno == EINVAL);
    CHECK(memcmp(fresh, output, sizeof fresh) == 0 && output[GETENTROPY_MAX] == 0x5A);

    unsigned char large[769];
    CHECK(getrandom(NULL, 0, 0) == 0);
    CHECK(getrandom(NULL, 0, 8) == -1 && errno == EINVAL);
    CHECK(getrandom(output, 1, GRND_RANDOM | GRND_INSECURE) == -1 && errno == EINVAL);
    CHECK(getrandom(NULL, 1, 0) == -1 && errno == EFAULT);
    CHECK(getrandom(large, sizeof large, GRND_NONBLOCK) == sizeof large);
    CHECK(getrandom(output, 1, GRND_INSECURE) == 1);
    CHECK(getrandom(output, 1, GRND_RANDOM) == 1);
    unsigned char *pages = mmap(NULL, 8192, PROT_READ | PROT_WRITE,
                                MAP_ANONYMOUS | MAP_PRIVATE, -1, 0);
    CHECK(pages != MAP_FAILED && mprotect(pages + 4096, 4096, PROT_NONE) == 0);
    CHECK(getrandom(pages + 4096 - GETENTROPY_MAX, 512, 0) == GETENTROPY_MAX);
    CHECK(munmap(pages, 8192) == 0);

    struct stat status;
    CHECK(stat("/dev/urandom", &status) == 0 && S_ISCHR(status.st_mode));
    CHECK(open("/dev/urandom", O_WRONLY) == -1 && errno == EACCES);
    int fd = open("/dev/urandom", O_RDONLY);
    CHECK(fd >= 0);
    CHECK(read(fd, output, GETENTROPY_MAX) == GETENTROPY_MAX);
    CHECK(memcmp(fresh, output, sizeof fresh) != 0 && close(fd) == 0);
    pthread_t thread;
    void *result;
    CHECK(pthread_create(&thread, NULL, worker, output) == 0);
    CHECK(pthread_join(thread, &result) == 0 && result == output);
    CHECK(memcmp(fresh, output, sizeof fresh) != 0);

    CHECK(write(1, "getentropy ok\n", 14) == 14);
    _Exit(0);
}

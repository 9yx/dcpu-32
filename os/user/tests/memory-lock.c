#include <errno.h>
#include <fcntl.h>
#include <stdio.h>
#include <stdlib.h>
#include <sys/mman.h>
#include <sys/wait.h>
#include <unistd.h>

#define CHECK(condition) do { \
    if (!(condition)) { dprintf(2, "memory-lock line %d errno %d\n", __LINE__, errno); _Exit(1); } \
} while (0)

static unsigned char *anonymous(size_t bytes)
{
    void *result = mmap(NULL, bytes, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
    CHECK(result != MAP_FAILED);
    return result;
}

static void check_locked(void *address, size_t length, int locked)
{
    int result = msync(address, length, MS_SYNC | MS_INVALIDATE);
    if (locked)
        CHECK(result == -1 && errno == EBUSY);
    else
        CHECK(result == 0);
}

void _start(void)
{
    long page = sysconf(_SC_PAGESIZE);
    CHECK(page > 0 && sysconf(_SC_MEMLOCK) == _POSIX_MEMLOCK);
    CHECK(sysconf(_SC_MEMLOCK_RANGE) == _POSIX_MEMLOCK_RANGE);
    CHECK(mlockall(0) == -1 && errno == EINVAL);
    CHECK(mlockall(MCL_CURRENT | 16) == -1 && errno == EINVAL);
    CHECK(mlock(NULL, 0) == 0 && munlock(NULL, 0) == 0);
    CHECK(mlock((void *)0xfffffff0UL, 32) == -1 && errno == ENOMEM);

    unsigned char *pair = anonymous(2 * page);
    CHECK(mlock(pair + 3, 1) == 0 && mlock(pair, page) == 0);
    check_locked(pair, page, 1);
    check_locked(pair + page, page, 0);
    CHECK(msync(pair, page, MS_SYNC) == 0);
    CHECK(msync(pair, page, MS_ASYNC | MS_INVALIDATE) == -1 && errno == EBUSY);
    CHECK(munmap(pair + page, page) == 0);
    CHECK(munlock(pair, 2 * page) == -1 && errno == ENOMEM);
    check_locked(pair, page, 1);
    CHECK(munlock(pair + 1, 1) == 0);
    check_locked(pair, page, 0);
    CHECK(mlock(pair, 2 * page) == -1 && errno == ENOMEM);
    check_locked(pair, page, 0);

    const char *path = "/tmp/memory-lock";
    int fd = open(path, O_RDWR | O_CREAT | O_EXCL, 0600);
    CHECK(fd >= 0 && ftruncate(fd, page) == 0);
    unsigned char *first = mmap(NULL, page, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0);
    unsigned char *second = mmap(NULL, page, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0);
    CHECK(first != MAP_FAILED && second != MAP_FAILED);
    CHECK(mlock(first, page) == 0 && mprotect(first, page, PROT_READ) == 0);
    check_locked(first, page, 1);
    check_locked(second, page, 0);
    CHECK(mlockall(MCL_FUTURE) == 0);
    check_locked(first, page, 1);
    check_locked(second, page, 0);
    check_locked(pair, page, 0);
    unsigned char *future = anonymous(page);
    check_locked(future, page, 1);
    CHECK(munlock(future, page) == 0);
    check_locked(future, page, 0);
    CHECK(mmap(future, page, PROT_READ, MAP_FIXED | MAP_PRIVATE | MAP_ANONYMOUS, -1, 0) == future);
    check_locked(future, page, 1);

    /* A new page table must reserve lock metadata while MCL_FUTURE is set. */
    void *other = (void *)0x42000000UL;
    CHECK(mmap(other, page, PROT_READ, MAP_FIXED | MAP_PRIVATE | MAP_ANONYMOUS, -1, 0) == other);
    check_locked(other, page, 1);
    CHECK(munlock(other, page) == 0);
    check_locked(other, page, 0);
    CHECK(munmap(other, page) == 0);

    pid_t child = fork();
    CHECK(child >= 0);
    if (child == 0) {
        check_locked(first, page, 0);
        unsigned char *child_page = anonymous(page);
        check_locked(child_page, page, 0);
        _Exit(0);
    }
    int status;
    CHECK(waitpid(child, &status, 0) == child && WIFEXITED(status) && WEXITSTATUS(status) == 0);
    check_locked(first, page, 1);
    check_locked(future, page, 1);

    CHECK(mlockall(MCL_CURRENT) == 0);
    check_locked(pair, page, 1);
    check_locked(second, page, 1);
    unsigned char *unlocked = anonymous(page);
    check_locked(unlocked, page, 0);
    CHECK(mmap(pair, page, PROT_READ, MAP_FIXED | MAP_PRIVATE | MAP_ANONYMOUS, -1, 0) == pair);
    check_locked(pair, page, 0);

    unsigned char *eof = mmap(NULL, 2 * page, PROT_READ, MAP_SHARED, fd, 0);
    CHECK(eof != MAP_FAILED);
    CHECK(mlock(eof, 2 * page) == -1 && errno == EAGAIN);
    check_locked(eof, page, 0);
    CHECK(mlockall(MCL_CURRENT | MCL_FUTURE) == -1 && errno == EAGAIN);
    check_locked(unlocked, page, 0);
    check_locked(first, page, 1);
    CHECK(munmap(eof, 2 * page) == 0);

    CHECK(mlockall(MCL_CURRENT | MCL_FUTURE) == 0);
    check_locked(unlocked, page, 1);
    CHECK(munlockall() == 0);
    check_locked(first, page, 0);
    check_locked(unlocked, page, 0);
    check_locked(anonymous(page), page, 0);

    CHECK(close(fd) == 0 && unlink(path) == 0);
    CHECK(write(1, "memory-lock ok\n", 15) == 15);
    _Exit(0);
}

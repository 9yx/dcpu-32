#include <aio.h>
#include <errno.h>
#include <fcntl.h>
#include <stddef.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

_Static_assert(offsetof(struct aiocb, aio_offset) == 8, "aio_offset ABI");
_Static_assert(offsetof(struct aiocb, aio_sigevent) == 28, "aio_sigevent ABI");
_Static_assert(sizeof(struct aiocb) == 56, "aiocb ABI");

#define CHECK(condition) do { \
    if (!(condition)) { dprintf(2, "aio line %d errno %d\n", __LINE__, errno); _Exit(1); } \
} while (0)

static struct aiocb request;
static const struct aiocb *const waiting[] = { NULL, &request };
static volatile sig_atomic_t handled;

static void reap(int signal)
{
    handled = signal == SIGUSR1 && aio_suspend(waiting, 2, NULL) == 0 &&
        aio_error(&request) == 0 && aio_return(&request) == 6;
}

void _start(void)
{
    const char *path = "/tmp/c-aio";
    char source[] = "async!";
    char output[10];
    int fd = open(path, O_CREAT | O_EXCL | O_RDWR, 0600);
    CHECK(fd >= 0);
    request.aio_fildes = fd;
    request.aio_offset = 4;
    request.aio_buf = source;
    request.aio_nbytes = sizeof(source) - 1;
    request.aio_sigevent.sigev_notify = SIGEV_NONE;
    CHECK(aio_write(&request) == 0);

    struct aiocb sync = { .aio_fildes = fd, .aio_sigevent.sigev_notify = SIGEV_NONE };
    const struct aiocb *sync_wait[] = { &sync };
    CHECK(aio_fsync(O_DSYNC, &sync) == 0);
    CHECK(close(fd) == 0);
    CHECK(aio_suspend(sync_wait, 1, NULL) == 0);
    CHECK(aio_error(&sync) == 0 && aio_return(&sync) == 0);
    CHECK(aio_error(&request) == 0 && aio_return(&request) == 6);
    errno = 0;
    CHECK(aio_return(&request) == -1 && errno == EINVAL);

    fd = open(path, O_RDONLY);
    CHECK(fd >= 0);
    request.aio_fildes = fd;
    request.aio_buf = output;
    CHECK(aio_read(&request) == 0 && aio_suspend(waiting, 2, NULL) == 0);
    struct sigaction action = { .sa_handler = reap };
    CHECK(sigemptyset(&action.sa_mask) == 0);
    CHECK(sigaction(SIGUSR1, &action, NULL) == 0);
    errno = EDOM;
    CHECK(raise(SIGUSR1) == 0 && handled && errno == EDOM);
    CHECK(memcmp(output, source, 6) == 0);
    CHECK(aio_error(&request) == -1 && errno == EINVAL);

    request.aio_buf = source;
    CHECK(aio_write(&request) == 0 && aio_suspend(waiting, 2, NULL) == 0);
    errno = EDOM;
    CHECK(aio_error(&request) == EBADF && errno == EDOM);
    CHECK(aio_return(&request) == -1 && errno == EDOM);
    CHECK(close(fd) == 0 && unlink(path) == 0);
    CHECK(write(1, "aio ok\n", 7) == 7);
    _Exit(0);
}

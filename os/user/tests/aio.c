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
    errno = 0;
    CHECK(aio_cancel(fd, NULL) == -1 && errno == EBADF);
    const char *reused_path = "/tmp/c-aio-reused";
    int reused = open(reused_path, O_CREAT | O_EXCL | O_RDWR, 0600);
    CHECK(reused == fd);
    CHECK(aio_cancel(reused, &request) == AIO_ALLDONE);
    CHECK(aio_cancel(reused, NULL) == AIO_ALLDONE);
    CHECK(close(reused) == 0 && unlink(reused_path) == 0);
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

    struct aiocb reads[2] = { request, request };
    char content[2][6];
    for (size_t i = 0; i < 2; ++i) {
        reads[i].aio_buf = content[i];
        CHECK(aio_read(&reads[i]) == 0);
    }
    int alias = dup(fd);
    CHECK(alias >= 0 && aio_cancel(alias, NULL) == AIO_ALLDONE && close(alias) == 0);
    int canceled = aio_cancel(fd, NULL);
    CHECK(canceled == AIO_CANCELED || canceled == AIO_ALLDONE || canceled == AIO_NOTCANCELED);
    int canceled_reads = 0;
    for (size_t i = 0; i < 2; ++i) {
        const struct aiocb *read_wait[] = { &reads[i] };
        CHECK(aio_suspend(read_wait, 1, NULL) == 0);
        int error = aio_error(&reads[i]);
        ssize_t bytes = aio_return(&reads[i]);
        if (error == ECANCELED) {
            CHECK(bytes == -1);
            ++canceled_reads;
        } else {
            CHECK(error == 0 && bytes == 6 && memcmp(content[i], source, 6) == 0);
        }
    }
    CHECK(canceled != AIO_CANCELED || canceled_reads > 0);
    CHECK(canceled != AIO_ALLDONE || canceled_reads == 0);
    CHECK(aio_cancel(fd, NULL) == AIO_ALLDONE);
    CHECK(close(fd) == 0 && unlink(path) == 0);
    CHECK(write(1, "aio ok\n", 7) == 7);
    _Exit(0);
}

#include <aio.h>
#include <errno.h>
#include <fcntl.h>
#include <limits.h>
#include <pthread.h>
#include <stddef.h>
#include <stdatomic.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

#if _POSIX_ASYNCHRONOUS_IO != 202405L
#error Missing POSIX asynchronous I/O option in unistd.h
#endif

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

static int wait_aio_signal(const sigset_t *set)
{
    siginfo_t info;
    struct timespec deadline = { .tv_sec = 1 };
    CHECK(sigtimedwait(set, &info, &deadline) == SIGRTMIN);
    CHECK(info.si_code == SI_ASYNCIO && info.si_signo == SIGRTMIN);
    return info.si_value.sival_int;
}

static struct aiocb *signal_request;
static volatile sig_atomic_t signal_result;

static void reap_aio_signal(int number, siginfo_t *info, void *context)
{
    (void)context;
    if (number == SIGUSR2 && info->si_code == SI_ASYNCIO && info->si_value.sival_int == 31 &&
        aio_error(signal_request) == 0 && aio_return(signal_request) == 6) {
        signal_result = 1;
    } else {
        signal_result = -1;
    }
}

static void check_signals(int fd)
{
    sigset_t set, prior;
    CHECK(sigemptyset(&set) == 0 && sigaddset(&set, SIGRTMIN) == 0);
    CHECK(sigprocmask(SIG_BLOCK, &set, &prior) == 0);
    char bytes[2][6];
    struct aiocb reads[2] = {
        { .aio_fildes = fd, .aio_offset = 4, .aio_buf = bytes[0], .aio_nbytes = 6,
          .aio_lio_opcode = LIO_READ,
          .aio_sigevent = { .sigev_notify = SIGEV_SIGNAL, .sigev_signo = SIGRTMIN,
                            .sigev_value.sival_int = 17 } },
        { .aio_fildes = fd, .aio_offset = 4, .aio_buf = bytes[1], .aio_nbytes = 6,
          .aio_lio_opcode = LIO_READ },
    };
    CHECK(aio_read(&reads[0]) == 0 && wait_aio_signal(&set) == 17);
    CHECK(aio_error(&reads[0]) == 0 && aio_return(&reads[0]) == 6);

    struct aiocb *list[] = { &reads[0], &reads[1] };
    struct sigevent group = reads[0].aio_sigevent;
    group.sigev_value.sival_int = 29;
    CHECK(lio_listio(LIO_NOWAIT, list, 2, &group) == 0);
    int canceled = aio_cancel(fd, &reads[0]);
    CHECK(canceled == AIO_CANCELED || canceled == AIO_NOTCANCELED || canceled == AIO_ALLDONE);
    CHECK(wait_aio_signal(&set) == 17);
    int status = aio_error(&reads[0]);
    CHECK(status == (canceled == AIO_CANCELED ? ECANCELED : 0));
    CHECK(aio_return(&reads[0]) == (canceled == AIO_CANCELED ? -1 : 6));
    CHECK(wait_aio_signal(&set) == 29);
    CHECK(aio_error(&reads[1]) == 0 && aio_return(&reads[1]) == 6);
    CHECK(memcmp(bytes[1], "async!", 6) == 0);
    CHECK(lio_listio(LIO_NOWAIT, NULL, 0, &group) == 0 && wait_aio_signal(&set) == 29);

    CHECK(sigprocmask(SIG_SETMASK, &prior, NULL) == 0);

    struct sigaction action = { .sa_sigaction = reap_aio_signal, .sa_flags = SA_SIGINFO };
    struct sigaction previous;
    CHECK(sigemptyset(&action.sa_mask) == 0);
    CHECK(sigaction(SIGUSR2, &action, &previous) == 0);
    reads[0].aio_sigevent.sigev_signo = SIGUSR2;
    reads[0].aio_sigevent.sigev_value.sival_int = 31;
    signal_request = &reads[0];
    int result = lio_listio(LIO_WAIT, list, 1, NULL);
    CHECK(result == 0 || (result == -1 && errno == EINTR));
    struct timespec delay = { .tv_nsec = 1000000 };
    for (int i = 0; i < 10 && signal_result == 0; ++i)
        nanosleep(&delay, NULL);
    CHECK(signal_result == 1 && memcmp(bytes[0], "async!", 6) == 0);
    CHECK(sigaction(SIGUSR2, &previous, NULL) == 0);
}

static _Alignas(16) unsigned char callback_stack[32768];
static atomic_int callback_done;
static pthread_t submitter;
static struct aiocb *callback_reads;

static void check_callback_thread(void)
{
    sigset_t mask;
    CHECK(pthread_self() != submitter);
    CHECK(pthread_sigmask(SIG_SETMASK, NULL, &mask) == 0);
    CHECK(sigismember(&mask, SIGUSR1) == 1);
}

static void reap_on_user_stack(union sigval argument)
{
    volatile unsigned char local = 0;
    const uintptr_t address = (uintptr_t)&local;
    CHECK(address >= (uintptr_t)callback_stack &&
          address < (uintptr_t)(callback_stack + sizeof(callback_stack)));
    check_callback_thread();
    CHECK(argument.sival_ptr == callback_reads);
    CHECK(aio_error(callback_reads) == 0 && aio_return(callback_reads) == 6);
    atomic_store(&callback_done, 1);
}

static void reap_thread_batch(union sigval argument)
{
    check_callback_thread();
    CHECK(argument.sival_int == 73);
    for (size_t i = 0; i < 2; ++i)
        CHECK(aio_error(&callback_reads[i]) == 0 && aio_return(&callback_reads[i]) == 6);
    atomic_store(&callback_done, 2);
}

static void wait_callback(int expected)
{
    struct timespec delay = { .tv_nsec = 1000000 };
    for (int i = 0; i < 1000 && atomic_load(&callback_done) != expected; ++i)
        nanosleep(&delay, NULL);
    CHECK(atomic_load(&callback_done) == expected);
}

static void check_thread_notifications(int fd)
{
    char bytes[2][6];
    struct aiocb reads[2] = {
        { .aio_fildes = fd, .aio_offset = 4, .aio_buf = bytes[0], .aio_nbytes = 6,
          .aio_lio_opcode = LIO_READ, .aio_sigevent.sigev_notify = SIGEV_THREAD },
        { .aio_fildes = fd, .aio_offset = 4, .aio_buf = bytes[1], .aio_nbytes = 6,
          .aio_lio_opcode = LIO_READ },
    };
    submitter = pthread_self();
    callback_reads = reads;
    errno = 0;
    CHECK(aio_read(&reads[0]) == -1 && errno == EINVAL);

    pthread_attr_t attr;
    CHECK(pthread_attr_init(&attr) == 0);
    CHECK(pthread_attr_setdetachstate(&attr, PTHREAD_CREATE_DETACHED) == 0);
    CHECK(pthread_attr_setstack(&attr, callback_stack, sizeof(callback_stack)) == 0);
    reads[0].aio_sigevent.sigev_notify_attributes = &attr;
    reads[0].aio_sigevent.sigev_notify_function = reap_on_user_stack;
    reads[0].aio_sigevent.sigev_value.sival_ptr = reads;
    CHECK(aio_read(&reads[0]) == 0);
    CHECK(pthread_attr_destroy(&attr) == 0);
    wait_callback(1);
    CHECK(memcmp(bytes[0], "async!", 6) == 0);

    reads[0].aio_sigevent.sigev_notify = SIGEV_NONE;
    struct aiocb *list[] = { &reads[0], &reads[1] };
    struct sigevent group = {
        .sigev_notify = SIGEV_THREAD, .sigev_notify_function = reap_thread_batch,
        .sigev_value.sival_int = 73,
    };
    CHECK(lio_listio(LIO_NOWAIT, list, 2, &group) == 0);
    wait_callback(2);
    CHECK(memcmp(bytes[1], "async!", 6) == 0);
}

static void check_list(int fd)
{
    char bytes[6];
    struct aiocb read = {
        .aio_fildes = fd, .aio_offset = 4, .aio_buf = bytes, .aio_nbytes = sizeof(bytes),
        .aio_lio_opcode = LIO_READ,
    };
    struct aiocb invalid = read;
    invalid.aio_fildes = -1;
    struct aiocb noop = { .aio_fildes = -1, .aio_lio_opcode = LIO_NOP };
    struct aiocb *mixed[] = { &invalid, NULL, &noop, &read };
    struct sigevent ignored = { .sigev_notify = SIGEV_SIGNAL };
    errno = 0;
    CHECK(lio_listio(LIO_WAIT, mixed, 4, &ignored) == -1 && errno == EIO);
    CHECK(aio_error(&invalid) == EBADF && aio_return(&invalid) == -1);
    CHECK(aio_error(&read) == 0 && aio_return(&read) == sizeof(bytes));
    CHECK(memcmp(bytes, "async!", sizeof(bytes)) == 0);

    invalid.aio_lio_opcode = -1;
    errno = 0;
    CHECK(lio_listio(LIO_NOWAIT, mixed, 4, NULL) == -1 && errno == EINVAL);
    CHECK(aio_error(&read) == -1 && errno == EINVAL);

    struct aiocb pending[8];
    char buffers[8][6];
    struct aiocb *batch[8];
    for (size_t i = 0; i < 8; ++i) {
        pending[i] = read;
        pending[i].aio_buf = buffers[i];
        batch[i] = &pending[i];
    }
    struct sigevent none = { .sigev_notify = SIGEV_NONE };
    CHECK(lio_listio(LIO_NOWAIT, batch, 8, &none) == 0);
    struct aiocb *extra[] = { &read };
    errno = 0;
    CHECK(lio_listio(LIO_NOWAIT, extra, 1, NULL) == -1 && errno == EAGAIN);
    CHECK(aio_error(&read) == -1 && errno == EINVAL);
    for (size_t i = 0; i < 8; ++i) {
        const struct aiocb *waiting[] = { batch[i] };
        CHECK(aio_suspend(waiting, 1, NULL) == 0);
        CHECK(aio_error(batch[i]) == 0 && aio_return(batch[i]) == sizeof(bytes));
        CHECK(memcmp(buffers[i], "async!", sizeof(bytes)) == 0);
    }
    CHECK(lio_listio(LIO_WAIT, extra, 1, NULL) == 0);
    CHECK(aio_return(&read) == sizeof(bytes));

    int writer = open("/tmp/c-aio", O_WRONLY);
    CHECK(writer >= 0);
    struct aiocb write = read;
    write.aio_fildes = writer;
    write.aio_offset = 12;
    write.aio_lio_opcode = LIO_WRITE;
    struct aiocb *writes[] = { &write };
    const struct aiocb *wait_write[] = { &write };
    CHECK(lio_listio(LIO_NOWAIT, writes, 1, NULL) == 0 && close(writer) == 0);
    CHECK(aio_suspend(wait_write, 1, NULL) == 0 && aio_return(&write) == sizeof(bytes));
    CHECK(pread(fd, bytes, sizeof(bytes), 12) == sizeof(bytes));
    CHECK(memcmp(bytes, "async!", sizeof(bytes)) == 0);
}

void _start(void)
{
    const char *path = "/tmp/c-aio";
    char source[] = "async!";
    char output[10];
    int fd = open(path, O_CREAT | O_EXCL | O_RDWR, 0600);
    CHECK(fd >= 0);
    CHECK(sysconf(_SC_ASYNCHRONOUS_IO) == _POSIX_ASYNCHRONOUS_IO);
    CHECK(sysconf(_SC_AIO_MAX) >= _POSIX_AIO_MAX);
    CHECK(sysconf(_SC_AIO_LISTIO_MAX) >= _POSIX_AIO_LISTIO_MAX);
    CHECK(sysconf(_SC_AIO_PRIO_DELTA_MAX) == 0);
    CHECK(pathconf(path, _PC_ASYNC_IO) == 1 && fpathconf(fd, _PC_ASYNC_IO) == 1);
    int channel[2];
    CHECK(pipe(channel) == 0);
    errno = EDOM;
    CHECK(fpathconf(channel[0], _PC_ASYNC_IO) == -1 && errno == EDOM);
    CHECK(close(channel[0]) == 0 && close(channel[1]) == 0);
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
    check_list(fd);
    check_signals(fd);
    check_thread_notifications(fd);
    CHECK(close(fd) == 0 && unlink(path) == 0);
    CHECK(write(1, "aio ok\n", 7) == 7);
    _Exit(0);
}

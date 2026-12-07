#include <errno.h>
#include <signal.h>
#include <stdlib.h>
#include <sys/epoll.h>
#include <sys/eventfd.h>
#include <sys/socket.h>
#include <sys/syscall.h>
#include <unistd.h>

#define STR_(n) #n
#define STR(n) STR_(n)
#define check(expr) do { if (!(expr)) { \
    static const char message[] = "epoll failed at line " STR(__LINE__) "\n"; \
    write(1, message, sizeof(message) - 1); _Exit(1); } } while (0)

static volatile sig_atomic_t caught;
static void handle(int signo) { caught = signo; }

void _start(void) {
    int sets[10];
    for (unsigned i = 0; i < 10; ++i) check((sets[i] = epoll_create1(EPOLL_CLOEXEC)) >= 0);
    int ep = sets[0];
    struct epoll_event event = { .events = EPOLLIN, .data.u64 = 0xfedcba9876543210ULL };
    struct epoll_event out = { .events = 0xabcdef };
    const struct timespec short_wait = {0, 100000}, bad = {0, 1000000000};
    check(epoll_pwait2(ep, &out, 1, &bad, NULL) == -1 && errno == EINVAL);
    check(epoll_pwait2(ep, &out, 1, &short_wait, NULL) == 0);
    check(short_wait.tv_nsec == 100000 && out.events == 0xabcdef);
    const void *unmapped = (const void *)(uintptr_t)0xf0000000U;
    check(epoll_pwait2(ep, &out, 1, unmapped, NULL) == -1 && errno == EFAULT);
    check(epoll_pwait(ep, &out, 1, 0, unmapped) == -1 && errno == EFAULT);
    check(syscall(SYS_epoll_pwait2, ep, &out, 1, &short_wait, NULL, 0) == 0);
    sigset_t blocked, empty, current;
    struct sigaction action = { .sa_handler = handle };
    check(sigaction(SIGUSR1, &action, NULL) == 0);
    check(sigemptyset(&blocked) == 0 && sigaddset(&blocked, SIGUSR1) == 0);
    check(sigemptyset(&empty) == 0 && sigprocmask(SIG_BLOCK, &blocked, NULL) == 0);
    check(raise(SIGUSR1) == 0 && caught == 0);
    check(epoll_pwait(ep, &out, 1, 1000, &empty) == -1 && errno == EINTR);
    check(caught == SIGUSR1);
    check(sigprocmask(SIG_BLOCK, NULL, &current) == 0 && sigismember(&current, SIGUSR1) == 1);

    int fd = eventfd(0, 0);
    check(fd >= 0 && epoll_ctl(ep, EPOLL_CTL_ADD, fd, (struct epoll_event *)unmapped) == -1 && errno == EFAULT);
    check(epoll_ctl(ep, EPOLL_CTL_ADD, fd, &event) == 0);
    event.events |= EPOLLEXCLUSIVE;
    for (int i = 1; i < 3; ++i) check(epoll_ctl(sets[i], EPOLL_CTL_ADD, fd, &event) == 0);
    check(epoll_ctl(sets[1], EPOLL_CTL_MOD, fd, &event) == -1 && errno == EINVAL);
    uint64_t one = 1;
    check(write(fd, &one, sizeof(one)) == sizeof(one));
    check(epoll_pwait2(ep, &out, 1, NULL, &blocked) == 1 && out.data.u64 == event.data.u64);
    check(epoll_wait(sets[1], &out, 1, 0) + epoll_wait(sets[2], &out, 1, 0) >= 1);
    check(close(fd) == 0);

    int pair[2];
    check(socketpair(AF_UNIX, SOCK_STREAM, 0, pair) == 0);
    event.events = EPOLLRDHUP | EPOLLONESHOT;
    check(epoll_ctl(ep, EPOLL_CTL_ADD, pair[0], &event) == 0);
    check(write(pair[1], "x", 1) == 1 && shutdown(pair[1], SHUT_WR) == 0);
    check(epoll_wait(ep, (struct epoll_event *)unmapped, 1, 0) == -1 && errno == EFAULT);
    check(syscall(SYS_epoll_pwait, ep, &out, 1, 0, &blocked, sizeof(blocked)) == 1 && out.events == EPOLLRDHUP);
    check(epoll_wait(ep, &out, 1, 0) == 0);
    char byte;
    check(read(pair[0], &byte, 1) == 1 && byte == 'x' && read(pair[0], &byte, 1) == 0);
    check(close(pair[0]) == 0 && close(pair[1]) == 0);
    for (unsigned i = 0; i < 10; ++i) check(close(sets[i]) == 0);
    write(1, "epoll ok\n", 9);
    _Exit(0);
}

#ifndef DCPU32_POLL_H
#define DCPU32_POLL_H

#include <signal.h>
#include <time.h>

typedef unsigned nfds_t;

struct pollfd {
    int fd;
    short events;
    short revents;
};

#define POLLIN     0x001
#define POLLPRI    0x002
#define POLLOUT    0x004
#define POLLERR    0x008
#define POLLHUP    0x010
#define POLLNVAL   0x020
#define POLLRDNORM 0x040
#define POLLRDBAND 0x080
#define POLLRDHUP 0x2000
#define POLLWRNORM POLLOUT
#define POLLWRBAND 0x200

int poll(struct pollfd fds[], nfds_t nfds, int timeout);
int ppoll(struct pollfd fds[], nfds_t nfds, const struct timespec *timeout, const sigset_t *mask);

#endif

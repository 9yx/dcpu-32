#ifndef _DCPU32_SYS_SELECT_H
#define _DCPU32_SYS_SELECT_H

#include <signal.h>
#include <sys/types.h>
#include <time.h>

#define FD_SETSIZE 32

typedef struct {
    unsigned bits;
} fd_set;

struct timeval {
    time_t tv_sec;
    suseconds_t tv_usec;
    int __reserved;
};

static inline void FD_ZERO(fd_set *set)
{
    set->bits = 0;
}

static inline void FD_SET(int fd, fd_set *set)
{
    if ((unsigned)fd < FD_SETSIZE)
        set->bits |= 1u << fd;
}

static inline void FD_CLR(int fd, fd_set *set)
{
    if ((unsigned)fd < FD_SETSIZE)
        set->bits &= ~(1u << fd);
}

static inline int FD_ISSET(int fd, const fd_set *set)
{
    return (unsigned)fd < FD_SETSIZE && (set->bits & (1u << fd)) != 0;
}

#ifdef __cplusplus
extern "C" {
#endif

int select(int nfds, fd_set *readfds, fd_set *writefds, fd_set *errorfds, struct timeval *timeout);
int pselect(int nfds, fd_set *readfds, fd_set *writefds, fd_set *errorfds,
            const struct timespec *timeout, const sigset_t *mask);

#ifdef __cplusplus
}
#endif
#endif

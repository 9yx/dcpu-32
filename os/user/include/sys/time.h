#ifndef _DCPU32_SYS_TIME_H
#define _DCPU32_SYS_TIME_H

#include <sys/types.h>

struct timeval {
    time_t tv_sec;
    suseconds_t tv_usec;
    int __reserved;
};

#ifdef __cplusplus
extern "C" {
#endif
int utimes(const char *path, const struct timeval times[2]);
#ifdef __cplusplus
}
#endif

#endif

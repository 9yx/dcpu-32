#ifndef _DCPU32_TIME_H
#define _DCPU32_TIME_H

#include <sys/types.h>

struct timespec {
    time_t tv_sec;
    long tv_nsec;
    int __reserved;
};

#endif

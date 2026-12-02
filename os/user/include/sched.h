#ifndef _DCPU32_SCHED_H
#define _DCPU32_SCHED_H

#include <time.h>

struct sched_param {
    int sched_priority;
};

#ifdef __cplusplus
extern "C" {
#endif
int sched_yield(void);
#ifdef __cplusplus
}
#endif

#endif

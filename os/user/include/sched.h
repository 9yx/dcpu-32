#ifndef _DCPU32_SCHED_H
#define _DCPU32_SCHED_H

#include <time.h>

struct sched_param {
    int sched_priority;
    int sched_ss_low_priority;
    struct timespec sched_ss_repl_period;
    struct timespec sched_ss_init_budget;
    int sched_ss_max_repl;
} __attribute__((__aligned__(8)));

#define SCHED_OTHER 0
#define SCHED_FIFO 1
#define SCHED_RR 2
#define SCHED_SPORADIC 3

#ifdef __cplusplus
extern "C" {
#endif
#ifdef _GNU_SOURCE
#define CLONE_VM      0x00000100
#define CLONE_FS      0x00000200
#define CLONE_FILES   0x00000400
#define CLONE_SIGHAND 0x00000800
#define CLONE_NEWNS 0x00020000
#define CLONE_NEWUSER 0x10000000
#define CLONE_NEWPID 0x20000000
#define CLONE_NEWNET 0x40000000
#define CLONE_NEWUTS 0x04000000
int unshare(int flags);
int setns(int fd, int flags);
#define CLONE_THREAD  0x00010000
int clone(int (*function)(void *), void *stack, int flags, void *argument, ...);
#endif
int sched_yield(void);
int sched_get_priority_min(int policy);
int sched_get_priority_max(int policy);
int sched_getparam(pid_t pid, struct sched_param *param);
int sched_getscheduler(pid_t pid);
int sched_rr_get_interval(pid_t pid, struct timespec *interval);
int sched_setparam(pid_t pid, const struct sched_param *param);
int sched_setscheduler(pid_t pid, int policy, const struct sched_param *param);
#ifdef __cplusplus
}
#endif

#endif

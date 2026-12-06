#ifndef _DCPU32_SYS_TYPES_H
#define _DCPU32_SYS_TYPES_H

#include <stddef.h>

typedef ptrdiff_t ssize_t;
typedef int pid_t;
typedef unsigned int pthread_t;
typedef unsigned int pthread_key_t;
typedef unsigned int pthread_once_t;
typedef unsigned int pthread_spinlock_t;
typedef struct { unsigned int __state; } pthread_rwlock_t;
typedef unsigned int pthread_rwlockattr_t;
typedef struct { unsigned int __count, __state; } pthread_barrier_t;
typedef unsigned int pthread_barrierattr_t;
typedef struct {
    void *__stack;
    size_t __stacksize;
    size_t __guardsize;
    unsigned int __flags;
    unsigned int __sched[12];
} __attribute__((__aligned__(8))) pthread_attr_t;
typedef int key_t;
typedef unsigned int id_t;
typedef long long off_t;
typedef long long time_t;
typedef unsigned int timer_t;
typedef long clock_t;
typedef long suseconds_t;
typedef long long blkcnt_t;
typedef unsigned long long fsblkcnt_t;
typedef unsigned long long fsfilcnt_t;
typedef int blksize_t;
typedef unsigned long long ino_t;
typedef unsigned short reclen_t;
typedef unsigned int dev_t;
typedef unsigned int mode_t;
typedef unsigned int nlink_t;
typedef unsigned int uid_t;
typedef unsigned int gid_t;

#endif

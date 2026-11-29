#ifndef _DCPU32_SYS_STATVFS_H
#define _DCPU32_SYS_STATVFS_H

#include <sys/types.h>

#define ST_RDONLY 1UL
#define ST_NOSUID 2UL

struct statvfs {
    unsigned long f_bsize;
    unsigned long f_frsize;
    fsblkcnt_t f_blocks;
    fsblkcnt_t f_bfree;
    fsblkcnt_t f_bavail;
    fsfilcnt_t f_files;
    fsfilcnt_t f_ffree;
    fsfilcnt_t f_favail;
    unsigned long f_fsid;
    unsigned long f_flag;
    unsigned long f_namemax;
    unsigned long __reserved;
};

int statvfs(const char *path, struct statvfs *output);
int fstatvfs(int fd, struct statvfs *output);

#endif

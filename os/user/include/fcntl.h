#ifndef _DCPU32_FCNTL_H
#define _DCPU32_FCNTL_H

#include <sys/types.h>

#define O_CLOEXEC 0x80000
#define O_CLOFORK 0x1000000
#define O_NONBLOCK 0x800
#define O_DSYNC 0x1000
#define O_SYNC 0x200000
#define O_RSYNC 0x400000
#define O_TTY_INIT 0x800000
#define O_DIRECTORY 0x10000
#define O_NOFOLLOW 0x20000
#define O_SEARCH 0x40000
#define O_EXEC 0x100000
#define O_CREAT 0x40
#define O_EXCL 0x80
#define O_NOCTTY 0x100
#define O_TRUNC 0x200
#define O_APPEND 0x400
#define O_RDONLY 0
#define O_WRONLY 1
#define O_RDWR 2
#define O_ACCMODE (3 | O_SEARCH | O_EXEC)

#define AT_NO_AUTOMOUNT 0x800
#define AT_EMPTY_PATH 0x1000
#define AT_STATX_SYNC_AS_STAT 0
#define AT_STATX_FORCE_SYNC 0x2000
#define AT_STATX_DONT_SYNC 0x4000
#define AT_STATX_SYNC_TYPE 0x6000
#define SPLICE_F_MOVE 1
#define SPLICE_F_NONBLOCK 2
#define SPLICE_F_MORE 4
#define SPLICE_F_GIFT 8
#define AT_FDCWD (-100)
#define AT_SYMLINK_NOFOLLOW 0x100
#define AT_REMOVEDIR 0x200
#define AT_SYMLINK_FOLLOW 0x400
#define AT_EACCESS 0x800

#define FD_CLOEXEC 1
#define FD_CLOFORK 2
#define F_DUPFD 0
#define F_ADD_SEALS 1033
#define F_GET_SEALS 1034
#define F_SEAL_SEAL 0x01
#define F_SEAL_SHRINK 0x02
#define F_SEAL_GROW 0x04
#define F_SEAL_WRITE 0x08
#define F_SEAL_FUTURE_WRITE 0x10
#define F_SEAL_EXEC 0x20
#define F_GETFD 1
#define F_SETFD 2
#define F_GETFL 3
#define F_SETFL 4
#define F_GETLK 5
#define F_SETLK 6
#define F_SETLKW 7
#define F_OFD_GETLK 36
#define F_OFD_SETLK 37
#define F_OFD_SETLKW 38

#define F_RDLCK 0
#define F_WRLCK 1
#define F_UNLCK 2

struct flock {
    short l_type;
    short l_whence;
    off_t l_start __attribute__((aligned(8)));
    off_t l_len;
    pid_t l_pid;
};
#define F_DUPFD_CLOEXEC 1030
#define F_DUPFD_CLOFORK 1031

#define POSIX_FADV_NORMAL 0
#define POSIX_FADV_RANDOM 1
#define POSIX_FADV_SEQUENTIAL 2
#define POSIX_FADV_WILLNEED 3
#define POSIX_FADV_DONTNEED 4
#define POSIX_FADV_NOREUSE 5

#ifdef __cplusplus
extern "C" {
#endif
ssize_t splice(int input, off_t *input_offset, int output, off_t *output_offset, size_t count, unsigned int flags);
int creat(const char *path, mode_t mode);
int open(const char *path, int flags, ...);
int openat(int dirfd, const char *path, int flags, ...);
int fcntl(int fd, int cmd, ...);
int posix_fadvise(int fd, off_t offset, off_t len, int advice);
int posix_fallocate(int fd, off_t offset, off_t len);
#ifdef __cplusplus
}
#endif
#endif

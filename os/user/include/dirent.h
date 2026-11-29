#ifndef _DCPU32_DIRENT_H
#define _DCPU32_DIRENT_H

#include <sys/types.h>

#define DT_UNKNOWN 0
#define DT_FIFO 1
#define DT_CHR 2
#define DT_DIR 4
#define DT_BLK 6
#define DT_REG 8
#define DT_LNK 10
#define DT_SOCK 12
#define DT_SOCK 12
#define DT_MQ 16
#define DT_SEM 17
#define DT_SHM 18
#define DT_FORCE_TYPE 1

#define _DCPU32_DIRENT_NAME_BYTES 256

typedef struct __dcpu_directory DIR;

struct dirent {
    ino_t d_ino;
    reclen_t d_reclen;
    unsigned char d_type;
    unsigned char __reserved[5];
    char d_name[_DCPU32_DIRENT_NAME_BYTES];
};

struct posix_dent {
    ino_t d_ino;
    reclen_t d_reclen;
    unsigned char d_type;
    unsigned char __reserved[5];
    char d_name[_DCPU32_DIRENT_NAME_BYTES];
};

#ifdef __cplusplus
extern "C" {
#endif
ssize_t posix_getdents(int fd, void *buf, size_t nbytes, int flags);
DIR *opendir(const char *path);
DIR *fdopendir(int fd);
int dirfd(DIR *dir);
struct dirent *readdir(DIR *dir);
int readdir_r(DIR *dir, struct dirent *entry, struct dirent **result);
void rewinddir(DIR *dir);
long telldir(DIR *dir);
void seekdir(DIR *dir, long location);
int closedir(DIR *dir);
int alphasort(const struct dirent **left, const struct dirent **right);
int scandir(const char *path, struct dirent ***list,
            int (*select)(const struct dirent *),
            int (*compare)(const struct dirent **, const struct dirent **));
#ifdef __cplusplus
}
#endif
#endif

#ifndef _DCPU32_FCNTL_H
#define _DCPU32_FCNTL_H

#define O_CLOEXEC 0x80000
#define O_RDONLY 0
#define O_WRONLY 1
#define O_RDWR 2

#ifdef __cplusplus
extern "C" {
#endif
int open(const char *path, int flags, ...);
#ifdef __cplusplus
}
#endif
#endif

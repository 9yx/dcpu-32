#ifndef _DCPU32_SYS_SENDFILE_H
#define _DCPU32_SYS_SENDFILE_H
#include <sys/types.h>
#ifdef __cplusplus
extern "C" {
#endif
ssize_t sendfile(int output, int input, off_t *offset, size_t count);
#ifdef __cplusplus
}
#endif
#endif

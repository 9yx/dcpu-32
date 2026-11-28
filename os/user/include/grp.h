#ifndef _DCPU32_GRP_H
#define _DCPU32_GRP_H

#include <sys/types.h>

#ifdef __cplusplus
extern "C" {
#endif

int setgroups(size_t count, const gid_t groups[]);

#ifdef __cplusplus
}
#endif
#endif

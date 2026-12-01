#ifndef _DCPU32_STRINGS_H
#define _DCPU32_STRINGS_H

#include <sys/types.h>

#ifdef __cplusplus
extern "C" {
#endif

int ffs(int value);
int strcasecmp(const char *left, const char *right);
int strncasecmp(const char *left, const char *right, size_t count);

#ifdef __cplusplus
}
#endif
#endif

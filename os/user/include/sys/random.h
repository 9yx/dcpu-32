#ifndef _DCPU32_SYS_RANDOM_H
#define _DCPU32_SYS_RANDOM_H

#include <sys/types.h>

#define GRND_NONBLOCK 1
#define GRND_RANDOM 2
#define GRND_INSECURE 4

#ifdef __cplusplus
extern "C" {
#endif

ssize_t getrandom(void *buffer, size_t length, unsigned int flags);

#ifdef __cplusplus
}
#endif
#endif

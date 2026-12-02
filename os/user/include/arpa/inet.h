#ifndef _DCPU32_ARPA_INET_H
#define _DCPU32_ARPA_INET_H

#include <netinet/in.h>

#ifdef __cplusplus
extern "C" {
#endif

int inet_pton(int family, const char *src, void *dst);
const char *inet_ntop(int family, const void *src, char *dst, socklen_t capacity);

#ifdef __cplusplus
}
#endif
#endif

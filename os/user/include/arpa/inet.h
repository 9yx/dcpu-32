#ifndef _DCPU32_ARPA_INET_H
#define _DCPU32_ARPA_INET_H

#include <netinet/in.h>

#ifdef __cplusplus
extern "C" {
#endif

in_addr_t inet_addr(const char *text);
/* The ARM C-to-IR frontend lowers one-word structs differently from DCPU-32. */
#if defined(__arm__) && defined(__clang__)
char *inet_ntoa(struct in_addr address) __asm__("__dcpu32_inet_ntoa_word");
#else
char *inet_ntoa(struct in_addr address);
#endif
int inet_pton(int family, const char *src, void *dst);
const char *inet_ntop(int family, const void *src, char *dst, socklen_t capacity);

#ifdef __cplusplus
}
#endif
#endif

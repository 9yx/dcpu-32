#ifndef _DCPU32_NETINET_IN_H
#define _DCPU32_NETINET_IN_H

#include <stdint.h>
#include <sys/socket.h>

typedef uint32_t in_addr_t;
struct in_addr { in_addr_t s_addr; };
struct in6_addr { uint8_t s6_addr[16]; };

#define INET_ADDRSTRLEN 16
#define INET6_ADDRSTRLEN 46

#endif

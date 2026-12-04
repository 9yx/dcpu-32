#ifndef _DCPU32_NETINET_IN_H
#define _DCPU32_NETINET_IN_H

#include <stdint.h>
#include <sys/socket.h>

typedef uint32_t in_addr_t;
typedef uint16_t in_port_t;
struct in_addr { in_addr_t s_addr; };
struct in6_addr { uint8_t s6_addr[16]; };
struct ip_mreq {
    struct in_addr imr_multiaddr;
    struct in_addr imr_interface;
};
struct ipv6_mreq {
    struct in6_addr ipv6mr_multiaddr;
    unsigned int ipv6mr_interface;
};

struct sockaddr_in {
    sa_family_t sin_family;
    in_port_t sin_port;
    struct in_addr sin_addr;
    unsigned char __padding[8];
};

struct sockaddr_in6 {
    sa_family_t sin6_family;
    in_port_t sin6_port;
    uint32_t sin6_flowinfo;
    struct in6_addr sin6_addr;
    uint32_t sin6_scope_id;
};

#define IPPROTO_IP 0
#define IPPROTO_TCP 6
#define IPPROTO_UDP 17
#define IPPROTO_IPV6 41
#define IPV6_JOIN_GROUP 20
#define IPV6_LEAVE_GROUP 21
#define IPV6_V6ONLY 26
#define IP_ADD_MEMBERSHIP 35
#define IP_DROP_MEMBERSHIP 36

#define INADDR_ANY ((in_addr_t)0)
#define INADDR_BROADCAST ((in_addr_t)0xffffffff)
#define IN6ADDR_ANY_INIT {{0}}
#define IN6ADDR_LOOPBACK_INIT {{0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1}}

#ifdef __cplusplus
extern "C" {
#endif
uint16_t htons(uint16_t hostshort);
uint32_t htonl(uint32_t hostlong);
uint16_t ntohs(uint16_t netshort);
uint32_t ntohl(uint32_t netlong);
extern const struct in6_addr in6addr_any;
extern const struct in6_addr in6addr_loopback;
#ifdef __cplusplus
}
#endif

#define INET_ADDRSTRLEN 16
#define INET6_ADDRSTRLEN 46

static inline int __dcpu_in6_zero_prefix(const struct in6_addr *address, unsigned length) {
    for (unsigned i = 0; i < length; ++i)
        if (address->s6_addr[i] != 0) return 0;
    return 1;
}

static inline int __dcpu_in6_loopback(const struct in6_addr *address) {
    return __dcpu_in6_zero_prefix(address, 15) && address->s6_addr[15] == 1;
}

static inline int __dcpu_in6_v4mapped(const struct in6_addr *address) {
    return __dcpu_in6_zero_prefix(address, 10) &&
           address->s6_addr[10] == 0xff && address->s6_addr[11] == 0xff;
}

static inline int __dcpu_in6_v4compat(const struct in6_addr *address) {
    const uint8_t *tail = address->s6_addr + 12;
    return __dcpu_in6_zero_prefix(address, 12) &&
           (tail[0] || tail[1] || tail[2] || tail[3] > 1);
}

static inline int __dcpu_in6_local_prefix(const struct in6_addr *address, unsigned prefix) {
    return address->s6_addr[0] == 0xfe && (address->s6_addr[1] & 0xc0) == prefix;
}

static inline int __dcpu_in6_mc_scope(const struct in6_addr *address, unsigned scope) {
    return address->s6_addr[0] == 0xff && (address->s6_addr[1] & 0x0f) == scope;
}

#define IN6_IS_ADDR_UNSPECIFIED(a) __dcpu_in6_zero_prefix((a), 16)
#define IN6_IS_ADDR_LOOPBACK(a) __dcpu_in6_loopback((a))
#define IN6_IS_ADDR_MULTICAST(a) ((a)->s6_addr[0] == 0xff)
#define IN6_IS_ADDR_LINKLOCAL(a) __dcpu_in6_local_prefix((a), 0x80)
#define IN6_IS_ADDR_SITELOCAL(a) __dcpu_in6_local_prefix((a), 0xc0)
#define IN6_IS_ADDR_V4MAPPED(a) __dcpu_in6_v4mapped((a))
#define IN6_IS_ADDR_V4COMPAT(a) __dcpu_in6_v4compat((a))

#define IN6_IS_ADDR_MC_NODELOCAL(a) __dcpu_in6_mc_scope((a), 1)
#define IN6_IS_ADDR_MC_LINKLOCAL(a) __dcpu_in6_mc_scope((a), 2)
#define IN6_IS_ADDR_MC_SITELOCAL(a) __dcpu_in6_mc_scope((a), 5)
#define IN6_IS_ADDR_MC_ORGLOCAL(a) __dcpu_in6_mc_scope((a), 8)
#define IN6_IS_ADDR_MC_GLOBAL(a) __dcpu_in6_mc_scope((a), 14)

#endif

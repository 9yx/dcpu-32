#include <arpa/inet.h>
#include <errno.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

void _start(void) {
    uint16_t (*volatile encode16)(uint16_t) = htons;
    uint32_t (*volatile encode32)(uint32_t) = htonl;
    uint16_t short_word = encode16(0x80ff);
    uint32_t long_word = encode32(0x01fe80ff);
    const unsigned char *s = (const unsigned char *)&short_word;
    const unsigned char *l = (const unsigned char *)&long_word;
    if (s[0] != 0x80 || s[1] != 0xff ||
        l[0] != 1 || l[1] != 0xfe || l[2] != 0x80 || l[3] != 0xff ||
        ntohs(short_word) != 0x80ff || ntohl(long_word) != 0x01fe80ff)
        _Exit(99);
    struct in_addr v4;
    struct in6_addr v6;
    char out[INET6_ADDRSTRLEN];
    if (inet_pton(AF_INET, "192.0.2.255", &v4) != 1 ||
        ntohl(v4.s_addr) != 0xc00002ff ||
        inet_ntop(AF_INET, &v4, out, 12) != out || strcmp(out, "192.0.2.255") ||
        inet_pton(AF_INET, "192.0.2.256", &v4) != 0 ||
        ntohl(v4.s_addr) != 0xc00002ff)
        _Exit(98);
    if (inet_pton(AF_INET6, "2001:0DB8:0:0:0:0:0:1", &v6) != 1 ||
        v6.s6_addr[0] != 0x20 || v6.s6_addr[15] != 1 ||
        inet_ntop(AF_INET6, &v6, out, sizeof out) != out || strcmp(out, "2001:db8::1") ||
        inet_pton(AF_INET6, "::ffff:192.0.2.1", &v6) != 1 ||
        inet_ntop(AF_INET6, &v6, out, sizeof out) != out || strcmp(out, "::ffff:192.0.2.1"))
        _Exit(97);
    errno = 0;
    if (inet_ntop(AF_INET, &v4, out, 11) || errno != ENOSPC ||
        inet_pton(AF_UNSPEC, "", &v6) != -1 || errno != EAFNOSUPPORT)
        _Exit(96);
    errno = 0;
    if (inet_ntop(AF_UNSPEC, &v6, out, sizeof out) || errno != EAFNOSUPPORT)
        _Exit(95);
    write(1, "network-order ok\n", 17);
    _Exit(0);
}

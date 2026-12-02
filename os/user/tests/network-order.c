#include <arpa/inet.h>
#include <errno.h>
#include <stdlib.h>
#include <string.h>
#include <sys/un.h>
#include <unistd.h>

static void check_ipv6_classes(void) {
    enum {
        UNSPECIFIED = 1, LOOPBACK = 2, V4COMPAT = 4, V4MAPPED = 8, LINKLOCAL = 16,
        SITELOCAL = 32, MULTICAST = 64, MC_NODELOCAL = 128, MC_LINKLOCAL = 256,
        MC_SITELOCAL = 512, MC_ORGLOCAL = 1024, MC_GLOBAL = 2048
    };
    static const struct { const char *text; unsigned classes; } cases[] = {
        {"::", UNSPECIFIED}, {"::1", LOOPBACK}, {"::2", V4COMPAT}, {"::1.0.0.0", V4COMPAT},
        {"::ffff:0.0.0.0", V4MAPPED}, {"fe7f::", 0}, {"fe80::", LINKLOCAL}, {"febf::", LINKLOCAL},
        {"fec0::", SITELOCAL}, {"feff::", SITELOCAL}, {"ff31::", MULTICAST | MC_NODELOCAL},
        {"ff02::", MULTICAST | MC_LINKLOCAL}, {"ff15::", MULTICAST | MC_SITELOCAL},
        {"ff08::", MULTICAST | MC_ORGLOCAL}, {"ff0e::", MULTICAST | MC_GLOBAL},
        {"ff03::", MULTICAST}, {"2002::", 0}
    };
    for (unsigned i = 0; i < sizeof cases / sizeof cases[0]; ++i) {
        struct in6_addr a;
        if (inet_pton(AF_INET6, cases[i].text, &a) != 1) _Exit(94);
        unsigned flags = 0;
        if (IN6_IS_ADDR_UNSPECIFIED(&a)) flags |= UNSPECIFIED;
        if (IN6_IS_ADDR_LOOPBACK(&a)) flags |= LOOPBACK;
        if (IN6_IS_ADDR_V4COMPAT(&a)) flags |= V4COMPAT;
        if (IN6_IS_ADDR_V4MAPPED(&a)) flags |= V4MAPPED;
        if (IN6_IS_ADDR_LINKLOCAL(&a)) flags |= LINKLOCAL;
        if (IN6_IS_ADDR_SITELOCAL(&a)) flags |= SITELOCAL;
        if (IN6_IS_ADDR_MULTICAST(&a)) flags |= MULTICAST;
        if (IN6_IS_ADDR_MC_NODELOCAL(&a)) flags |= MC_NODELOCAL;
        if (IN6_IS_ADDR_MC_LINKLOCAL(&a)) flags |= MC_LINKLOCAL;
        if (IN6_IS_ADDR_MC_SITELOCAL(&a)) flags |= MC_SITELOCAL;
        if (IN6_IS_ADDR_MC_ORGLOCAL(&a)) flags |= MC_ORGLOCAL;
        if (IN6_IS_ADDR_MC_GLOBAL(&a)) flags |= MC_GLOBAL;
        if (flags != cases[i].classes) _Exit(93);
    }
}

_Static_assert(sizeof(struct sockaddr_in) == 16 && offsetof(struct sockaddr_in, sin_addr) == 4,
               "guest IPv4 endpoint ABI");
_Static_assert(sizeof(struct sockaddr_in6) == 28 && offsetof(struct sockaddr_in6, sin6_addr) == 8 &&
               offsetof(struct sockaddr_in6, sin6_scope_id) == 24, "guest IPv6 endpoint ABI");
_Static_assert(sizeof(struct sockaddr_storage) >= sizeof(struct sockaddr_un) &&
               _Alignof(struct sockaddr_storage) >= _Alignof(struct sockaddr_in6) &&
               offsetof(struct sockaddr_storage, ss_family) == 0, "generic address storage");

static void check_socket_addresses(void) {
    static const struct in6_addr any = IN6ADDR_ANY_INIT;
    static const struct in6_addr loopback = IN6ADDR_LOOPBACK_INIT;
    if (memcmp(&in6addr_any, &any, sizeof any) ||
        memcmp(&in6addr_loopback, &loopback, sizeof loopback) ||
        !IN6_IS_ADDR_LOOPBACK(&in6addr_loopback) || !IN6_IS_ADDR_UNSPECIFIED(&in6addr_any))
        _Exit(92);
    struct sockaddr_storage storage;
    memset(&storage, 0xa5, sizeof storage);
    socklen_t len = sizeof storage;
    int fd = socket(AF_UNIX, SOCK_STREAM, 0);
    if (fd < 0 || getsockname(fd, (struct sockaddr *)&storage, &len) ||
        storage.ss_family != AF_UNIX || len != offsetof(struct sockaddr_un, sun_path) ||
        ((const unsigned char *)&storage)[len] != 0xa5)
        _Exit(91);
    const struct sockaddr_un named = {.sun_family = AF_UNIX, .sun_path = "/tmp/storage.sock"};
    const socklen_t address_len = offsetof(struct sockaddr_un, sun_path) + sizeof "/tmp/storage.sock";
    len = sizeof storage;
    if (bind(fd, (const struct sockaddr *)&named, address_len) ||
        getsockname(fd, (struct sockaddr *)&storage, &len) || len != address_len ||
        memcmp(&storage, &named, address_len) || ((const unsigned char *)&storage)[len] != 0xa5 ||
        unlink(named.sun_path) || close(fd))
        _Exit(90);
}

static void check_socket_mark(void) {
    const int types[] = {SOCK_STREAM, SOCK_DGRAM, SOCK_SEQPACKET};
    for (unsigned i = 0; i < sizeof types / sizeof types[0]; ++i) {
        int fds[2];
        char byte = 0;
        if (socketpair(AF_UNIX, types[i], 0, fds) || sockatmark(fds[1]) != 0 ||
            send(fds[0], "x", 1, 0) != 1 || sockatmark(fds[1]) != 0 ||
            recv(fds[1], &byte, 1, 0) != 1 || byte != 'x' || close(fds[0]) || close(fds[1]))
            _Exit(89);
        if (sockatmark(fds[1]) != -1 || errno != EBADF) _Exit(88);
    }
    if (sockatmark(STDOUT_FILENO) != -1 || errno != ENOTTY) _Exit(87);
}

/* The native DCPU-32 ABI passes an aggregate by address of a caller-owned copy. */
extern char *native_inet_ntoa(const struct in_addr *copy) __asm__("inet_ntoa");

static void legacy_ipv4(void) {
    const char *forms[] = {"192.0.2.255", "0300.0.0X2ff", "192.767", "0xc00002ff"};
    for (unsigned i = 0; i < sizeof forms / sizeof *forms; ++i) {
        struct in_addr address = {inet_addr(forms[i])};
        if (ntohl(address.s_addr) != 0xc00002ffU ||
            strcmp(inet_ntoa(address), "192.0.2.255") ||
            strcmp(native_inet_ntoa(&address), "192.0.2.255")) _Exit(95);
    }
    const char *invalid[] = {"", "0x", "+1", "08", "1..2", "1.", "256.0.0.1",
                             "1.0x1000000", "1.2.65536", "1.2.3.256",
                             "1.2.3.4.5", "4294967296"};
    for (unsigned i = 0; i < sizeof invalid / sizeof *invalid; ++i)
        if (inet_addr(invalid[i]) != (in_addr_t)-1) _Exit(96);
    struct in_addr broadcast = {inet_addr("255.255.255.255")};
    if (broadcast.s_addr != INADDR_BROADCAST ||
        strcmp(inet_ntoa(broadcast), "255.255.255.255")) _Exit(97);
}

void _start(void) {
    legacy_ipv4();
    check_socket_mark();
    check_socket_addresses();
    check_ipv6_classes();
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

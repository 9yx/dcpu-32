#include <arpa/inet.h>
#include <errno.h>
#include <fcntl.h>
#include <netdb.h>
#include <pthread.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

static void check(int ok) { if (!ok) _Exit(99); }

static void host_database(void) {
    int fd = dup(0);
    check(fd >= 0 && close(fd) == 0);
    sethostent(1);
    int flags = fcntl(fd, F_GETFD);
    check(flags >= 0 && (flags & FD_CLOEXEC));
    struct hostent *h = gethostent();
    unsigned char ip[16];
    check(h && !strcmp(h->h_name, "localhost") && !h->h_aliases[0]);
    check(h->h_addrtype == AF_INET && h->h_length == 4 && !h->h_addr_list[1]);
    check(inet_pton(AF_INET, "127.0.0.1", ip) == 1 && !memcmp(h->h_addr_list[0], ip, 4));
    struct addrinfo *resolved;
    check(!getaddrinfo("guest", "http", 0, &resolved));
    freeaddrinfo(resolved);
    h = gethostent();
    check(h && !strcmp(h->h_name, "localhost") && h->h_addrtype == AF_INET6 && h->h_length == 16);
    check(inet_pton(AF_INET6, "::1", ip) == 1 && !memcmp(h->h_addr_list[0], ip, 16));
    int seen = 0;
    while ((h = gethostent())) {
        check(strcmp(h->h_name, "invalid-record"));
        if (strcmp(h->h_name, "enumeration.example")) continue;
        check(!strcmp(h->h_aliases[0], "alias") && strlen(h->h_aliases[1]) == 700 && !h->h_aliases[2]);
        check(inet_pton(AF_INET6, "2001:db8::fe", ip) == 1 && !memcmp(h->h_addr_list[0], ip, 16));
        check(!h->h_addr_list[1]);
        seen++;
    }
    check(seen == 1 && !gethostent());
    sethostent(0);
    h = gethostent();
    check(h && h->h_addrtype == AF_INET && !strcmp(h->h_name, "localhost"));
    endhostent();
    check(fcntl(fd, F_GETFD) == -1 && errno == EBADF);
}

static void *addresses(void *argument) {
    struct addrinfo hints = {.ai_flags = AI_CANONNAME};
    struct addrinfo *list;
    check(!getaddrinfo("DuAl", "domain", &hints, &list));
    check(list && list->ai_canonname && !strcmp(list->ai_canonname, "dual.example"));
    int mask = 0, count = 0;
    for (struct addrinfo *p = list; p; p = p->ai_next) {
        char host[64], service[8];
        check(p == list || !p->ai_canonname);
        check(!getnameinfo(p->ai_addr, p->ai_addrlen, host, sizeof host, service, sizeof service,
                           NI_NUMERICHOST | NI_NUMERICSERV));
        int v6 = p->ai_family == AF_INET6, udp = p->ai_socktype == SOCK_DGRAM;
        check(!strcmp(host, v6 ? "2001:db8::23" : "192.0.2.23") && !strcmp(service, "53"));
        check(p->ai_protocol == (udp ? IPPROTO_UDP : IPPROTO_TCP));
        mask |= 1 << (2*v6 + udp);
        count++;
    }
    check(count == 4 && mask == 15);
    struct addrinfo *tail = list->ai_next;
    list->ai_next = 0;
    errno = EACCES;
    freeaddrinfo(list);
    freeaddrinfo(tail);
    freeaddrinfo(0);
    check(errno == EACCES);
    return argument;
}

void _start(void) {
    host_database();
    struct addrinfo h = {.ai_family = AF_INET6, .ai_socktype = SOCK_STREAM, .ai_flags = AI_V4MAPPED};
    struct addrinfo *r;
    check(!getaddrinfo("dual", "www", &h, &r) && !r->ai_next);
    struct sockaddr_in6 *s6 = (struct sockaddr_in6 *)r->ai_addr;
    check(!IN6_IS_ADDR_V4MAPPED(&s6->sin6_addr) && ntohs(s6->sin6_port) == 80);
    freeaddrinfo(r);
    h.ai_flags |= AI_ALL;
    check(!getaddrinfo("dual", 0, &h, &r) && r->ai_next && !r->ai_next->ai_next);
    check(IN6_IS_ADDR_V4MAPPED(&((struct sockaddr_in6 *)r->ai_next->ai_addr)->sin6_addr));
    freeaddrinfo(r);
    h.ai_flags = AI_V4MAPPED;
    check(!getaddrinfo("guest", "65535", &h, &r) && !r->ai_next);
    s6 = (struct sockaddr_in6 *)r->ai_addr;
    check(IN6_IS_ADDR_V4MAPPED(&s6->sin6_addr) && ntohs(s6->sin6_port) == 65535);
    freeaddrinfo(r);
    h.ai_flags = AI_NUMERICHOST | AI_CANONNAME | AI_NUMERICSERV;
    check(!getaddrinfo("fe80::a%42", "0", &h, &r));
    check(((struct sockaddr_in6 *)r->ai_addr)->sin6_scope_id == 42 && !strcmp(r->ai_canonname, "fe80::a%42"));
    freeaddrinfo(r);
    check(getaddrinfo("localhost", "80", &h, &r) == EAI_NONAME && !r);
    check(getaddrinfo("::1", "http", &h, &r) == EAI_NONAME && !r);
    h.ai_family = AF_INET;
    h.ai_flags = AI_PASSIVE;
    check(!getaddrinfo(0, "0", &h, &r) && ((struct sockaddr_in *)r->ai_addr)->sin_addr.s_addr == INADDR_ANY);
    freeaddrinfo(r);
    h.ai_flags = 0;
    check(!getaddrinfo(0, "0", &h, &r) && ntohl(((struct sockaddr_in *)r->ai_addr)->sin_addr.s_addr) == 0x7f000001);
    freeaddrinfo(r);
    check(getaddrinfo(0, 0, &h, &r) == EAI_NONAME && !r);
    check(getaddrinfo("missing", 0, 0, &r) == EAI_NONAME && !r);
    check(getaddrinfo("127.0.0.1", "65536", &h, &r) == EAI_SERVICE && !r);
    h.ai_socktype = SOCK_DGRAM;
    check(getaddrinfo("localhost", "www", &h, &r) == EAI_SERVICE && !r);
    check(!getaddrinfo("127.0.0.1", "domain", 0, &r) && r->ai_next && !r->ai_next->ai_next);
    freeaddrinfo(r);
    h.ai_socktype = 0;
    h.ai_protocol = IPPROTO_UDP;
    check(!getaddrinfo("127.0.0.1", "53", &h, &r) && !r->ai_next);
    check(r->ai_socktype == SOCK_DGRAM && r->ai_protocol == IPPROTO_UDP);
    freeaddrinfo(r);
    h.ai_protocol = 0;
    h.ai_flags = AI_ADDRCONFIG;
    check(getaddrinfo("localhost", 0, &h, &r) == EAI_NONAME && !r);
    h.ai_flags = 128;
    check(getaddrinfo("localhost", 0, &h, &r) == EAI_BADFLAGS && !r);
    h.ai_flags = 0;
    h.ai_family = AF_UNIX;
    check(getaddrinfo("localhost", 0, &h, &r) == EAI_FAMILY && !r);
    h.ai_family = AF_UNSPEC;
    h.ai_socktype = SOCK_SEQPACKET;
    check(getaddrinfo("localhost", 0, &h, &r) == EAI_SOCKTYPE && !r);

    pthread_t t;
    check(!pthread_create(&t, 0, addresses, &h));
    addresses(0);
    void *result;
    check(!pthread_join(t, &result) && result == &h);
    write(1, "addrinfo ok\n", 12);
    _Exit(0);
}

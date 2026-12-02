#include <arpa/inet.h>
#include <netdb.h>
#include <pthread.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

static void check(int ok) { if (!ok) _Exit(99); }

static void *reverse_lookup(void *transport) {
    char host[64], service[32];
    struct sockaddr_in addr = {.sin_family = AF_INET, .sin_port = htons(1053)};
    check(inet_pton(AF_INET, "192.0.2.19", &addr.sin_addr) == 1);
    int flags = transport ? NI_DGRAM : 0;
    for (int i = 0; i < 4; ++i) {
        check(!getnameinfo((struct sockaddr *)&addr, sizeof(addr), host, sizeof(host),
                           service, sizeof(service), flags | NI_NOFQDN));
        check(!strcmp(host, "guest.example") && !strcmp(service, transport ? "datagram" : "stream"));
    }
    return transport;
}

void _start(void) {
    char host[64], service[32];
    struct sockaddr_in addr = {.sin_family = AF_INET, .sin_port = htons(80)};
    struct sockaddr *sa = (struct sockaddr *)&addr;
    check(inet_pton(AF_INET, "127.0.0.1", &addr.sin_addr) == 1);
    check(!getnameinfo(sa, sizeof(addr), host, sizeof(host), service, sizeof(service), 0));
    check(!strcmp(host, "localhost") && !strcmp(service, "http"));
    check(!getnameinfo(sa, sizeof(addr), host, 10, service, 3, NI_NUMERICHOST | NI_NUMERICSERV));
    check(!strcmp(host, "127.0.0.1") && !strcmp(service, "80"));
    host[0] = '!';
    check(!getnameinfo(sa, sizeof(addr), host, 0, service, sizeof(service), 0));
    check(host[0] == '!' && !strcmp(service, "http"));
    struct sockaddr unsupported = {.sa_family = AF_UNIX};
    check(getnameinfo(&unsupported, sizeof(unsupported), host, sizeof(host), 0, 0, 0) == EAI_FAMILY);
    host[9] = '!';
    check(getnameinfo(sa, sizeof(addr), host, 9, 0, 0, NI_NUMERICHOST) == EAI_OVERFLOW && host[9] == '!');
    check(getnameinfo(sa, sizeof(addr), 0, 0, service, 2, NI_NUMERICSERV) == EAI_OVERFLOW);
    check(getnameinfo(sa, sizeof(addr), 0, 0, 0, 0, 0) == EAI_NONAME);
    check(getnameinfo(sa, sizeof(addr)-1, host, sizeof(host), 0, 0, 0) == EAI_FAMILY);
    check(getnameinfo(sa, sizeof(addr), host, sizeof(host), 0, 0, 1024) == EAI_BADFLAGS);
    check(inet_pton(AF_INET, "127.0.0.2", &addr.sin_addr) == 1);
    check(!getnameinfo(sa, sizeof(addr), host, sizeof(host), 0, 0, NI_NOFQDN));
    check(!strcmp(host, "local"));
    addr.sin_port = htons(65535);
    check(inet_pton(AF_INET, "198.51.100.4", &addr.sin_addr) == 1);
    check(getnameinfo(sa, sizeof(addr), host, sizeof(host), 0, 0, NI_NAMEREQD) == EAI_NONAME);
    check(!getnameinfo(sa, sizeof(addr), host, sizeof(host), service, sizeof(service), 0));
    check(!strcmp(host, "198.51.100.4") && !strcmp(service, "65535"));

    struct sockaddr_in6 addr6 = {.sin6_family = AF_INET6};
    sa = (struct sockaddr *)&addr6;
    check(inet_pton(AF_INET6, "::1", &addr6.sin6_addr) == 1);
    check(!getnameinfo(sa, sizeof(addr6), host, sizeof(host), 0, 0, NI_NAMEREQD));
    check(!strcmp(host, "localhost"));
    const char *embedded[] = {"::ffff:192.0.2.19", "::192.0.2.19"};
    for (unsigned i = 0; i < 2; ++i) {
        check(inet_pton(AF_INET6, embedded[i], &addr6.sin6_addr) == 1);
        check(!getnameinfo(sa, sizeof(addr6), host, sizeof(host), 0, 0, NI_NAMEREQD));
        check(!strcmp(host, "guest.example"));
    }
    check(inet_pton(AF_INET6, "::", &addr6.sin6_addr) == 1);
    check(getnameinfo(sa, sizeof(addr6), host, sizeof(host), 0, 0, NI_NAMEREQD) == EAI_NONAME);
    check(inet_pton(AF_INET6, "fe80::a", &addr6.sin6_addr) == 1);
    addr6.sin6_scope_id = 123;
    check(!getnameinfo(sa, sizeof(addr6), host, sizeof(host), 0, 0, NI_NUMERICHOST | NI_NUMERICSCOPE));
    check(!strcmp(host, "fe80::a%123"));

    setservent(1);
    check(getservent()->s_port == htons(22));
    pthread_t thread;
    check(!pthread_create(&thread, 0, reverse_lookup, &addr));
    reverse_lookup(0);
    void *result;
    check(!pthread_join(thread, &result) && result == &addr);
    check(getservent()->s_port == htons(53));
    endservent();
    write(1, "nameinfo ok\n", 12);
    _Exit(0);
}

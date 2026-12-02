#include <arpa/inet.h>
#include <errno.h>
#include <netdb.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

static void check(int ok) { if (!ok) _Exit(99); }

void _start(void) {
    const struct { int code; const char *description; } errors[] = {
        {EAI_BADFLAGS, "Invalid address lookup flags"},
        {EAI_NONAME, "Name or service is unknown"},
        {EAI_AGAIN, "Temporary failure in name resolution"},
        {EAI_FAIL, "Unrecoverable name resolution failure"},
        {EAI_FAMILY, "Unsupported address family or invalid address length"},
        {EAI_SOCKTYPE, "Unsupported socket type"},
        {EAI_SERVICE, "Service unavailable for socket type"},
        {EAI_MEMORY, "Memory allocation failure"},
        {EAI_SYSTEM, "System error"},
        {EAI_OVERFLOW, "Result exceeds buffer capacity"},
    };
    errno = EACCES;
    for (size_t i = 0; i < sizeof(errors) / sizeof(errors[0]); ++i)
        check(!strcmp(gai_strerror(errors[i].code), errors[i].description));
    check(!strcmp(gai_strerror(0), "Unknown address lookup error"));
    check(!strcmp(gai_strerror(12345), "Unknown address lookup error") && errno == EACCES);

    setprotoent(1);
    check(getprotoent()->p_proto == 0);
    setnetent(1);
    struct netent *net = getnetent();
    check(net && net->n_addrtype == AF_INET && net->n_net == 127);
    check(!strcmp(net->n_name, "loopback") && !strcmp(net->n_aliases[0], "loop"));
    net = getnetbyname(net->n_aliases[0]);
    check(net && net->n_net == 127 && !net->n_aliases[1]);
    net = getnetent();
    check(net && net->n_net == 0xac10 && !strcmp(net->n_name, "private"));
    net = getnetbyaddr(0xc00002, AF_INET);
    check(net && !strcmp(net->n_aliases[0], "sample-net") && strlen(net->n_aliases[1]) == 650);
    net = getnetent();
    check(net && net->n_net == UINT32_MAX && !net->n_aliases[0]);
    check(!getnetent() && !getnetent() && !getnetbyaddr(127, AF_INET6));
    setnetent(0);
    check(getnetent()->n_net == 127);
    endnetent();
    check(!getnetbyname("missing") && getprotoent()->p_proto == 1);
    setprotoent(1);
    struct protoent *entry = getprotoent();
    check(entry && !strcmp(entry->p_name, "ip") && entry->p_proto == 0);
    entry = getprotobyname("UDP");
    check(entry && entry->p_proto == 17 && !strcmp(entry->p_name, "udp"));
    entry = getprotobyname(entry->p_name);
    check(entry && !strcmp(entry->p_aliases[0], "UDP") && !entry->p_aliases[1]);
    entry = getprotobynumber(222);
    check(entry && !strcmp(entry->p_name, "guest-test"));
    check(!strcmp(entry->p_aliases[0], "alias") && !strcmp(entry->p_aliases[1], "second"));
    check(entry->p_aliases[2] && strlen(entry->p_aliases[2]) == 600 && !entry->p_aliases[3]);
    entry = getprotoent();
    check(entry && entry->p_proto == 223 && !entry->p_aliases[0]);
    check(!getprotoent() && !getprotoent());
    setprotoent(0);
    check(getprotoent()->p_proto == 0);
    endprotoent();
    check(!getprotobyname("missing") && !getprotobynumber(-1));
    check(getprotobyname("alias")->p_proto == 222);
    endprotoent();
    setservent(1);
    struct servent *svc = getservent();
    check(svc && !strcmp(svc->s_name, "ssh") && svc->s_port == htons(22));
    check(getprotobyname("tcp")->p_proto == 6);
    svc = getservent();
    check(svc && !strcmp(svc->s_proto, "tcp") && svc->s_port == htons(53));
    svc = getservbyname(svc->s_aliases[0], "udp");
    check(svc && !strcmp(svc->s_name, "domain") && !strcmp(svc->s_proto, "udp"));
    svc = getservbyport(svc->s_port, svc->s_proto);
    check(svc && !strcmp(svc->s_aliases[0], "nameserver") && !svc->s_aliases[1]);
    check(!getservbyname("http", "udp") && !getservbyport(-1, 0));
    svc = getservbyname("www", 0);
    check(svc && svc->s_port == htons(80));
    svc = getservbyport(htons(65432), 0);
    check(svc && !strcmp(svc->s_name, "test-service") && strlen(svc->s_aliases[0]) == 600);
    check(!getservent() && !getservent());
    setservent(0);
    svc = getservent();
    check(svc && !strcmp(svc->s_name, "ssh"));
    endservent();
    check(!getservbyname("bad", 0));
    endservent();
    write(1, "protocol-db ok\n", 15);
    _Exit(0);
}

#include <netdb.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

static void check(int ok) { if (!ok) _Exit(99); }

void _start(void) {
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
    write(1, "protocol-db ok\n", 15);
    _Exit(0);
}

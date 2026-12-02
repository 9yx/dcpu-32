#include <arpa/inet.h>
#include <stdlib.h>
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
    write(1, "network-order ok\n", 17);
    _Exit(0);
}

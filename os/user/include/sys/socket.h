#ifndef _DCPU32_SYS_SOCKET_H
#define _DCPU32_SYS_SOCKET_H

#define AF_UNIX 1
#define AF_LOCAL AF_UNIX
#define SOCK_STREAM 1
#define SOCK_DGRAM 2
#define SOCK_SEQPACKET 5
#define SOCK_NONBLOCK 0x800
#define SOCK_CLOEXEC 0x80000
#define SOCK_CLOFORK 0x1000000
#define SHUT_RD 0
#define SHUT_WR 1
#define SHUT_RDWR 2

#ifdef __cplusplus
extern "C" {
#endif

int socketpair(int domain, int type, int protocol, int fds[2]);
int shutdown(int socket, int how);

#ifdef __cplusplus
}
#endif
#endif

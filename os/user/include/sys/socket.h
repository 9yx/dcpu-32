#ifndef _DCPU32_SYS_SOCKET_H
#define _DCPU32_SYS_SOCKET_H

#include <sys/types.h>
#include <sys/uio.h>

#define AF_UNSPEC 0
#define AF_UNIX 1
#define AF_LOCAL AF_UNIX
#define AF_INET 2
#define AF_INET6 10
#define AF_NETLINK 16
#define PF_NETLINK AF_NETLINK
#define SOCK_STREAM 1
#define SOCK_DGRAM 2
#define SOCK_RAW 3
#define SOCK_SEQPACKET 5
#define SOCK_NONBLOCK 0x800
#define SOCK_CLOEXEC 0x80000
#define SOCK_CLOFORK 0x1000000
#define SHUT_RD 0
#define SHUT_WR 1
#define SHUT_RDWR 2
#define MSG_OOB 0x0001
#define MSG_PEEK 0x0002
#define MSG_CTRUNC 0x0008
#define MSG_TRUNC 0x0020
#define MSG_DONTWAIT 0x0040
#define MSG_EOR 0x0080
#define MSG_WAITALL 0x0100
#define MSG_NOSIGNAL 0x4000
#define MSG_CMSG_CLOFORK 0x20000000
#define MSG_CMSG_CLOEXEC 0x40000000
#define SOMAXCONN 8
#define SOL_SOCKET 1
#define SO_ATTACH_BPF 50
#define SO_DETACH_BPF 27
#define SO_REUSEADDR 2
#define SCM_RIGHTS 1
#define SO_TYPE 3
#define SO_ERROR 4
#define SO_BROADCAST 6
#define SO_SNDBUF 7
#define SO_RCVBUF 8
#define SO_RCVTIMEO 20
#define SO_SNDTIMEO 21
#define SO_ACCEPTCONN 30

typedef unsigned short sa_family_t;
typedef unsigned int socklen_t;

struct sockaddr {
    sa_family_t sa_family;
    char sa_data[14];
};

struct __attribute__((__aligned__(8))) sockaddr_storage {
    sa_family_t ss_family;
    unsigned char __storage[128 - sizeof(sa_family_t)];
};

struct msghdr {
    void *msg_name;
    socklen_t msg_namelen;
    struct iovec *msg_iov;
    int msg_iovlen;
    void *msg_control;
    socklen_t msg_controllen;
    int msg_flags;
};

struct cmsghdr {
    socklen_t cmsg_len;
    int cmsg_level;
    int cmsg_type;
};

#define CMSG_ALIGN(length) (((size_t)(length) + sizeof(size_t) - 1) & ~(sizeof(size_t) - 1))
#define CMSG_LEN(length) (CMSG_ALIGN(sizeof(struct cmsghdr)) + (length))
#define CMSG_SPACE(length) (CMSG_ALIGN(sizeof(struct cmsghdr)) + CMSG_ALIGN(length))
#define CMSG_DATA(header) ((unsigned char *)(header) + CMSG_LEN(0))

static inline struct cmsghdr *__dcpu_cmsg_firsthdr(const struct msghdr *message) {
    return message->msg_controllen >= CMSG_LEN(0) ? (struct cmsghdr *)message->msg_control : 0;
}

static inline struct cmsghdr *__dcpu_cmsg_nxthdr(const struct msghdr *message, const struct cmsghdr *header) {
    __UINTPTR_TYPE__ base = (__UINTPTR_TYPE__)message->msg_control;
    __UINTPTR_TYPE__ address = (__UINTPTR_TYPE__)header;
    if (!base || address < base || address - base > message->msg_controllen)
        return 0;
    size_t remaining = message->msg_controllen - (address - base);
    if (remaining < CMSG_LEN(0) || header->cmsg_len < CMSG_LEN(0) || header->cmsg_len > remaining - CMSG_LEN(0))
        return 0;
    size_t next = CMSG_ALIGN(header->cmsg_len);
    return next <= remaining - CMSG_LEN(0) ? (struct cmsghdr *)((unsigned char *)header + next) : 0;
}

#define CMSG_FIRSTHDR(message) __dcpu_cmsg_firsthdr(message)
#define CMSG_NXTHDR(message, header) __dcpu_cmsg_nxthdr(message, header)

#ifdef __cplusplus
extern "C" {
#endif

int socket(int domain, int type, int protocol);
int bind(int socket, const struct sockaddr *address, socklen_t length);
int connect(int socket, const struct sockaddr *address, socklen_t length);
int listen(int socket, int backlog);
int accept(int socket, struct sockaddr *address, socklen_t *length);
int accept4(int socket, struct sockaddr *address, socklen_t *length, int flags);
int getsockname(int socket, struct sockaddr *address, socklen_t *length);
int getpeername(int socket, struct sockaddr *address, socklen_t *length);
int getsockopt(int socket, int level, int option, void *value, socklen_t *length);
int setsockopt(int socket, int level, int option, const void *value, socklen_t length);
int sockatmark(int socket);
int socketpair(int domain, int type, int protocol, int fds[2]);
ssize_t send(int socket, const void *buffer, size_t length, int flags);
ssize_t recv(int socket, void *buffer, size_t length, int flags);
ssize_t sendto(int socket, const void *buffer, size_t length, int flags, const struct sockaddr *address, socklen_t address_length);
ssize_t recvfrom(int socket, void *buffer, size_t length, int flags, struct sockaddr *address, socklen_t *address_length);
ssize_t sendmsg(int socket, const struct msghdr *message, int flags);
ssize_t recvmsg(int socket, struct msghdr *message, int flags);
int shutdown(int socket, int how);

#ifdef __cplusplus
}
#endif
#endif

#ifndef _DCPU_LINUX_NETLINK_H
#define _DCPU_LINUX_NETLINK_H
#include <sys/socket.h>
#include <stdint.h>
struct sockaddr_nl { sa_family_t nl_family; uint16_t nl_pad; uint32_t nl_pid, nl_groups; };
struct nlmsghdr { uint32_t nlmsg_len; uint16_t nlmsg_type, nlmsg_flags; uint32_t nlmsg_seq, nlmsg_pid; };
struct nlmsgerr { int error; struct nlmsghdr msg; };
#define SOL_NETLINK 270
#define NETLINK_ADD_MEMBERSHIP 1
#define NETLINK_DROP_MEMBERSHIP 2
#define NETLINK_ROUTE 0
#define NLMSG_NOOP 1
#define NLMSG_ERROR 2
#define NLMSG_DONE 3
#define NLM_F_REQUEST 1
#define NLM_F_MULTI 2
#define NLM_F_ACK 4
#define NLM_F_ROOT 0x100
#define NLM_F_MATCH 0x200
#define NLM_F_DUMP (NLM_F_ROOT|NLM_F_MATCH)
#define NLM_F_REPLACE 0x100
#define NLM_F_EXCL 0x200
#define NLM_F_CREATE 0x400
#define NLMSG_ALIGN(n) (((n)+3U)&~3U)
#define NLMSG_HDRLEN ((int)NLMSG_ALIGN(sizeof(struct nlmsghdr)))
#define NLMSG_LENGTH(n) ((n)+NLMSG_HDRLEN)
#define NLMSG_SPACE(n) NLMSG_ALIGN(NLMSG_LENGTH(n))
#define NLMSG_DATA(h) ((void *)((char *)(h)+NLMSG_HDRLEN))
#define NLMSG_OK(h,n) ((n)>=(int)sizeof(struct nlmsghdr) && (h)->nlmsg_len>=sizeof(struct nlmsghdr) && (h)->nlmsg_len<=(unsigned)(n))
#define NLMSG_NEXT(h,n) ((n)-=NLMSG_ALIGN((h)->nlmsg_len),(struct nlmsghdr *)((char *)(h)+NLMSG_ALIGN((h)->nlmsg_len)))
#define NLMSG_PAYLOAD(h,n) ((h)->nlmsg_len-NLMSG_SPACE(n))
#endif

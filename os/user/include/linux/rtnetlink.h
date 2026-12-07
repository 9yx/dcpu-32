#ifndef _DCPU_LINUX_RTNETLINK_H
#define _DCPU_LINUX_RTNETLINK_H
#include <linux/netlink.h>
struct rtgenmsg { uint8_t rtgen_family; };
struct ifinfomsg { uint8_t ifi_family, __ifi_pad; uint16_t ifi_type; int ifi_index; unsigned ifi_flags, ifi_change; };
struct ifaddrmsg { uint8_t ifa_family, ifa_prefixlen, ifa_flags, ifa_scope; uint32_t ifa_index; };
struct rtmsg { uint8_t rtm_family,rtm_dst_len,rtm_src_len,rtm_tos,rtm_table,rtm_protocol,rtm_scope,rtm_type; uint32_t rtm_flags; };
struct rtattr { uint16_t rta_len, rta_type; };
#define RTA_ALIGN(n) (((n)+3U)&~3U)
#define RTA_LENGTH(n) (RTA_ALIGN(sizeof(struct rtattr))+(n))
#define RTA_SPACE(n) RTA_ALIGN(RTA_LENGTH(n))
#define RTA_DATA(a) ((void *)((char *)(a)+RTA_LENGTH(0)))
#define RTA_PAYLOAD(a) ((int)((a)->rta_len-RTA_LENGTH(0)))
#define RTA_OK(a,n) ((n)>=(int)sizeof(struct rtattr) && (a)->rta_len>=sizeof(struct rtattr) && (a)->rta_len<=(n))
#define RTA_NEXT(a,n) ((n)-=RTA_ALIGN((a)->rta_len),(struct rtattr *)((char *)(a)+RTA_ALIGN((a)->rta_len)))
#define RTM_RTA(r) ((struct rtattr *)((char *)(r)+NLMSG_ALIGN(sizeof(struct rtmsg))))
#define RTM_PAYLOAD(h) NLMSG_PAYLOAD((h),sizeof(struct rtmsg))
#define IFLA_RTA(r) ((struct rtattr *)((char *)(r)+NLMSG_ALIGN(sizeof(struct ifinfomsg))))
#define IFA_RTA(r) ((struct rtattr *)((char *)(r)+NLMSG_ALIGN(sizeof(struct ifaddrmsg))))
#define RTM_NEWLINK 16
#define RTM_GETLINK 18
#define RTM_NEWADDR 20
#define RTM_DELADDR 21
#define RTM_GETADDR 22
#define RTMGRP_LINK 1
#define RTMGRP_IPV4_IFADDR 0x10
#define RTMGRP_IPV4_ROUTE 0x40
#define RTMGRP_IPV6_IFADDR 0x100
#define RTMGRP_IPV6_ROUTE 0x400
#define RTM_NEWROUTE 24
#define RTM_DELROUTE 25
#define RTM_GETROUTE 26
#define RTA_DST 1
#define RTA_OIF 4
#define RTA_GATEWAY 5
#define RTA_TABLE 15
#define RT_TABLE_MAIN 254
#define RTN_UNICAST 1
#define RTPROT_STATIC 4
#define RT_SCOPE_UNIVERSE 0
#define RT_SCOPE_LINK 253
#define IFA_ADDRESS 1
#define IFA_LOCAL 2
#define IFLA_ADDRESS 1
#define IFLA_IFNAME 3
#define IFLA_MTU 4
#define IFLA_OPERSTATE 16
#endif

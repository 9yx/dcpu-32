#ifndef _DCPU_LINUX_CAPABILITY_H
#define _DCPU_LINUX_CAPABILITY_H
#include <stdint.h>
#define _LINUX_CAPABILITY_VERSION_1 0x19980330U
#define _LINUX_CAPABILITY_VERSION_2 0x20071026U
#define _LINUX_CAPABILITY_VERSION_3 0x20080522U
#define _LINUX_CAPABILITY_U32S_1 1
#define _LINUX_CAPABILITY_U32S_2 2
#define _LINUX_CAPABILITY_U32S_3 2
#define CAP_CHOWN 0
#define CAP_DAC_OVERRIDE 1
#define CAP_DAC_READ_SEARCH 2
#define CAP_MKNOD 27
#define CAP_FOWNER 3
#define CAP_FSETID 4
#define CAP_KILL 5
#define CAP_SETGID 6
#define CAP_SETUID 7
#define CAP_SETFCAP 31
#define CAP_SETPCAP 8
#define CAP_NET_ADMIN 12
#define CAP_SYS_PTRACE 19
#define CAP_SYS_ADMIN 21
#define CAP_SYS_NICE 23
#define CAP_SYS_RESOURCE 24
#define CAP_SYS_TIME 25
typedef struct __user_cap_header_struct {
    uint32_t version;
    int pid;
} *cap_user_header_t;
typedef struct __user_cap_data_struct {
    uint32_t effective, permitted, inheritable;
} *cap_user_data_t;
#ifdef __cplusplus
extern "C" {
#endif
int capget(cap_user_header_t, cap_user_data_t);
int capset(cap_user_header_t, const struct __user_cap_data_struct *);
#ifdef __cplusplus
}
#endif
#endif

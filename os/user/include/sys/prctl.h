#ifndef _DCPU_SYS_PRCTL_H
#define _DCPU_SYS_PRCTL_H
#define PR_GET_SECCOMP 21
#define PR_SET_SECCOMP 22
#define PR_SET_NO_NEW_PRIVS 38
#define PR_GET_NO_NEW_PRIVS 39
#ifdef __cplusplus
extern "C" {
#endif
int prctl(int, ...);
#ifdef __cplusplus
}
#endif
#endif

#ifndef DCPU32_SYS_PIDFD_H
#define DCPU32_SYS_PIDFD_H
#include <fcntl.h>
#include <signal.h>
#include <sys/types.h>

#define PIDFD_NONBLOCK O_NONBLOCK
#ifdef __cplusplus
extern "C" {
#endif
int pidfd_open(pid_t pid, unsigned int flags);
int pidfd_send_signal(int fd, int signal, siginfo_t *info, unsigned int flags);
#ifdef __cplusplus
}
#endif
#endif

#ifndef _DCPU32_SYS_WAIT_H
#define _DCPU32_SYS_WAIT_H

#include <sys/types.h>

#define WNOHANG 1
#define WIFEXITED(status) (((status) & 0xff) == 0)
#define WEXITSTATUS(status) (((status) >> 8) & 0xff)
static inline int __dcpu_wifsignaled(int status) {
    int signal_number = status & 0x7f;
    return signal_number != 0 && signal_number != 0x7f;
}
#define WIFSIGNALED(status) __dcpu_wifsignaled(status)
#define WTERMSIG(status) ((status) & 0x7f)

#ifdef __cplusplus
extern "C" {
#endif
pid_t wait(int *status);
pid_t waitpid(pid_t pid, int *status, int options);
#ifdef __cplusplus
}
#endif
#endif

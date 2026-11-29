#ifndef _DCPU32_SYS_WAIT_H
#define _DCPU32_SYS_WAIT_H

#include <signal.h>

typedef enum {
    P_ALL = 0,
    P_PID = 1,
    P_PGID = 2
} idtype_t;

#define WNOHANG 1
#define WUNTRACED 2
#define WCONTINUED 4
#define WEXITED 8
#define WNOWAIT 16
#define WSTOPPED WUNTRACED
#define WIFEXITED(status) (((status) & 0xff) == 0)
#define WEXITSTATUS(status) (((status) >> 8) & 0xff)
static inline int __dcpu_wifsignaled(int status) {
    int signal_number = status & 0x7f;
    return signal_number != 0 && signal_number != 0x7f;
}
#define WIFSIGNALED(status) __dcpu_wifsignaled(status)
#define WTERMSIG(status) ((status) & 0x7f)
#define WCOREDUMP(status) (((status) & 0x80) != 0)
#define WIFSTOPPED(status) (((status) & 0xff) == 0x7f)
#define WSTOPSIG(status) (((status) >> 8) & 0xff)
#define WIFCONTINUED(status) ((status) == 0xffff)

#ifdef __cplusplus
extern "C" {
#endif
pid_t wait(int *status);
pid_t waitpid(pid_t pid, int *status, int options);
int waitid(idtype_t idtype, id_t id, siginfo_t *info, int options);
#ifdef __cplusplus
}
#endif
#endif

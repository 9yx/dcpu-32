#ifndef _DCPU32_SIGNAL_H
#define _DCPU32_SIGNAL_H

#include <sys/types.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef unsigned int sigset_t;
typedef int sig_atomic_t;

union sigval {
    int sival_int;
    void *sival_ptr;
};

#define SIGEV_NONE 0
#define SIGEV_SIGNAL 1
#define SIGEV_THREAD 2

struct sigevent {
    int sigev_notify;
    int sigev_signo;
    union sigval sigev_value;
    void (*sigev_notify_function)(union sigval);
    void *sigev_notify_attributes;
};

typedef struct {
    int si_signo;
    int si_code;
    int si_errno;
    union { pid_t si_pid; int si_syscall; };
    union { uid_t si_uid; unsigned si_arch; };
    union { void *si_addr; void *si_call_addr; };
    int si_status;
    union sigval si_value;
} siginfo_t;

typedef struct {
    void *ss_sp;
    size_t ss_size;
    int ss_flags;
} stack_t;

typedef struct {
    unsigned int regs[16];
    unsigned int pc;
} mcontext_t;

typedef struct ucontext {
    struct ucontext *uc_link;
    sigset_t uc_sigmask;
    stack_t uc_stack;
    mcontext_t uc_mcontext;
} ucontext_t;

#define SIGHUP 1
#define SIGINT 2
#define SIGQUIT 3
#define SIGILL 4
#define SIGTRAP 5
#define SIGABRT 6
#define SIGBUS 7
#define SIGFPE 8
#define SIGKILL 9
#define SIGUSR1 10
#define SIGSEGV 11
#define SIGUSR2 12
#define SIGPIPE 13
#define SIGALRM 14
#define SIGTERM 15
#define SIGSTOP 16
#define SIGCONT 17
#define SIGCHLD 18
#define SIGTSTP 19
#define SIGTTIN 20
#define SIGTTOU 21
#define SIGXCPU 22
#define SIGXFSZ 23
#define SIGWINCH 24
#define SIGRTMIN 25
#define SIGRTMAX 32
#define SIGSYS 33
#define SYS_SECCOMP 1
#define SIG2STR_MAX 8

#define CLD_EXITED 1
#define CLD_KILLED 2
#define CLD_DUMPED 3
#define CLD_TRAPPED 4
#define CLD_STOPPED 5
#define CLD_CONTINUED 6
#define SI_USER 0
#define SI_QUEUE (-1)
#define SI_TIMER (-2)
#define SI_MESGQ (-3)
#define SI_ASYNCIO (-4)
#define SI_KERNEL 128
#define ILL_ILLOPC 1
#define ILL_PRVOPC 5
#define FPE_INTDIV 1
#define FPE_INTOVF 2
#define FPE_FLTDIV 3
#define FPE_FLTOVF 4
#define FPE_FLTUND 5
#define FPE_FLTRES 6
#define FPE_FLTINV 7
#define FPE_FLTSUB 8
#define BUS_ADRALN 1
#define BUS_ADRERR 2
#define SEGV_MAPERR 1
#define SEGV_ACCERR 2

#define SIG_DFL ((void (*)(int))0)
#define SIG_IGN ((void (*)(int))1)
#define SIG_ERR ((void (*)(int))-1)
#define SIG_BLOCK 0
#define SIG_UNBLOCK 1
#define SIG_SETMASK 2
#define SA_NODEFER 1
#define SA_RESETHAND 2
#define SA_RESTART 4
#define SA_NOCLDSTOP 8
#define SA_NOCLDWAIT 16
#define SA_SIGINFO 32
#define SA_ONSTACK 64
#define SS_ONSTACK 1
#define SS_DISABLE 2
#define MINSIGSTKSZ 2048
#define SIGSTKSZ 8192

struct sigaction {
    union {
        void (*sa_handler)(int);
        void (*sa_sigaction)(int, siginfo_t *, void *);
    };
    sigset_t sa_mask;
    int sa_flags;
};

int pthread_kill(pthread_t thread, int signal);
int kill(pid_t pid, int signal);
int killpg(pid_t pgrp, int signal);
int sigqueue(pid_t pid, int signal, union sigval value);
int raise(int signal);
void psignal(int signal, const char *message);
void psiginfo(const siginfo_t *info, const char *message);
int sig2str(int number, char *name);
int str2sig(const char *name, int *number);
void (*signal(int number, void (*handler)(int)))(int);
int sigaction(int signal, const struct sigaction *action, struct sigaction *previous);
int sigaltstack(const stack_t *stack, stack_t *previous);
int pthread_sigmask(int how, const sigset_t *set, sigset_t *previous);
int sigprocmask(int how, const sigset_t *set, sigset_t *previous);
int sigpending(sigset_t *set);
int sigsuspend(const sigset_t *mask);
int sigwait(const sigset_t *set, int *number);
struct timespec;
int sigwaitinfo(const sigset_t *set, siginfo_t *info);
int sigtimedwait(const sigset_t *set, siginfo_t *info, const struct timespec *timeout);
int sigemptyset(sigset_t *set);
int sigfillset(sigset_t *set);
int sigaddset(sigset_t *set, int signal);
int sigdelset(sigset_t *set, int signal);
int sigismember(const sigset_t *set, int signal);

#ifdef __cplusplus
}
#endif
#endif

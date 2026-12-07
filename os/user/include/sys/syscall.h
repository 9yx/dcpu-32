#ifndef _DCPU_SYS_SYSCALL_H
#define _DCPU_SYS_SYSCALL_H
/* Linux asm-generic numbers supported by the guest libc personality. */
#define SYS_eventfd2 19
#define SYS_epoll_create1 20
#define SYS_epoll_ctl 21
#define SYS_epoll_pwait 22
#define SYS_inotify_init1 26
#define SYS_inotify_add_watch 27
#define SYS_inotify_rm_watch 28
#define SYS_ioctl 29
#define SYS_mount 40
#define SYS_pivot_root 41
#define SYS_close 57
#define SYS_capget 90
#define SYS_capset 91
#define SYS_unshare 97
#define SYS_futex 98
#define SYS_futex_time64 422
#define SYS_sethostname 161
#define SYS_getpid 172
#define SYS_gettid 178
#define SYS_setns 268
#define SYS_seccomp 277
#define SYS_getrandom 278
#define SYS_memfd_create 279
#define SYS_bpf 280
#define SYS_statx 291
#define SYS_pidfd_send_signal 424
#define SYS_io_uring_setup 425
#define SYS_io_uring_enter 426
#define SYS_io_uring_register 427
#define SYS_pidfd_open 434
#define SYS_close_range 436
#define SYS_epoll_pwait2 441
#endif

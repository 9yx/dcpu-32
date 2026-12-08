#ifndef _DCPU32_UNISTD_H
#define _DCPU32_UNISTD_H

#include <sys/types.h>

#ifdef __cplusplus
extern "C" {
#endif

long syscall(long, ...);

#define STDIN_FILENO 0
#define STDOUT_FILENO 1
#define STDERR_FILENO 2
#define _POSIX_VDISABLE 0
#define SEEK_SET 0
#define SEEK_CUR 1
#define SEEK_END 2
#define SEEK_DATA 3
#define SEEK_HOLE 4
#define F_OK 0
#define X_OK 1
#define W_OK 2
#define R_OK 4
/* Options available in both guest POSIX server profiles. */
#define _POSIX2_LOCALEDEF 202405L
#define _POSIX_ADVISORY_INFO 202405L
#define _POSIX_ASYNCHRONOUS_IO 202405L
#define _POSIX_CHOWN_RESTRICTED 1
#define _POSIX_NO_TRUNC 1
#define _POSIX_THREAD_ATTR_STACKADDR 202405L
#define _POSIX_THREAD_ATTR_STACKSIZE 202405L
#define _POSIX_THREADS 202405L
#define _POSIX_SPIN_LOCKS 202405L
#define _POSIX_READER_WRITER_LOCKS 202405L
#define _POSIX_BARRIERS 202405L
#define _POSIX_CPUTIME 202405L
#define _POSIX_DEVICE_CONTROL 202405L
#define _POSIX_THREAD_CPUTIME 202405L
#define _POSIX_PRIORITY_SCHEDULING 202405L
#define _POSIX_THREAD_PRIORITY_SCHEDULING 202405L
#define _POSIX_FSYNC 202405L
#define _POSIX_SYNCHRONIZED_IO 202405L
#define _POSIX_FALLOC 0
#define _POSIX_MEMLOCK 202405L
#define _POSIX_MEMLOCK_RANGE 202405L
#define _POSIX_MAPPED_FILES 202405L
#define _POSIX_MEMORY_PROTECTION 202405L
#define _POSIX_MESSAGE_PASSING 202405L
#define _POSIX_JOB_CONTROL 1
#define _POSIX_MONOTONIC_CLOCK 202405L
#define _POSIX_CLOCK_SELECTION 202405L
#define _POSIX_TIMEOUTS 202405L
#define _POSIX_TIMERS 202405L
#define _POSIX_REGEXP 1
#define _POSIX_SAVED_IDS 1
#define _POSIX_SHARED_MEMORY_OBJECTS 202405L
#define _POSIX_TYPED_MEMORY_OBJECTS 202405L
#define _POSIX_SPAWN 202405L
#define _POSIX_THREAD_PRIO_INHERIT 202405L
#define _POSIX_THREAD_ROBUST_PRIO_INHERIT 202405L
#define _POSIX_THREAD_PRIO_PROTECT 202405L
#define _POSIX_THREAD_PROCESS_SHARED 202405L
#define _POSIX_THREAD_ROBUST_PRIO_PROTECT 202405L
#define _XOPEN_CRYPT 1
#define _XOPEN_SHM 1
/* Guest selector values for sysconf. */
#define _SC_2_C_BIND 1
#define _SC_2_C_DEV 2
#define _SC_2_CHAR_TERM 3
#define _SC_2_FORT_RUN 4
#define _SC_2_LOCALEDEF 5
#define _SC_2_SW_DEV 6
#define _SC_2_UPE 7
#define _SC_2_VERSION 8
#define _SC_ADVISORY_INFO 9
#define _SC_AIO_LISTIO_MAX 10
#define _SC_AIO_MAX 11
#define _SC_AIO_PRIO_DELTA_MAX 12
#define _SC_ARG_MAX 13
#define _SC_ASYNCHRONOUS_IO 14
#define _SC_ATEXIT_MAX 15
#define _SC_BARRIERS 16
#define _SC_BC_BASE_MAX 17
#define _SC_BC_DIM_MAX 18
#define _SC_BC_SCALE_MAX 19
#define _SC_BC_STRING_MAX 20
#define _SC_CHILD_MAX 21
#define _SC_CLK_TCK 22
#define _SC_CLOCK_SELECTION 23
#define _SC_COLL_WEIGHTS_MAX 24
#define _SC_CPUTIME 25
#define _SC_DELAYTIMER_MAX 26
#define _SC_DEVICE_CONTROL 27
#define _SC_EXPR_NEST_MAX 28
#define _SC_FSYNC 29
#define _SC_GETGR_R_SIZE_MAX 30
#define _SC_GETPW_R_SIZE_MAX 31
#define _SC_HOST_NAME_MAX 32
#define _SC_IOV_MAX 33
#define _SC_IPV6 34
#define _SC_JOB_CONTROL 35
#define _SC_LINE_MAX 36
#define _SC_LOGIN_NAME_MAX 37
#define _SC_MAPPED_FILES 38
#define _SC_MEMLOCK 39
#define _SC_MEMLOCK_RANGE 40
#define _SC_MEMORY_PROTECTION 41
#define _SC_MESSAGE_PASSING 42
#define _SC_MONOTONIC_CLOCK 43
#define _SC_MQ_OPEN_MAX 44
#define _SC_MQ_PRIO_MAX 45
#define _SC_NGROUPS_MAX 46
#define _SC_NPROCESSORS_CONF 47
#define _SC_NPROCESSORS_ONLN 48
#define _SC_NSIG 49
#define _SC_OPEN_MAX 50
#define _SC_PAGESIZE 51
#define _SC_PRIORITIZED_IO 52
#define _SC_PRIORITY_SCHEDULING 53
#define _SC_RAW_SOCKETS 54
#define _SC_RE_DUP_MAX 55
#define _SC_READER_WRITER_LOCKS 56
#define _SC_REALTIME_SIGNALS 57
#define _SC_REGEXP 58
#define _SC_RTSIG_MAX 59
#define _SC_SAVED_IDS 60
#define _SC_SEM_NSEMS_MAX 61
#define _SC_SEM_VALUE_MAX 62
#define _SC_SEMAPHORES 63
#define _SC_SHARED_MEMORY_OBJECTS 64
#define _SC_SHELL 65
#define _SC_SIGQUEUE_MAX 66
#define _SC_SPAWN 67
#define _SC_SPIN_LOCKS 68
#define _SC_SPORADIC_SERVER 69
#define _SC_SS_REPL_MAX 70
#define _SC_STREAM_MAX 71
#define _SC_SYMLOOP_MAX 72
#define _SC_SYNCHRONIZED_IO 73
#define _SC_THREAD_ATTR_STACKADDR 74
#define _SC_THREAD_ATTR_STACKSIZE 75
#define _SC_THREAD_CPUTIME 76
#define _SC_THREAD_DESTRUCTOR_ITERATIONS 77
#define _SC_THREAD_KEYS_MAX 78
#define _SC_THREAD_PRIO_INHERIT 79
#define _SC_THREAD_PRIO_PROTECT 80
#define _SC_THREAD_PRIORITY_SCHEDULING 81
#define _SC_THREAD_PROCESS_SHARED 82
#define _SC_THREAD_ROBUST_PRIO_INHERIT 83
#define _SC_THREAD_ROBUST_PRIO_PROTECT 84
#define _SC_THREAD_SAFE_FUNCTIONS 85
#define _SC_THREAD_SPORADIC_SERVER 86
#define _SC_THREAD_STACK_MIN 87
#define _SC_THREAD_THREADS_MAX 88
#define _SC_THREADS 89
#define _SC_TIMEOUTS 90
#define _SC_TIMER_MAX 91
#define _SC_TIMERS 92
#define _SC_TTY_NAME_MAX 93
#define _SC_TYPED_MEMORY_OBJECTS 94
#define _SC_TZNAME_MAX 95
#define _SC_V8_ILP32_OFF32 96
#define _SC_V8_ILP32_OFFBIG 97
#define _SC_V8_LP64_OFF64 98
#define _SC_V8_LPBIG_OFFBIG 99
#define _SC_V7_ILP32_OFF32 100
#define _SC_V7_ILP32_OFFBIG 101
#define _SC_V7_LP64_OFF64 102
#define _SC_V7_LPBIG_OFFBIG 103
#define _SC_VERSION 104
#define _SC_XOPEN_CRYPT 105
#define _SC_XOPEN_ENH_I18N 106
#define _SC_XOPEN_REALTIME 107
#define _SC_XOPEN_REALTIME_THREADS 108
#define _SC_XOPEN_SHM 109
#define _SC_XOPEN_UNIX 110
#define _SC_XOPEN_UUCP 111
#define _SC_XOPEN_VERSION 112
#define _SC_PAGE_SIZE _SC_PAGESIZE
long sysconf(int name);

/* Guest selectors for confstr. */
#define _CS_PATH 1
#define _CS_POSIX_V8_ILP32_OFF32_CFLAGS 2
#define _CS_POSIX_V8_ILP32_OFF32_LDFLAGS 3
#define _CS_POSIX_V8_ILP32_OFF32_LIBS 4
#define _CS_POSIX_V8_ILP32_OFFBIG_CFLAGS 5
#define _CS_POSIX_V8_ILP32_OFFBIG_LDFLAGS 6
#define _CS_POSIX_V8_ILP32_OFFBIG_LIBS 7
#define _CS_POSIX_V8_LP64_OFF64_CFLAGS 8
#define _CS_POSIX_V8_LP64_OFF64_LDFLAGS 9
#define _CS_POSIX_V8_LP64_OFF64_LIBS 10
#define _CS_POSIX_V8_LPBIG_OFFBIG_CFLAGS 11
#define _CS_POSIX_V8_LPBIG_OFFBIG_LDFLAGS 12
#define _CS_POSIX_V8_LPBIG_OFFBIG_LIBS 13
#define _CS_POSIX_V8_THREADS_CFLAGS 14
#define _CS_POSIX_V8_THREADS_LDFLAGS 15
#define _CS_POSIX_V8_WIDTH_RESTRICTED_ENVS 16
#define _CS_V8_ENV 17
#define _CS_POSIX_V7_ILP32_OFF32_CFLAGS 18
#define _CS_POSIX_V7_ILP32_OFF32_LDFLAGS 19
#define _CS_POSIX_V7_ILP32_OFF32_LIBS 20
#define _CS_POSIX_V7_ILP32_OFFBIG_CFLAGS 21
#define _CS_POSIX_V7_ILP32_OFFBIG_LDFLAGS 22
#define _CS_POSIX_V7_ILP32_OFFBIG_LIBS 23
#define _CS_POSIX_V7_LP64_OFF64_CFLAGS 24
#define _CS_POSIX_V7_LP64_OFF64_LDFLAGS 25
#define _CS_POSIX_V7_LP64_OFF64_LIBS 26
#define _CS_POSIX_V7_LPBIG_OFFBIG_CFLAGS 27
#define _CS_POSIX_V7_LPBIG_OFFBIG_LDFLAGS 28
#define _CS_POSIX_V7_LPBIG_OFFBIG_LIBS 29
#define _CS_POSIX_V7_THREADS_CFLAGS 30
#define _CS_POSIX_V7_THREADS_LDFLAGS 31
#define _CS_POSIX_V7_WIDTH_RESTRICTED_ENVS 32
#define _CS_V7_ENV 33
size_t confstr(int name, char *buffer, size_t length);

/* Guest selectors for pathconf and fpathconf. */
#define _PC_NAME_MAX 1
#define _PC_PATH_MAX 2
#define _PC_PIPE_BUF 3
#define _PC_MAX_CANON 4
#define _PC_MAX_INPUT 5
#define _PC_VDISABLE 6
#define _PC_CHOWN_RESTRICTED 7
#define _PC_NO_TRUNC 8
#define _PC_2_SYMLINKS 9
#define _PC_ASYNC_IO 10
#define _PC_LINK_MAX 11
#define _PC_SYMLINK_MAX 12
#define _PC_FILESIZEBITS 13
#define _PC_TIMESTAMP_RESOLUTION 14
#define _PC_SYNC_IO 15
#define _PC_FALLOC 16
#define _PC_TEXTDOMAIN_MAX 17
#define _PC_ALLOC_SIZE_MIN 18
#define _PC_REC_INCR_XFER_SIZE 19
#define _PC_REC_MAX_XFER_SIZE 20
#define _PC_REC_MIN_XFER_SIZE 21
#define _PC_REC_XFER_ALIGN 22
#define _PC_PRIO_IO 23
long pathconf(const char *path, int name);
long fpathconf(int fd, int name);

ssize_t write(int fd, const void *buf, size_t count);
ssize_t read(int fd, void *buf, size_t count);
void swab(const void *src, void *dest, ssize_t nbytes);
char *crypt(const char *key, const char *salt);
void encrypt(char block[64], int flag);
ssize_t pread(int fd, void *buf, size_t count, off_t offset);
ssize_t pwrite(int fd, const void *buf, size_t count, off_t offset);
#ifdef _GNU_SOURCE
int sethostname(const char *name, size_t length);
#endif
int gethostname(char *name, size_t namelen);
long gethostid(void);
char *getlogin(void);
int getlogin_r(char *name, size_t namesize);
pid_t getpid(void);
#ifdef _GNU_SOURCE
pid_t gettid(void);
#endif
pid_t getppid(void);
int nice(int increment);
int pause(void);
unsigned alarm(unsigned seconds);
unsigned sleep(unsigned seconds);
pid_t getpgid(pid_t pid);
pid_t getpgrp(void);
int setpgid(pid_t pid, pid_t group);
pid_t getsid(pid_t pid);
pid_t setsid(void);
pid_t tcgetpgrp(int fd);
int tcsetpgrp(int fd, pid_t group);
int isatty(int fd);
char *ttyname(int fd);
int ttyname_r(int fd, char *name, size_t namesize);
uid_t getuid(void);
uid_t geteuid(void);
gid_t getgid(void);
gid_t getegid(void);
int getgroups(int capacity, gid_t groups[]);
int setuid(uid_t uid);
int seteuid(uid_t uid);
int getresuid(uid_t *real, uid_t *effective, uid_t *saved);
int getresgid(gid_t *real, gid_t *effective, gid_t *saved);
int setresuid(uid_t real, uid_t effective, uid_t saved);
int setresgid(gid_t real, gid_t effective, gid_t saved);
int setreuid(uid_t real, uid_t effective);
int setregid(gid_t real, gid_t effective);
int setgid(gid_t gid);
int setegid(gid_t gid);
int access(const char *path, int mode);
int faccessat(int dirfd, const char *path, int mode, int flags);
int chown(const char *path, uid_t owner, gid_t group);
int lchown(const char *path, uid_t owner, gid_t group);
int fchown(int fd, uid_t owner, gid_t group);
int fchownat(int dirfd, const char *path, uid_t owner, gid_t group, int flags);
pid_t fork(void);
pid_t _Fork(void);
extern char **environ;
extern char *optarg;
extern int opterr, optind, optopt;
int getopt(int argc, char *const argv[], const char *options);
int execl(const char *path, const char *arg0, ...);
int execle(const char *path, const char *arg0, ...);
int execlp(const char *file, const char *arg0, ...);
int execv(const char *path, char *const argv[]);
int execvp(const char *file, char *const argv[]);
int execve(const char *path, char *const argv[], char *const envp[]);
int fexecve(int fd, char *const argv[], char *const envp[]);
void _exit(int status);
int close_range(unsigned int first, unsigned int last, int flags);
int close(int fd);
#define POSIX_CLOSE_RESTART 0
int posix_close(int fd, int flags);
int pipe(int fildes[2]);
int pipe2(int fildes[2], int flags);
int dup(int fd);
int dup2(int fd, int target);
int dup3(int fd, int target, int flags);
off_t lseek(int fd, off_t offset, int whence);
int ftruncate(int fd, off_t length);
int truncate(const char *path, off_t length);
#define F_ULOCK 0
#define F_LOCK 1
#define F_TLOCK 2
#define F_TEST 3
int lockf(int fd, int function, off_t length);
int fsync(int fd);
int fdatasync(int fd);
void sync(void);
int unlink(const char *path);
int unlinkat(int dirfd, const char *path, int flags);
int rmdir(const char *path);
int link(const char *old, const char *new);
int linkat(int oldfd, const char *old, int newfd, const char *new, int flags);
int symlink(const char *target, const char *path);
int symlinkat(const char *target, int dirfd, const char *path);
ssize_t readlink(const char *path, char *buf, size_t size);
ssize_t readlinkat(int dirfd, const char *path, char *buf, size_t size);
int chdir(const char *path);
int fchdir(int fd);
char *getcwd(char *buf, size_t size);

int getentropy(void *buffer, size_t length);

#ifdef __cplusplus
}
#endif
#endif

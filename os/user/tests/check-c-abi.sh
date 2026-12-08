#!/bin/sh
# Run after make -C os image. Compile the public headers, then exercise the
# same signatures from an independent assembler caller on the target machine.
set -eu
root=$(CDPATH= cd -- "$(dirname -- "$0")/../../.." && pwd)
out=${OUT:-"$root/target/os"}
emulator=${EMU:-"$root/target/release/dcpu32"}
target=dcpu32-unknown-none-elf
rustc=${GUEST_RUSTC:-"$root/target/rustc-dcpu32/x86_64-unknown-linux-gnu/stage1/bin/rustc"}
bindir=$("${LLVM_CONFIG:-llvm-config}" --bindir)
plugin=${PLUGIN:-"$root/target/llvm-dcpu32/libDCPU32.so"}
sysroot=$("$rustc" --print sysroot)
host=$("$rustc" -vV | sed -n 's/^host: //p')
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

"${CC:-cc}" -m32 -std=c11 -Wall -Werror -nostdinc -ffreestanding \
    -I"$root/os/user/include" -x c -fsyntax-only - <<'C'
#include <linux/bpf.h>
#include <linux/filter.h>
_Static_assert(sizeof(struct dcpu_bpf_profile_event) == 56 &&
               __builtin_offsetof(struct dcpu_bpf_profile_event, event) == 12 &&
               __builtin_offsetof(struct dcpu_bpf_profile_event, system_us) == 24 &&
               __builtin_offsetof(struct dcpu_bpf_profile_event, blocked_us) == 48, "DCPU profiling context");
_Static_assert(__builtin_offsetof(struct __sk_buff, protocol) == 16 &&
               __builtin_offsetof(struct __sk_buff, ifindex) == 40 &&
               __builtin_offsetof(struct __sk_buff, wire_len) == 160 && sizeof(struct __sk_buff) == 192, "BPF packet context ABI");
_Static_assert((BPF_LDX | BPF_MEMSX | BPF_H) == 0x89, "BPF signed halfword load opcode");
_Static_assert(BPF_MAP_TYPE_QUEUE == 22 && BPF_MAP_TYPE_STACK == 23 && BPF_FUNC_map_push_elem == 87 &&
               BPF_FUNC_map_pop_elem == 88 && BPF_FUNC_map_peek_elem == 89, "BPF queue/stack ABI");
_Static_assert(BPF_MAP_LOOKUP_AND_DELETE_ELEM == 21 && BPF_MAP_FREEZE == 22, "BPF map command ABI");
_Static_assert(BPF_PROG_GET_NEXT_ID == 11 && BPF_MAP_GET_FD_BY_ID == 14 &&
               BPF_OBJ_GET_INFO_BY_FD == 15 && __builtin_offsetof(union bpf_attr, info.info) == 8 &&
               __builtin_offsetof(struct bpf_map_info, map_flags) == 20 &&
               __builtin_offsetof(struct bpf_map_info, name) == 24 && sizeof(struct bpf_map_info) == 40 &&
               __builtin_offsetof(struct bpf_prog_info, id) == 4, "BPF object info ABI");
_Static_assert(sizeof(struct bpf_insn) == 8 && sizeof(struct sock_filter) == 8 &&
               __builtin_offsetof(struct bpf_insn, off) == 2 &&
               __builtin_offsetof(struct bpf_insn, imm) == 4, "BPF instruction ABI");
_Static_assert(__alignof__(union bpf_attr) == 8 &&
               __builtin_offsetof(union bpf_attr, key) == 8 &&
               __builtin_offsetof(union bpf_attr, next_key) == 16 &&
               __builtin_offsetof(union bpf_attr, log_buf) == 32 &&
               __builtin_offsetof(union bpf_attr, test.ctx_in) == 48, "BPF syscall ABI");
#include <tar.h>
#include <cpio.h>
_Static_assert(sizeof(TMAGIC) == TMAGLEN && sizeof(TVERSION) - 1 == TVERSLEN &&
               sizeof(MAGIC) == 7, "archive signature lengths");
_Static_assert(REGTYPE == '0' && AREGTYPE == 0 && DIRTYPE == '5' && CONTTYPE == '7',
               "ustar type flags");
_Static_assert(C_ISREG == 0100000 && C_ISDIR == 0040000 && C_ISLNK == 0120000 &&
               C_IRUSR == TUREAD && C_IWGRP == TGWRITE && C_IXOTH == TOEXEC,
               "archive mode bits");
#include <netinet/in.h>
#include <net/if.h>
_Static_assert(sizeof(struct if_nameindex) == 8 && IF_NAMESIZE >= 16 &&
               _Generic(&if_indextoname, char *(*)(unsigned, char *): 1, default: 0), "interface ABI");
_Static_assert(_Generic(&htons, uint16_t (*)(uint16_t): 1, default: 0) &&
               _Generic(&ntohs, uint16_t (*)(uint16_t): 1, default: 0) &&
               _Generic(&htonl, uint32_t (*)(uint32_t): 1, default: 0) &&
               _Generic(&ntohl, uint32_t (*)(uint32_t): 1, default: 0), "netinet byte order ABI");
#include <unistd.h>
#include <math.h>
#include <fenv.h>
_Static_assert(_Generic(FE_DFL_ENV, const fenv_t *: 1, default: 0) &&
               _Generic(&fegetexceptflag, int (*)(fexcept_t *, int): 1, default: 0) &&
               _Generic(&feupdateenv, int (*)(const fenv_t *): 1, default: 0), "fenv ABI");
_Static_assert(_Generic(&j0, double (*)(double): 1, default: 0) &&
               _Generic(&j1, double (*)(double): 1, default: 0) &&
               _Generic(&jn, double (*)(int, double): 1, default: 0) &&
               _Generic(&y0, double (*)(double): 1, default: 0) &&
               _Generic(&y1, double (*)(double): 1, default: 0) &&
               _Generic(&yn, double (*)(int, double): 1, default: 0), "Bessel function ABI");
#include <complex.h>
#include <devctl.h>
_Static_assert(_Generic(&posix_devctl, int (*)(int, int, void *, size_t, int *): 1, default: 0), "posix_devctl ABI");
#include <tgmath.h>
#include <syslog.h>
#include <nl_types.h>
#include <monetary.h>
#include <ndbm.h>
#include <utmpx.h>
#include <wordexp.h>
#include <sys/mman.h>
_Static_assert(_Generic(&mlock, int (*)(const void *, size_t): 1, default: 0) &&
               _Generic(&munlock, int (*)(const void *, size_t): 1, default: 0) &&
               _Generic(&mlockall, int (*)(int): 1, default: 0) &&
               _Generic(&munlockall, int (*)(void): 1, default: 0), "memory-lock ABI");
_Static_assert(sizeof(wordexp_t) == 12 &&
               _Generic(&wordexp, int (*)(const char *, wordexp_t *, int): 1, default: 0), "wordexp ABI");
_Static_assert(sizeof(struct utmpx) == 96 && __builtin_offsetof(struct utmpx, ut_tv) == 80 &&
               _Generic(&pututxline, struct utmpx *(*)(const struct utmpx *): 1, default: 0), "utmpx ABI");
_Static_assert(sizeof(datum) == 8 &&
               _Generic(&dbm_fetch, datum (*)(DBM *, datum): 1, default: 0) &&
               _Generic(&dbm_open, DBM *(*)(const char *, int, mode_t): 1, default: 0), "ndbm ABI");
_Static_assert(_Generic(&strfmon_l, ssize_t (*)(char *, size_t, locale_t, const char *, ...): 1, default: 0), "strfmon_l ABI");
_Static_assert(_Generic(&catopen, nl_catd (*)(const char *, int): 1, default: 0), "catopen ABI");
_Static_assert(_Generic(&syslog, void (*)(int, const char *, ...): 1, default: 0), "syslog ABI");
_Static_assert(sizeof(float complex) == 8 && sizeof(double complex) == 16 &&
               sizeof(long double complex) == 2 * sizeof(long double), "guest complex representations");
_Static_assert(_Generic(&csqrtf, float complex (*)(float complex): 1, default: 0) &&
               _Generic(&cabs, double (*)(double complex): 1, default: 0) &&
               _Generic(&cprojl, long double complex (*)(long double complex): 1, default: 0),
               "complex math function ABI");
#include <fmtmsg.h>
_Static_assert(_Generic(&fmtmsg, int (*)(long, const char *, int, const char *, const char *, const char *): 1, default: 0), "fmtmsg ABI");
#include <libgen.h>
_Static_assert(_Generic(&basename, char *(*)(char *): 1, default: 0) &&
               _Generic(&dirname, char *(*)(char *): 1, default: 0), "libgen function ABI");
#include <stddef.h>
#include <stdbool.h>
#include <stdalign.h>
#include <stdnoreturn.h>

#if !__bool_true_false_are_defined || !true || false || !__alignas_is_defined || !__alignof_is_defined
#error invalid standard macro definitions
#endif

struct basic_type_layout { bool flag; alignas(8) unsigned char storage; };
_Static_assert(_Generic(sizeof(bool), size_t: 1, default: 0) &&
               _Generic((char *)0 - (char *)0, ptrdiff_t: 1, default: 0), "stddef expression types");
_Static_assert(alignof(max_align_t) == 8 && sizeof(max_align_t) % 8 == 0 &&
               alignof(struct basic_type_layout) == 8 &&
               offsetof(struct basic_type_layout, storage) == 8 &&
               _Generic(offsetof(struct basic_type_layout, storage), size_t: 1, default: 0),
               "stddef alignment and offsets");
extern noreturn void check_noreturn(void);
#include <inttypes.h>
#include <iconv.h>
#include <stdint.h>
#include <endian.h>
#if BYTE_ORDER != LITTLE_ENDIAN || LITTLE_ENDIAN == BIG_ENDIAN
#error incorrect DCPU-32 byte order
#endif
_Static_assert(_Generic(htobe16(0), uint16_t: 1, default: 0) &&
               _Generic(be32toh(0), uint32_t: 1, default: 0) &&
               _Generic(htobe64(0), uint64_t: 1, default: 0) &&
               _Generic(le16toh(0), uint16_t: 1, default: 0), "endian conversion types");
#include <poll.h>
#include <semaphore.h>
#include <sys/select.h>
#include <sys/socket.h>
#include <sys/uio.h>
#include <termios.h>
#include <fcntl.h>
#include <fnmatch.h>
#include <regex.h>
#include <ftw.h>
#include <glob.h>
#include <grp.h>
#include <pwd.h>
#include <pthread.h>
_Static_assert(sizeof(pthread_mutex_t) == 12 && _Alignof(pthread_mutex_t) == 4 &&
               sizeof(pthread_mutexattr_t) == 8 &&
               _Generic(&pthread_mutex_timedlock, int (*)(pthread_mutex_t *, const struct timespec *): 1, default: 0),
               "POSIX mutex ABI");
_Static_assert(sizeof(pthread_cond_t) == 8 && _Alignof(pthread_cond_t) == 4 &&
               sizeof(pthread_condattr_t) == 8 &&
               _Generic(&pthread_cond_clockwait, int (*)(pthread_cond_t *, pthread_mutex_t *, clockid_t, const struct timespec *): 1, default: 0),
               "POSIX condition variable ABI");
#include <sched.h>
_Static_assert(_Generic(&sched_yield, int (*)(void): 1, default: 0) &&
               sizeof(struct sched_param) == sizeof(int), "base scheduling ABI");
#include <search.h>
#include <signal.h>

_Static_assert(_Generic(&psignal, void (*)(int, const char *): 1, default: 0) &&
               _Generic(&psiginfo, void (*)(const siginfo_t *, const char *): 1, default: 0),
               "signal diagnostic ABI");
#include <setjmp.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <strings.h>
_Static_assert(_Generic(&swab, void (*)(const void *, void *, ssize_t): 1, default: 0) &&
               _Generic(&ffsl, int (*)(long): 1, default: 0) &&
               _Generic(&ffsll, int (*)(long long): 1, default: 0), "swab and bit scan ABI");
#include <spawn.h>
#include <dirent.h>
#include <ctype.h>
#include <wctype.h>
#include <wchar.h>
#include <limits.h>
#include <locale.h>
#include <langinfo.h>
#include <errno.h>
_Static_assert(EWOULDBLOCK == EAGAIN && ETXTBSY == 26 && ENOLINK == 67 &&
               EPROTO == 71 && EMULTIHOP == 72 && EBADMSG == 74 &&
               ESOCKTNOSUPPORT == 94 && ENETDOWN == 100 && ENETRESET == 102 &&
               EHOSTUNREACH == 113 && ESTALE == 116 && EDQUOT == 122,
               "POSIX errno values");
#include <sys/wait.h>
#include <sys/ipc.h>
#include <sys/msg.h>
#include <sys/sem.h>
#include <sys/shm.h>
#include <mqueue.h>
_Static_assert(sizeof(struct mq_attr) == 16 &&
               _Generic(&mq_open, mqd_t (*)(const char *, int, ...): 1, default: 0) &&
               _Generic(&mq_notify, int (*)(mqd_t, const struct sigevent *): 1, default: 0) &&
               _Generic(&mq_receive, ssize_t (*)(mqd_t, char *, size_t, unsigned *): 1, default: 0) &&
               _Generic(&mq_timedsend, int (*)(mqd_t, const char *, size_t, unsigned, const struct timespec *): 1, default: 0) &&
               _Generic(&mq_timedreceive, ssize_t (*)(mqd_t, char *, size_t, unsigned *, const struct timespec *): 1, default: 0),
               "POSIX named queue ABI");
_Static_assert(_Generic(&ftok, key_t (*)(const char *, int): 1, default: 0) &&
               sizeof(key_t) == 4 && IPC_PRIVATE == 0, "XSI IPC key ABI");
_Static_assert(sizeof(struct msqid_ds) == 64 &&
               __builtin_offsetof(struct msqid_ds, msg_stime) == 40 &&
               _Generic(&msgget, int (*)(key_t, int): 1, default: 0) &&
               _Generic(&msgctl, int (*)(int, int, struct msqid_ds *): 1, default: 0) &&
               _Generic(&msgsnd, int (*)(int, const void *, size_t, int): 1, default: 0) &&
               _Generic(&msgrcv, ssize_t (*)(int, void *, size_t, long, int): 1, default: 0),
               "XSI message queue ABI");
_Static_assert(sizeof(struct sembuf) == 6 &&
               sizeof(struct semid_ds) == 40 &&
               __builtin_offsetof(struct semid_ds, sem_otime) == 24 &&
               _Generic(((struct semid_ds *)0)->sem_nsems, unsigned short: 1, default: 0) &&
               _Generic(&semget, int (*)(key_t, int, int): 1, default: 0) &&
               _Generic(&semop, int (*)(int, struct sembuf *, size_t): 1, default: 0) &&
               _Generic(&semctl, int (*)(int, int, int, ...): 1, default: 0),
               "XSI semaphore ABI");
_Static_assert(sizeof(struct shmid_ds) == 64 &&
               __builtin_offsetof(struct shmid_ds, shm_nattch) == 32 &&
               __builtin_offsetof(struct shmid_ds, shm_atime) == 40 &&
               _Generic(&shmget, int (*)(key_t, size_t, int): 1, default: 0) &&
               _Generic(&shmat, void *(*)(int, const void *, int): 1, default: 0) &&
               _Generic(&shmdt, int (*)(const void *): 1, default: 0) &&
               _Generic(&shmctl, int (*)(int, int, struct shmid_ds *): 1, default: 0),
               "XSI shared memory ABI");
#include <sys/stat.h>
#include <sys/mman.h>
#include <time.h>
#include <sys/times.h>
#include <sys/resource.h>
#include <sys/utsname.h>
_Static_assert(sizeof(ssize_t) == 4 && sizeof(size_t) == 4, "ILP32");
_Static_assert(_Generic(&creat, int (*)(const char *, mode_t): 1, default: 0), "creat ABI");
_Static_assert(_Generic(&flockfile, void (*)(FILE *): 1, default: 0) &&
               _Generic(&ftrylockfile, int (*)(FILE *): 1, default: 0) &&
               _Generic(&funlockfile, void (*)(FILE *): 1, default: 0) &&
               _Generic(&getc_unlocked, int (*)(FILE *): 1, default: 0) &&
               _Generic(&getchar_unlocked, int (*)(void): 1, default: 0) &&
               _Generic(&putc_unlocked, int (*)(int, FILE *): 1, default: 0) &&
               _Generic(&putchar_unlocked, int (*)(int): 1, default: 0), "stdio lock and unlocked I/O ABI");
typedef void (*fork_handler)(void);
_Static_assert(_Generic(&_Fork, pid_t (*)(void): 1, default: 0) &&
               _Generic(&pthread_atfork, int (*)(fork_handler, fork_handler, fork_handler): 1,
                        default: 0), "fork handler ABI");
_Static_assert(sizeof(iconv_t) == 4 &&
               _Generic(&iconv_open, iconv_t (*)(const char *, const char *): 1, default: 0) &&
               _Generic(&iconv, size_t (*)(iconv_t, char **, size_t *, char **,
                                            size_t *): 1, default: 0) &&
               _Generic(&iconv_close, int (*)(iconv_t): 1, default: 0), "iconv ABI");
_Static_assert(_Generic(&uname, int (*)(struct utsname *): 1, default: 0) &&
               sizeof(struct utsname) == 325 && _Alignof(struct utsname) == 1 &&
               __builtin_offsetof(struct utsname, nodename) == 65 &&
               __builtin_offsetof(struct utsname, release) == 130 &&
               __builtin_offsetof(struct utsname, version) == 195 &&
               __builtin_offsetof(struct utsname, machine) == 260, "uname ABI");
_Static_assert(_Generic(&gethostname, int (*)(char *, size_t): 1, default: 0) &&
               _Generic(&gethostid, long (*)(void): 1, default: 0) &&
               HOST_NAME_MAX >= _POSIX_HOST_NAME_MAX, "hostname ABI");
_Static_assert(_Generic(&getlogin, char *(*)(void): 1, default: 0) &&
               _Generic(&getlogin_r, int (*)(char *, size_t): 1, default: 0) &&
               LOGIN_NAME_MAX >= _POSIX_LOGIN_NAME_MAX, "login name ABI");
_Static_assert(_Generic(&gmtime, struct tm *(*)(const time_t *): 1, default: 0) &&
               _Generic(&gmtime_r, struct tm *(*)(const time_t *, struct tm *): 1, default: 0) &&
               sizeof(struct tm) == 44 && _Alignof(struct tm) == 4 &&
               __builtin_offsetof(struct tm, tm_gmtoff) == 36 &&
               __builtin_offsetof(struct tm, tm_zone) == 40, "UTC calendar ABI");
_Static_assert(_Generic(&localtime, struct tm *(*)(const time_t *): 1, default: 0) &&
               _Generic(&localtime_r, struct tm *(*)(const time_t *, struct tm *): 1, default: 0) &&
               _Generic(&mktime, time_t (*)(struct tm *): 1, default: 0) &&
               _Generic(&strftime, size_t (*)(char *, size_t, const char *, const struct tm *): 1, default: 0) &&
               _Generic(&strptime, char *(*)(const char *, const char *, struct tm *): 1, default: 0) &&
               _Generic(&getdate, struct tm *(*)(const char *): 1, default: 0) &&
               _Generic(&getdate_err, int *: 1, default: 0) &&
               _Generic(&tzset, void (*)(void): 1, default: 0) &&
               _Generic(&tzname, char *(*)[2]: 1, default: 0) &&
               _Generic(&timezone, long *: 1, default: 0) &&
               _Generic(&daylight, int *: 1, default: 0) &&
               TZNAME_MAX >= _POSIX_TZNAME_MAX, "local calendar ABI");
_Static_assert(_Generic(&time, time_t (*)(time_t *): 1, default: 0) &&
               _Generic(&difftime, double (*)(time_t, time_t): 1, default: 0),
               "calendar timestamp ABI");
_Static_assert(_Generic(&asctime, char *(*)(const struct tm *): 1, default: 0) &&
               _Generic(&asctime_r, char *(*)(const struct tm *, char *): 1, default: 0) &&
               _Generic(&ctime, char *(*)(const time_t *): 1, default: 0) &&
               _Generic(&ctime_r, char *(*)(const time_t *, char *): 1, default: 0) &&
               _Generic(&timespec_get, int (*)(struct timespec *, int): 1, default: 0) &&
               TIME_UTC > 0, "C calendar compatibility ABI");
_Static_assert(sizeof(locale_t) == 4 && sizeof(struct lconv) == 56 &&
               __builtin_offsetof(struct lconv, int_frac_digits) == 40, "locale ABI");
_Static_assert(_Generic(&setlocale, char *(*)(int, const char *): 1, default: 0) &&
               _Generic(&localeconv, struct lconv *(*)(void): 1, default: 0) &&
               _Generic(&newlocale, locale_t (*)(int, const char *, locale_t): 1, default: 0) &&
               _Generic(&duplocale, locale_t (*)(locale_t): 1, default: 0) &&
               _Generic(&freelocale, void (*)(locale_t): 1, default: 0) &&
               _Generic(&uselocale, locale_t (*)(locale_t): 1, default: 0) &&
               _Generic(&getlocalename_l, const char *(*)(int, locale_t): 1, default: 0) &&
               _Generic(&strftime_l, size_t (*)(char *, size_t, const char *, const struct tm *, locale_t): 1, default: 0),
               "locale APIs");
_Static_assert(sizeof(nl_item) == 4 && CODESET == 1 && D_T_FMT == 2 &&
               DAY_1 == 8 && ABDAY_7 == 21 && MON_1 == 22 && ABMON_12 == 57 &&
               ABALTMON_12 == 69 && RADIXCHAR == 75 && CRNCYSTR == 79, "langinfo item ABI");
_Static_assert(_Generic(&nl_langinfo, char *(*)(nl_item): 1, default: 0) &&
               _Generic(&nl_langinfo_l, char *(*)(nl_item, locale_t): 1, default: 0), "langinfo APIs");
#define CHECK_CTYPE(name) \
    _Static_assert(_Generic(&name, int (*)(int): 1, default: 0) && \
                   _Generic(&name##_l, int (*)(int, locale_t): 1, default: 0), "ctype ABI")
CHECK_CTYPE(isalnum);
CHECK_CTYPE(isalpha);
CHECK_CTYPE(isblank);
CHECK_CTYPE(iscntrl);
CHECK_CTYPE(isdigit);
CHECK_CTYPE(isgraph);
CHECK_CTYPE(islower);
CHECK_CTYPE(isprint);
CHECK_CTYPE(ispunct);
CHECK_CTYPE(isspace);
CHECK_CTYPE(isupper);
CHECK_CTYPE(isxdigit);
CHECK_CTYPE(tolower);
CHECK_CTYPE(toupper);
#undef CHECK_CTYPE
_Static_assert(_Generic(&strcoll_l, int (*)(const char *, const char *, locale_t): 1, default: 0) &&
               _Generic(&strxfrm_l, size_t (*)(char *, const char *, size_t, locale_t): 1, default: 0) &&
               _Generic(&strcasecmp_l, int (*)(const char *, const char *, locale_t): 1, default: 0) &&
               _Generic(&strncasecmp_l, int (*)(const char *, const char *, size_t, locale_t): 1, default: 0) &&
               _Generic(&strerror_l, char *(*)(int, locale_t): 1, default: 0), "localized strings ABI");
_Static_assert(sizeof(wint_t) == 4 && sizeof(wctype_t) == 4 &&
               sizeof(wctrans_t) == 4 && WEOF == (wint_t)-1, "wide character types");
#define CHECK_WCTYPE(name) \
    _Static_assert(_Generic(&name, int (*)(wint_t): 1, default: 0) && \
                   _Generic(&name##_l, int (*)(wint_t, locale_t): 1, default: 0), "wide class ABI")
CHECK_WCTYPE(iswalnum);
CHECK_WCTYPE(iswalpha);
CHECK_WCTYPE(iswblank);
CHECK_WCTYPE(iswcntrl);
CHECK_WCTYPE(iswdigit);
CHECK_WCTYPE(iswgraph);
CHECK_WCTYPE(iswlower);
CHECK_WCTYPE(iswprint);
CHECK_WCTYPE(iswpunct);
CHECK_WCTYPE(iswspace);
CHECK_WCTYPE(iswupper);
CHECK_WCTYPE(iswxdigit);
#undef CHECK_WCTYPE
_Static_assert(_Generic(&wctype, wctype_t (*)(const char *): 1, default: 0) &&
               _Generic(&wctype_l, wctype_t (*)(const char *, locale_t): 1, default: 0) &&
               _Generic(&iswctype, int (*)(wint_t, wctype_t): 1, default: 0) &&
               _Generic(&iswctype_l, int (*)(wint_t, wctype_t, locale_t): 1, default: 0),
               "wide descriptor ABI");
_Static_assert(_Generic(&wctrans, wctrans_t (*)(const char *): 1, default: 0) &&
               _Generic(&wctrans_l, wctrans_t (*)(const char *, locale_t): 1, default: 0) &&
               _Generic(&towctrans, wint_t (*)(wint_t, wctrans_t): 1, default: 0) &&
               _Generic(&towctrans_l, wint_t (*)(wint_t, wctrans_t, locale_t): 1, default: 0) &&
               _Generic(&towlower, wint_t (*)(wint_t): 1, default: 0) &&
               _Generic(&towlower_l, wint_t (*)(wint_t, locale_t): 1, default: 0) &&
               _Generic(&towupper, wint_t (*)(wint_t): 1, default: 0) &&
               _Generic(&towupper_l, wint_t (*)(wint_t, locale_t): 1, default: 0), "wide case ABI");
_Static_assert(_Generic(&wcsftime, size_t (*)(wchar_t *, size_t, const wchar_t *, const struct tm *): 1, default: 0),
               "wide calendar format ABI");
_Static_assert(_Generic(&open_wmemstream, FILE *(*)(wchar_t **, size_t *): 1, default: 0),
               "wide memory stream ABI");
_Static_assert(_Generic(&fwprintf, int (*)(FILE *, const wchar_t *, ...): 1, default: 0) &&
               _Generic(&swprintf, int (*)(wchar_t *, size_t, const wchar_t *, ...): 1, default: 0) &&
               _Generic(&vswprintf, int (*)(wchar_t *, size_t, const wchar_t *, va_list): 1, default: 0),
               "wide formatted output ABI");
_Static_assert(_Generic(&wscanf, int (*)(const wchar_t *, ...): 1, default: 0) &&
               _Generic(&fwscanf, int (*)(FILE *, const wchar_t *, ...): 1, default: 0) &&
               _Generic(&swscanf, int (*)(const wchar_t *, const wchar_t *, ...): 1, default: 0) &&
               _Generic(&vswscanf, int (*)(const wchar_t *, const wchar_t *, va_list): 1, default: 0),
               "wide formatted input ABI");
_Static_assert(_Generic(&scanf, int (*)(const char *, ...): 1, default: 0) &&
               _Generic(&fscanf, int (*)(FILE *, const char *, ...): 1, default: 0) &&
               _Generic(&sscanf, int (*)(const char *, const char *, ...): 1, default: 0) &&
               _Generic(&vsscanf, int (*)(const char *, const char *, va_list): 1, default: 0),
               "formatted input ABI");
_Static_assert(_Generic(&fwide, int (*)(FILE *, int): 1, default: 0) &&
               _Generic(&fgetwc, wint_t (*)(FILE *): 1, default: 0) &&
               _Generic(&fgetws, wchar_t *(*)(wchar_t *, int, FILE *): 1, default: 0) &&
               _Generic(&fputwc, wint_t (*)(wchar_t, FILE *): 1, default: 0) &&
               _Generic(&fputws, int (*)(const wchar_t *, FILE *): 1, default: 0) &&
               _Generic(&ungetwc, wint_t (*)(wint_t, FILE *): 1, default: 0),
               "wide stream ABI");
_Static_assert(sizeof(wchar_t) == 4 && sizeof(mbstate_t) == 4 && MB_LEN_MAX >= 4 &&
               _Generic((MB_CUR_MAX), size_t: 1, default: 0), "wide conversion types");
_Static_assert(_Generic(&btowc, wint_t (*)(int): 1, default: 0) &&
               _Generic(&wctob, int (*)(wint_t): 1, default: 0) &&
               _Generic(&mbsinit, int (*)(const mbstate_t *): 1, default: 0) &&
               _Generic(&mbrlen, size_t (*)(const char *, size_t, mbstate_t *): 1, default: 0) &&
               _Generic(&mbrtowc, size_t (*)(wchar_t *, const char *, size_t, mbstate_t *): 1, default: 0) &&
               _Generic(&wcrtomb, size_t (*)(char *, wchar_t, mbstate_t *): 1, default: 0),
               "single character conversion ABI");
_Static_assert(_Generic(&mbsrtowcs, size_t (*)(wchar_t *, const char **, size_t, mbstate_t *): 1, default: 0) &&
               _Generic(&mbsnrtowcs, size_t (*)(wchar_t *, const char **, size_t, size_t, mbstate_t *): 1, default: 0) &&
               _Generic(&wcsrtombs, size_t (*)(char *, const wchar_t **, size_t, mbstate_t *): 1, default: 0) &&
               _Generic(&wcsnrtombs, size_t (*)(char *, const wchar_t **, size_t, size_t, mbstate_t *): 1, default: 0),
               "restartable string conversion ABI");
_Static_assert(_Generic(&wcsnlen, size_t (*)(const wchar_t *, size_t): 1, default: 0) &&
               _Generic(&wcslcat, size_t (*)(wchar_t *, const wchar_t *, size_t): 1, default: 0) &&
               _Generic(&wcstok, wchar_t *(*)(wchar_t *, const wchar_t *, wchar_t **): 1, default: 0) &&
               _Generic(&wcsxfrm_l, size_t (*)(wchar_t *, const wchar_t *, size_t, locale_t): 1, default: 0) &&
               _Generic(&wmemmove, wchar_t *(*)(wchar_t *, const wchar_t *, size_t): 1, default: 0) &&
               _Generic(&wcswidth, int (*)(const wchar_t *, size_t): 1, default: 0),
               "wide strings and memory ABI");
_Static_assert(_Generic(&mblen, int (*)(const char *, size_t): 1, default: 0) &&
               _Generic(&mbtowc, int (*)(wchar_t *, const char *, size_t): 1, default: 0) &&
               _Generic(&wctomb, int (*)(char *, wchar_t): 1, default: 0) &&
               _Generic(&mbstowcs, size_t (*)(wchar_t *, const char *, size_t): 1, default: 0) &&
               _Generic(&wcstombs, size_t (*)(char *, const wchar_t *, size_t): 1, default: 0),
               "legacy string conversion ABI");
_Static_assert(sizeof(struct passwd) == 28 && __builtin_offsetof(struct passwd, pw_gid) == 12,
               "passwd record ABI");
_Static_assert(_Generic(&getpwent, struct passwd *(*)(void): 1, default: 0) &&
               _Generic(&setpwent, void (*)(void): 1, default: 0) &&
               _Generic(&endpwent, void (*)(void): 1, default: 0), "passwd cursor function ABI");
_Static_assert(_Generic(&getgrent, struct group *(*)(void): 1, default: 0) &&
               _Generic(&setgrent, void (*)(void): 1, default: 0) &&
               _Generic(&endgrent, void (*)(void): 1, default: 0), "group cursor function ABI");
_Static_assert(_Generic(&getpwnam_r, int (*)(const char *, struct passwd *, char *, size_t, struct passwd **): 1,
                        default: 0) &&
               _Generic(&getpwuid_r, int (*)(uid_t, struct passwd *, char *, size_t, struct passwd **): 1,
                        default: 0), "passwd lookup ABI");
_Static_assert(sizeof(struct group) == 16 && __builtin_offsetof(struct group, gr_mem) == 12, "group record ABI");
_Static_assert(_Generic(&getgrnam_r, int (*)(const char *, struct group *, char *, size_t, struct group **): 1,
                        default: 0) &&
               _Generic(&getgrgid_r, int (*)(gid_t, struct group *, char *, size_t, struct group **): 1,
                        default: 0), "group lookup ABI");
_Static_assert(sizeof(sem_t) == 4 && _Alignof(sem_t) == 4, "semaphore ABI");
_Static_assert(SEM_VALUE_MAX == INT_MAX, "semaphore value range");
_Static_assert(_Generic(&sem_open, sem_t *(*)(const char *, int, ...): 1, default: 0), "sem_open ABI");
_Static_assert(_Generic(&sem_close, int (*)(sem_t *): 1, default: 0), "sem_close ABI");
_Static_assert(_Generic(&strerror_r, int (*)(int, char *, size_t): 1, default: 0), "strerror_r ABI");
_Static_assert(_Generic(&strtok_r, char *(*)(char *, const char *, char **): 1, default: 0), "strtok_r ABI");
_Static_assert(sizeof(int8_t) == 1 && sizeof(int16_t) == 2 &&
               sizeof(int32_t) == 4 && sizeof(int64_t) == 8, "stdint exact widths");
_Static_assert(sizeof(int_least8_t) == 1 && sizeof(uint_least16_t) == 2 &&
               sizeof(int_fast8_t) == 4 && sizeof(uint_fast16_t) == 4 &&
               sizeof(int_fast64_t) == 8, "stdint least and fast widths");
#define CHECK_LIMITS(family, bits) \
    _Static_assert(INT_##family##_MIN == INT##bits##_MIN && \
                   INT_##family##_MAX == INT##bits##_MAX && \
                   UINT_##family##_MAX == UINT##bits##_MAX, #family " limits")
CHECK_LIMITS(LEAST8, 8);
CHECK_LIMITS(LEAST16, 16);
CHECK_LIMITS(LEAST32, 32);
CHECK_LIMITS(LEAST64, 64);
CHECK_LIMITS(FAST8, 32);
CHECK_LIMITS(FAST16, 32);
CHECK_LIMITS(FAST32, 32);
CHECK_LIMITS(FAST64, 64);
#undef CHECK_LIMITS
_Static_assert(sizeof(intptr_t) == sizeof(void *) && sizeof(uintptr_t) == sizeof(void *) &&
               sizeof(intmax_t) == 8 && sizeof(imaxdiv_t) == 16 &&
               __builtin_offsetof(imaxdiv_t, rem) == 8, "inttypes ABI widths");
_Static_assert(INT64_MIN == -INT64_C(9223372036854775807) - 1 &&
               UINTMAX_MAX == UINTMAX_C(18446744073709551615) && INTPTR_MAX == INT32_MAX &&
               SIZE_MAX == UINT32_MAX && SIG_ATOMIC_MAX == INT32_MAX && WINT_MAX == UINT32_MAX,
               "stdint limits");
_Static_assert(_Generic(UINT8_C(1), int: 1, default: 0) &&
               _Generic(UINT32_C(1), unsigned int: 1, default: 0) &&
               _Generic(INTMAX_C(1), long long: 1, default: 0), "stdint constant types");
_Static_assert(sizeof(div_t) == 8 && sizeof(ldiv_t) == 8 && sizeof(lldiv_t) == 16 &&
               offsetof(div_t, rem) == 4 && offsetof(ldiv_t, rem) == 4 && offsetof(lldiv_t, rem) == 8,
               "stdlib division result layout");
_Static_assert(_Generic(&abs, int (*)(int): 1, default: 0) &&
               _Generic(&labs, long (*)(long): 1, default: 0) &&
               _Generic(&llabs, long long (*)(long long): 1, default: 0) &&
               _Generic(&div, div_t (*)(int, int): 1, default: 0) &&
               _Generic(&ldiv, ldiv_t (*)(long, long): 1, default: 0) &&
               _Generic(&lldiv, lldiv_t (*)(long long, long long): 1, default: 0),
               "stdlib signed arithmetic ABI");
_Static_assert(_Generic(&imaxdiv, imaxdiv_t (*)(intmax_t, intmax_t): 1, default: 0) &&
               _Generic(&imaxabs, intmax_t (*)(intmax_t): 1, default: 0) &&
               _Generic(&strtoimax, intmax_t (*)(const char *, char **, int): 1, default: 0) &&
               _Generic(&strtoumax, uintmax_t (*)(const char *, char **, int): 1, default: 0) &&
               _Generic(&wcstoimax, intmax_t (*)(const wchar_t *, wchar_t **, int): 1, default: 0) &&
               _Generic(&wcstoumax, uintmax_t (*)(const wchar_t *, wchar_t **, int): 1, default: 0),
               "inttypes function ABI");

extern void check_integer_print(const char *, ...) __attribute__((format(printf, 1, 2)));
extern void check_integer_scan(const char *, ...) __attribute__((format(scanf, 1, 2)));
static void check_integer_formats(void) {
    int8_t a = 0;
    uint_least16_t b = 0;
    int_fast16_t c = 0;
    uint64_t d = 0;
    intmax_t e = 0;
    uintptr_t f = 0;
    check_integer_print("%" PRId8 " %" PRIuLEAST16 " %" PRIdFAST16 " %" PRIX64 " %" PRIdMAX " %" PRIxPTR,
                        a, b, c, d, e, f);
    check_integer_scan("%" SCNd8 " %" SCNuLEAST16 " %" SCNdFAST16 " %" SCNx64 " %" SCNdMAX " %" SCNxPTR,
                       &a, &b, &c, &d, &e, &f);
}

_Static_assert(sizeof(long) == 4 && sizeof(long long) == 8, "integer conversion widths");
_Static_assert(_Generic(&strtol, long (*)(const char *, char **, int): 1, default: 0), "strtol ABI");
_Static_assert(_Generic(&strtoul, unsigned long (*)(const char *, char **, int): 1, default: 0), "strtoul ABI");
_Static_assert(_Generic(&strtoll, long long (*)(const char *, char **, int): 1, default: 0), "strtoll ABI");
_Static_assert(_Generic(&strtoull, unsigned long long (*)(const char *, char **, int): 1, default: 0), "strtoull ABI");
_Static_assert(_Generic(&a64l, long (*)(const char *): 1, default: 0) &&
               _Generic(&l64a, char *(*)(long): 1, default: 0), "radix-64 conversion ABI");
_Static_assert(_Generic(&atof, double (*)(const char *): 1, default: 0) &&
               _Generic(&strtof, float (*)(const char *, char **): 1, default: 0) &&
               _Generic(&strtod, double (*)(const char *, char **): 1, default: 0) &&
               _Generic(&strtold, long double (*)(const char *, char **): 1, default: 0) &&
               _Generic(&wcstof, float (*)(const wchar_t *, wchar_t **): 1, default: 0) &&
               _Generic(&wcstod, double (*)(const wchar_t *, wchar_t **): 1, default: 0) &&
               _Generic(&wcstold, long double (*)(const wchar_t *, wchar_t **): 1, default: 0),
               "floating-point conversion ABI");
_Static_assert(_Generic(&wcstol, long (*)(const wchar_t *, wchar_t **, int): 1, default: 0) &&
               _Generic(&wcstoll, long long (*)(const wchar_t *, wchar_t **, int): 1, default: 0) &&
               _Generic(&wcstoul, unsigned long (*)(const wchar_t *, wchar_t **, int): 1, default: 0) &&
               _Generic(&wcstoull, unsigned long long (*)(const wchar_t *, wchar_t **, int): 1, default: 0),
               "wide integer conversion ABI");
_Static_assert(_Generic(&mkstemp, int (*)(char *): 1, default: 0), "mkstemp ABI");
_Static_assert(_Generic(&mkdtemp, char *(*)(char *): 1, default: 0), "mkdtemp ABI");
typedef int (*compare_element)(const void *, const void *);
_Static_assert(_Generic(&qsort, void (*)(void *, size_t, size_t, compare_element): 1, default: 0),
               "qsort ABI");
_Static_assert(_Generic(&bsearch, void *(*)(const void *, const void *,
                                          size_t, size_t, compare_element): 1, default: 0),
               "bsearch ABI");
_Static_assert(_Generic(&lfind, void *(*)(const void *, const void *, size_t *,
                                         size_t, compare_element): 1, default: 0) &&
               _Generic(&lsearch, void *(*)(const void *, void *, size_t *,
                                           size_t, compare_element): 1, default: 0) &&
               _Generic(&insque, void (*)(void *, void *): 1, default: 0) &&
               _Generic(&remque, void (*)(void *): 1, default: 0), "search ABI");
_Static_assert(sizeof(ENTRY) == 8 && _Alignof(ENTRY) == 4 &&
               offsetof(ENTRY, key) == 0 && offsetof(ENTRY, data) == 4 &&
               FIND == 0 && ENTER == 1 &&
               _Generic(&hcreate, int (*)(size_t): 1, default: 0) &&
               _Generic(&hdestroy, void (*)(void): 1, default: 0) &&
               _Generic(&hsearch, ENTRY *(*)(ENTRY, ACTION): 1, default: 0), "hash search ABI");
typedef void (*visit_node)(const posix_tnode *, VISIT, int);
_Static_assert(preorder == 0 && postorder == 1 && endorder == 2 && leaf == 3 &&
               _Generic(&tfind, posix_tnode *(*)(const void *, posix_tnode *const *,
                                                compare_element): 1, default: 0) &&
               _Generic(&tsearch, posix_tnode *(*)(const void *, posix_tnode **,
                                                  compare_element): 1, default: 0) &&
               _Generic(&tdelete, void *(*)(const void *, posix_tnode **,
                                           compare_element): 1, default: 0) &&
               _Generic(&twalk, void (*)(const posix_tnode *, visit_node): 1, default: 0),
               "tree search ABI");
_Static_assert(_Generic(&getopt, int (*)(int, char *const *, const char *): 1, default: 0), "getopt ABI");
_Static_assert(_Generic(&getsubopt, int (*)(char **, char *const *, char **): 1, default: 0), "getsubopt ABI");
_Static_assert(_Generic(&fnmatch, int (*)(const char *, const char *, int): 1, default: 0), "fnmatch ABI");
_Static_assert(_Generic(&regcomp, int (*)(regex_t *, const char *, int): 1, default: 0) &&
               _Generic(&regexec, int (*)(const regex_t *, const char *, size_t, regmatch_t *, int): 1, default: 0) &&
               _Generic(&regerror, size_t (*)(int, const regex_t *, char *, size_t): 1, default: 0) &&
               _Generic(&regfree, void (*)(regex_t *): 1, default: 0) &&
               sizeof(regoff_t) == 4 && (regoff_t)-1 < 0 && sizeof(regmatch_t) == 8 &&
               sizeof(regex_t) == 8 && __builtin_offsetof(regex_t, re_nsub) == 0, "regex ABI");
_Static_assert(FNM_IGNORECASE == FNM_CASEFOLD && FNM_CASEFOLD == 16 && FNM_NOMATCH == 1 &&
               FNM_NOESCAPE == 2 && (FNM_PATHNAME | FNM_PERIOD) == 5, "fnmatch flags");
typedef int (*visit_file)(const char *, const struct stat *, int, struct FTW *);
typedef int (*visit_legacy_file)(const char *, const struct stat *, int);
_Static_assert(_Generic(&ftw, int (*)(const char *, visit_legacy_file, int): 1, default: 0), "ftw ABI");
_Static_assert(_Generic(&nftw, int (*)(const char *, visit_file, int, int): 1, default: 0), "nftw ABI");
_Static_assert(sizeof(struct FTW) == 8 && __builtin_offsetof(struct FTW, level) == 4 &&
               FTW_DP == 5 && FTW_XDEV == 16, "nftw layout and selectors");
typedef int (*glob_error)(const char *, int);
_Static_assert(_Generic(&glob, int (*)(const char *, int, glob_error, glob_t *): 1, default: 0) &&
               _Generic(&globfree, void (*)(glob_t *): 1, default: 0), "glob ABI");
_Static_assert(sizeof(glob_t) == 12 && __builtin_offsetof(glob_t, gl_pathv) == 4 &&
               __builtin_offsetof(glob_t, gl_offs) == 8, "glob_t layout");
_Static_assert((GLOB_DOOFFS | GLOB_APPEND) == 40 && GLOB_NOMATCH == 3, "glob flags");
_Static_assert(_Generic(&optarg, char **: 1, default: 0) &&
               _Generic(&optind, int *: 1, default: 0) &&
               _Generic(&opterr, int *: 1, default: 0) &&
               _Generic(&optopt, int *: 1, default: 0), "getopt globals ABI");
_Static_assert(sizeof(off_t) == 8, "large file offsets");
_Static_assert(_Generic(&posix_fadvise, int (*)(int, off_t, off_t, int): 1, default: 0),
               "posix_fadvise ABI");
_Static_assert(POSIX_FADV_NORMAL == 0 && POSIX_FADV_NOREUSE == 5, "file advice selectors");
_Static_assert(sizeof(jmp_buf) == 44 && sizeof(sigjmp_buf) == 44, "jump ABI");
void check_jump(sigjmp_buf state) {
    if (sigsetjmp(state, 1) == 0) siglongjmp(state, 1);
}
_Static_assert(sizeof(clock_t) == 4 && sizeof(struct tms) == 16 &&
               __builtin_offsetof(struct tms, tms_cstime) == 12, "process times ABI");
clock_t check_process_times(struct tms *buffer) { return times(buffer); }
_Static_assert(sizeof(struct rusage) == 32 && sizeof(struct timeval) == 16 &&
               __builtin_offsetof(struct rusage, ru_stime) == 16, "resource usage ABI");
_Static_assert(sizeof(rlim_t) == 4 && sizeof(struct rlimit) == 8 &&
               __builtin_offsetof(struct rlimit, rlim_max) == 4, "resource limit ABI");
int check_resource_limit(void) {
    struct rlimit limits;
    return getrlimit(RLIMIT_NOFILE, &limits) || setrlimit(RLIMIT_NOFILE, &limits);
}
_Static_assert(NZERO == 20 && PRIO_PROCESS == 0 && PRIO_PGRP == 1 && PRIO_USER == 2,
               "process priority ABI");
int check_priority(id_t pid) {
    return setpriority(PRIO_PROCESS, pid, 0) || getpriority(PRIO_PROCESS, pid) || nice(0);
}
_Static_assert(RLIMIT_CPU == 0 && SIGXCPU == 22, "CPU limit and signal selectors");
_Static_assert(RLIMIT_AS == 9, "address space limit selector");
_Static_assert(RLIMIT_FSIZE == 1 && SIGXFSZ == 23, "file size limit and signal selectors");
int check_truncate(const char *path, int fd) {
    return truncate(path, 4) || ftruncate(fd, 2);
}
_Static_assert(CLOCKS_PER_SEC == 1000000, "processor clock scale");
clock_t check_resource_usage(struct rusage *usage) {
    return getrusage(RUSAGE_SELF, usage) == 0 ? clock() : (clock_t)-1;
}
_Static_assert(_SC_OPEN_MAX == 50 && _SC_PAGESIZE == 51 && _SC_THREADS == 89 &&
               _SC_PAGE_SIZE == _SC_PAGESIZE, "sysconf selectors");
long check_system_limit(void) { return sysconf(_SC_OPEN_MAX); }
_Static_assert(_CS_PATH == 1 && _CS_V7_ENV == 33, "confstr selectors");
size_t check_configuration_string(char *buffer, size_t size) {
    return confstr(_CS_PATH, buffer, size);
}
_Static_assert(_PC_NAME_MAX == 1 && _PC_PIPE_BUF == 3, "pathconf selectors");
_Static_assert(_PC_FILESIZEBITS == 13 && _PC_TIMESTAMP_RESOLUTION == 14, "volume limit selectors");
long check_path_limit(const char *path) { return pathconf(path, _PC_NAME_MAX); }
long check_descriptor_limit(int fd) { return fpathconf(fd, _PC_PIPE_BUF); }
_Static_assert(CHAR_BIT == 8 && UINT_MAX == 4294967295U && PATH_MAX >= _XOPEN_PATH_MAX,
               "C and pathname limits");
int check_realpath(const char *path) {
    char buffer[PATH_MAX];
    char *allocated = realpath(path, NULL);
    free(allocated);
    return realpath(path, buffer) == buffer;
}
int check_vm(void) {
    void *page = mmap(NULL, 4096, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
    return page != MAP_FAILED && mprotect(page, 4096, PROT_READ) == 0 && munmap(page, 4096) == 0;
}
int check_named_memory(void) {
    int fd = shm_open("/header-check", O_CREAT | O_RDWR, 0600);
    return fd >= 0 && close(fd) == 0 && shm_unlink("/header-check") == 0;
}
_Static_assert(SCHED_SPORADIC == 3 && sizeof(struct sched_param) == 48 &&
               _Alignof(struct sched_param) == 8 &&
               __builtin_offsetof(struct sched_param, sched_ss_low_priority) == 4 &&
               __builtin_offsetof(struct sched_param, sched_ss_repl_period) == 8 &&
               __builtin_offsetof(struct sched_param, sched_ss_init_budget) == 24 &&
               __builtin_offsetof(struct sched_param, sched_ss_max_repl) == 40,
               "scheduling ABI");
_Static_assert(sizeof(posix_spawnattr_t) == 72 && sizeof(posix_spawn_file_actions_t) == 4872 &&
               _Alignof(posix_spawnattr_t) == 8 && _Alignof(posix_spawn_file_actions_t) == 4,
               "spawn ABI");
_Static_assert(sizeof(pthread_attr_t) == 64 && _Alignof(pthread_attr_t) == 8, "pthread attribute ABI");
int check_termination(void (*cleanup)(void)) {
    if (atexit(cleanup)) _Exit(EXIT_FAILURE);
    if (!getenv("HOME")) exit(EXIT_SUCCESS);
    return 0;
}
int check_environment(char *assignment) {
    return setenv("MODE", "start", 0) || putenv(assignment) || unsetenv("MODE");
}
char *check_secure_environment(void) {
    return secure_getenv("MODE");
}
_Static_assert(sizeof(fpos_t) == sizeof(off_t), "stdio positions");
_Static_assert(_Generic(&fmemopen, FILE *(*)(void *, size_t, const char *): 1, default: 0),
               "fmemopen ABI");
int check_formatted(char *text, size_t size, const char *format, ...) {
    va_list args;
    va_start(args, format);
    int count = vsnprintf(text, size, format, args);
    va_end(args);
    return count;
}
int check_heap(FILE *stream) {
    char *text = NULL;
    size_t capacity = 0;
    ssize_t length = getline(&text, &capacity, stream);
    free(text);
    if (length < 0 || asprintf(&text, "%ld", (long)length) < 0) return 0;
    free(text);
    return 1;
}
int check_stdio(FILE *stream, char *bytes) {
    fpos_t position;
    return setvbuf(stream, NULL, _IOLBF, BUFSIZ) == 0 &&
           fwrite("test", 1, 4, stream) == 4 && fflush(NULL) == 0 &&
           fseeko(stream, 0, SEEK_SET) == 0 && fread(bytes, 1, 4, stream) == 4 &&
           fgetpos(stream, &position) == 0 && fsetpos(stream, &position) == 0 &&
           fclose(stream) == 0;
}
int check_exec_family(char **argv, char **envp) {
    return execv(argv[0], argv) || execvp(argv[0], argv) ||
           execl(argv[0], argv[0], (char *)0) ||
           execle(argv[0], argv[0], "one", "two", "three", (char *)0, envp) ||
           execlp(argv[0], argv[0], (char *)0);
}
int check_spawn(pid_t *pid, char **argv) {
    posix_spawn_file_actions_t actions;
    posix_spawnattr_t attrs;
    return posix_spawn_file_actions_init(&actions) ||
           posix_spawn_file_actions_addchdir(&actions, "/tmp") ||
           posix_spawnattr_init(&attrs) ||
           posix_spawnattr_setflags(&attrs, POSIX_SPAWN_SETSID) ||
           posix_spawnp(pid, argv[0], &actions, &attrs, argv, environ);
}
_Static_assert((O_SYNC & O_DSYNC) == 0, "sync status flags");
int check_sync(int fd) { return fsync(fd) || fdatasync(fd); }
_Static_assert(sizeof(struct flock) == 32 && __builtin_offsetof(struct flock, l_start) == 8 &&
               __builtin_offsetof(struct flock, l_pid) == 24, "record lock ABI");
int check_lock(int fd) {
    struct flock lock = { F_WRLCK, SEEK_SET, 0, 4, 0 };
    return fcntl(fd, F_OFD_SETLK, &lock) || lockf(fd, F_TEST, 4);
}
_Static_assert(sizeof(struct iovec) == 8 && __builtin_offsetof(struct iovec, iov_len) == 4,
               "vector ABI");
ssize_t check_vector(int fd, char *first, char *second) {
    struct iovec iov[2] = {{first, 4}, {second, 8}};
    return readv(fd, iov, 2) == 12 ? writev(fd, iov, 2) : -1;
}
_Static_assert(sizeof(time_t) == 8 && sizeof(struct timespec) == 16, "stat timestamps");
_Static_assert(sizeof(struct stat) == 104 &&
               __builtin_offsetof(struct stat, st_size) == 32 &&
               __builtin_offsetof(struct stat, st_mtim) == 72, "stat ABI");
int check_clock(struct timespec *time) {
    const struct timespec duration = {0, 5000};
    return clock_getres(CLOCK_MONOTONIC, 0) == 0 &&
           clock_gettime(CLOCK_MONOTONIC, time) == 0 &&
           clock_settime(CLOCK_REALTIME, &duration) == 0 &&
           clock_nanosleep(CLOCK_MONOTONIC, TIMER_ABSTIME, time, 0) == 0 &&
           nanosleep(&duration, 0) == 0;
}
int check_file_times(int dir, int file, const char *path) {
    struct timespec times[2];
    times[0].tv_nsec = UTIME_OMIT;
    times[1].tv_nsec = UTIME_NOW;
    return futimens(file, 0) == 0 &&
           utimensat(dir, path, times, AT_SYMLINK_NOFOLLOW) == 0;
}
int check_stat(const char *path, int fd, struct stat *info) {
    return stat(path, info) == 0 && S_ISREG(info->st_mode) && fstat(fd, info) == 0;
}
_Static_assert(sizeof(struct posix_dent) == 784 &&
               __builtin_offsetof(struct posix_dent, d_type) == 10 &&
               __builtin_offsetof(struct posix_dent, d_name) == 16, "directory ABI");
ssize_t check_directory(int fd, struct posix_dent *entry) {
    return posix_getdents(fd, entry, sizeof(*entry), DT_FORCE_TYPE);
}
_Static_assert(sizeof(struct dirent) == sizeof(struct posix_dent) &&
               __builtin_offsetof(struct dirent, d_name) == 16, "directory stream ABI");
int check_directory_stream(const char *path, struct dirent ***entries) {
    DIR *dir = opendir(path);
    if (!dir)
        return -1;
    long location = telldir(dir);
    struct dirent *entry = readdir(dir);
    if (entry)
        seekdir(dir, location);
    rewinddir(dir);
    return closedir(dir) == 0 ? scandir(path, entries, 0, alphasort) : -1;
}
char *check_working_directory(int fd, char *buf, size_t size) {
    return chdir("/sub") == 0 && fchdir(fd) == 0 ? getcwd(buf, size) : 0;
}
int check_writable_file(void) {
    return open("/tmp/c-file", O_CREAT | O_EXCL | O_RDWR, (mode_t)0640);
}
int check_file_lifetime(int fd, const char *path) {
    return ftruncate(fd, (off_t)5) == 0 &&
           fsync(fd) == 0 && fdatasync(fd) == 0 && unlink(path) == 0;
}
ssize_t check_positioned(int fd, char *buf, size_t len, off_t offset) {
    ssize_t read = pread(fd, buf, len, offset);
    return read < 0 ? read : pwrite(fd, buf, (size_t)read, offset);
}
int check_file_names(const char *path, const char *alias, const char *new_path) {
    return link(path, alias) == 0 && rename(alias, new_path) == 0;
}
int check_tmp_directory(const char *path) {
    return mkdir(path, 0750) == 0 && rmdir(path) == 0;
}
int check_at(int dir, struct stat *info) {
    return mkdirat(dir, "sub", 0700) == 0 &&
           openat(dir, "sub/file", O_CREAT | O_RDWR, (mode_t)0610) >= 0 &&
           fstatat(dir, "sub/file", info, AT_SYMLINK_NOFOLLOW) == 0 &&
           renameat(dir, "sub/file", dir, "moved") == 0 &&
           linkat(dir, "moved", dir, "alias", AT_SYMLINK_FOLLOW) == 0 &&
           unlinkat(dir, "alias", 0) == 0 &&
           unlinkat(AT_FDCWD, "/tmp/base/sub", AT_REMOVEDIR) == 0;
}
int check_symlink(int dir, struct stat *info, char *buf, size_t len) {
    return symlink("target", "/tmp/link") == 0 &&
           symlinkat("target", dir, "link") == 0 &&
           lstat("/tmp/link", info) == 0 && S_ISLNK(info->st_mode) &&
           readlink("/tmp/link", buf, len) > 0 &&
           readlinkat(dir, "link", buf, len) > 0 &&
           openat(dir, "link", O_RDONLY | O_NOFOLLOW) == -1 && errno == ELOOP;
}
int check_identity(int dir, uid_t uid, gid_t gid) {
    mode_t mask = umask(0027);
    return fchmod(dir, 0750) == 0 &&
           fchmodat(dir, "file", 0640, 0) == 0 &&
           chmod("/tmp/file", mask) == 0 &&
           setgid(gid) == 0 && setegid(gid) == 0 &&
           setuid(uid) == 0 && seteuid(uid) == 0 &&
           getgid() == gid && getegid() == gid &&
           getuid() == uid && geteuid() == uid &&
           open("/tmp", O_SEARCH) >= 0;
}
int check_ownership(int fd, int dir, const char *path, uid_t uid, gid_t gid) {
    gid_t groups[2] = {gid, 0};
    return setgroups(1, groups) == 0 && getgroups(2, groups) == 1 &&
           access(path, F_OK) == 0 && faccessat(dir, path, R_OK, AT_EACCESS) == 0 &&
           chown(path, uid, gid) == 0 && lchown(path, uid, gid) == 0 &&
           fchown(fd, (uid_t)-1, gid) == 0 &&
           fchownat(dir, path, uid, gid, AT_SYMLINK_NOFOLLOW) == 0;
}
_Static_assert(S_ISUID == 04000 && S_ISGID == 02000, "set-ID mode ABI");
_Static_assert(sizeof(struct termios) == 32 &&
               __builtin_offsetof(struct termios, c_cc) == 16 && VQUIT == 8 && VLNEXT == 12 &&
               ECHOCTL == 1024, "termios ABI");
_Static_assert(sizeof(speed_t) == 4 && B0 == 0 && B38400 == 15, "terminal speed ABI");
_Static_assert(_Generic(&cfsetispeed, int (*)(struct termios *, speed_t): 1, default: 0), "cfsetispeed ABI");
_Static_assert(sizeof(struct winsize) == 4 &&
               __builtin_offsetof(struct winsize, ws_col) == 2 && SIGWINCH == 24,
               "terminal window ABI");
int change_terminal_size(void) {
    struct winsize size;
    if (tcgetwinsize(STDIN_FILENO, &size) < 0) return -1;
    size.ws_col = 132;
    return tcsetwinsize(STDIN_FILENO, &size);
}
int configure_terminal(struct termios *attrs) {
    attrs->c_iflag = ICRNL | IGNCR | INLCR | ISTRIP;
    attrs->c_oflag = OPOST | ONLCR | OCRNL | ONOCR | ONLRET;
    attrs->c_lflag |= ECHOK | ECHONL;
    attrs->c_cc[VQUIT] = 0x1c;
    attrs->c_iflag |= IXON | IXANY | IXOFF;
    attrs->c_cc[VSTART] = 0x11;
    attrs->c_cc[VSTOP] = 0x13;
    return tcsetattr(STDIN_FILENO, TCSANOW, attrs);
}
_Static_assert(WEXITSTATUS(71 << 8) == 71 && WIFEXITED(71 << 8), "normal exit");
_Static_assert(WTERMSIG(11) == 11 && !WIFEXITED(11), "signal termination");
_Static_assert(WIFSTOPPED((SIGTSTP << 8) | 0x7f)
               && WSTOPSIG((SIGTSTP << 8) | 0x7f) == SIGTSTP, "job stop status");
_Static_assert(WIFCONTINUED(0xffff) && !WIFSTOPPED(0xffff), "job continue status");
_Static_assert(sizeof(id_t) == 4 && sizeof(idtype_t) == 4, "waitid selector ABI");
_Static_assert(sizeof(siginfo_t) == 32 &&
               __builtin_offsetof(siginfo_t, si_uid) == 16 &&
               __builtin_offsetof(siginfo_t, si_status) == 24, "siginfo ABI");
_Static_assert(WEXITED == 8 && WNOWAIT == 16 && WSTOPPED == WUNTRACED, "waitid options");
int check_waitid(id_t id, siginfo_t *info) {
    return waitid(P_PID, id, info, WEXITED | WNOWAIT);
}
pid_t check_process(int *status) {
    return waitpid(fork(), status, WNOHANG);
}
int check_exec(char *const argv[], char *const envp[]) {
    return execve("/program", argv, envp);
}
int check_fexec(char *const argv[], char *const envp[]) {
    int fd = open("/program", O_EXEC | O_CLOEXEC);
    return fd < 0 ? -1 : fexecve(fd, argv, envp);
}
pid_t check_terminal_group(int fd) {
    pid_t group = tcgetpgrp(fd);
    return group > 0 && tcsetpgrp(fd, group) == 0 ? group : -1;
}
pid_t check_process_group(pid_t child) {
    pid_t group = getpgid(child);
    return group == getpgrp() && getppid() >= 0 && setpgid(child, group) == 0
        ? getsid(child) : setsid();
}
_Static_assert(sizeof(sigset_t) == 4 && sizeof(struct sigaction) == 12, "signal ABI");
_Static_assert(sizeof(ucontext_t) == 88 &&
               __builtin_offsetof(ucontext_t, uc_sigmask) == 4 &&
               __builtin_offsetof(ucontext_t, uc_mcontext) == 20, "signal context ABI");
_Static_assert(ILL_ILLOPC != ILL_PRVOPC && BUS_ADRALN != BUS_ADRERR &&
               SEGV_MAPERR != SEGV_ACCERR, "hardware signal reasons");
_Static_assert(sizeof(stack_t) == 12 && SS_ONSTACK == 1 && SS_DISABLE == 2 &&
               MINSIGSTKSZ > 0 && SIGSTKSZ >= MINSIGSTKSZ, "alternate stack ABI");
int check_alt_stack(void *memory) {
    stack_t stack = {.ss_sp = memory, .ss_size = SIGSTKSZ};
    return sigaltstack(&stack, 0);
}
int check_signal_info(const sigset_t *set, siginfo_t *info, const struct timespec *limit) {
    return limit ? sigtimedwait(set, info, limit) : sigwaitinfo(set, info);
}
_Static_assert(SIGRTMAX - SIGRTMIN + 1 == RTSIG_MAX && SIGQUEUE_MAX >= _POSIX_SIGQUEUE_MAX,
               "queued signal limits");
int check_sigqueue(pid_t pid, void *address) {
    union sigval value = { .sival_ptr = address };
    return sigqueue(pid, SIGRTMIN, value);
}
_Static_assert(sizeof(timer_t) == 4 && sizeof(struct sigevent) == 20 &&
               sizeof(struct itimerspec) == 32, "process timer ABI");
int check_process_timer(void) {
    timer_t timer;
    struct sigevent event = {.sigev_notify = SIGEV_SIGNAL, .sigev_signo = SIGALRM,
                             .sigev_value = {.sival_int = 17}};
    struct itimerspec time = {.it_value = {1, 0}};
    return timer_create(CLOCK_MONOTONIC, &event, &timer) ||
           timer_settime(timer, 0, &time, 0) || timer_gettime(timer, &time) ||
           timer_getoverrun(timer) < 0 || timer_delete(timer);
}
static void context_handler(int number, siginfo_t *info, void *arg) {
    ucontext_t *context = arg;
    volatile unsigned int saved_pc = context->uc_mcontext.pc;
    volatile pid_t sender = info->si_pid;
    (void)saved_pc;
    (void)sender;
    (void)number;
}
int check_siginfo(void) {
    struct sigaction action = { .sa_sigaction = context_handler, .sa_flags = SA_SIGINFO };
    return sigaction(SIGUSR1, &action, 0);
}
_Static_assert(sizeof(struct pollfd) == 8 && sizeof(nfds_t) == 4, "poll ABI");
int check_poll(void) {
    struct pollfd file = { .fd = 1, .events = POLLOUT };
    const struct timespec timeout = {0, 0};
    const sigset_t mask = 0;
    return poll(&file, 1, 0) == 1 && file.revents == POLLOUT &&
           ppoll(&file, 1, &timeout, &mask) == 1 && file.revents == POLLOUT;
}
_Static_assert(sizeof(fd_set) == 4 && FD_SETSIZE == 32, "fd_set ABI");
_Static_assert(sizeof(struct timeval) == 16 &&
               __builtin_offsetof(struct timeval, tv_usec) == 8, "timeval ABI");
int check_socketpair(void) {
    int pair[2] = {-1, -1};
    char *const input = "x";
    char output;
    return socketpair(AF_UNIX, SOCK_STREAM | SOCK_CLOEXEC, 0, pair) == 0 &&
           send(pair[0], input, 1, MSG_NOSIGNAL) == 1 &&
           recv(pair[1], &output, 1, MSG_PEEK) == 1 && output == 'x' &&
           shutdown(pair[0], SHUT_WR) == 0 && close(pair[0]) == 0 && close(pair[1]) == 0;
}
int check_accept4(int listener, struct sockaddr *address, socklen_t *length) {
    return accept4(listener, address, length, SOCK_NONBLOCK | SOCK_CLOEXEC | SOCK_CLOFORK);
}
int check_socket_options(int fd) {
    const int options[] = {SO_TYPE, SO_ACCEPTCONN, SO_SNDBUF, SO_RCVBUF};
    for (unsigned i = 0; i < sizeof(options) / sizeof(*options); i++) {
        int value;
        socklen_t length = sizeof(value);
        if (getsockopt(fd, SOL_SOCKET, options[i], &value, &length) < 0) return 0;
    }
    return 1;
}
_Static_assert(sizeof(struct timeval) == 16 && __builtin_offsetof(struct timeval, tv_usec) == 8,
               "socket timeout ABI");
int check_socket_timeout(int fd) {
    const struct timeval configured = {0, 250000, 0};
    struct timeval actual;
    socklen_t length = sizeof(actual);
    return setsockopt(fd, SOL_SOCKET, SO_RCVTIMEO, &configured, sizeof(configured)) == 0 &&
           getsockopt(fd, SOL_SOCKET, SO_RCVTIMEO, &actual, &length) == 0 &&
           length == sizeof(actual) && actual.tv_sec == 0 && actual.tv_usec == configured.tv_usec;
}
_Static_assert(sizeof(struct msghdr) == 28 &&
               __builtin_offsetof(struct msghdr, msg_iov) == 8 &&
               __builtin_offsetof(struct msghdr, msg_flags) == 24, "msghdr ABI");
_Static_assert(sizeof(struct cmsghdr) == 12 && CMSG_LEN(sizeof(int)) == 16 &&
               CMSG_SPACE(sizeof(int)) == 16, "cmsghdr ABI");
int check_socket_message(int fd, void *data, size_t length) {
    struct iovec vectors[] = {{data, length}};
    struct msghdr message = {.msg_iov = vectors, .msg_iovlen = 1};
    return sendmsg(fd, &message, MSG_NOSIGNAL) >= 0 && recvmsg(fd, &message, MSG_PEEK) >= 0;
}
int check_unix_datagram(int fd, void *data, size_t length, struct sockaddr *address, socklen_t capacity) {
    return sendto(fd, data, length, MSG_DONTWAIT, address, capacity) >= 0 &&
           recvfrom(fd, data, length, MSG_TRUNC, address, &capacity) >= 0;
}
int check_socket_rights(int fd, int file, void *data, size_t length, struct sockaddr *name, socklen_t namelen) {
    struct iovec vectors[] = {{data, length}};
    union {
        struct cmsghdr header;
        unsigned char bytes[CMSG_SPACE(sizeof(int))];
    } control;
    struct msghdr message = {.msg_name = name, .msg_namelen = namelen,
                             .msg_iov = vectors, .msg_iovlen = 1,
                             .msg_control = control.bytes, .msg_controllen = sizeof(control.bytes)};
    struct cmsghdr *header = CMSG_FIRSTHDR(&message);
    header->cmsg_len = CMSG_LEN(sizeof(file));
    header->cmsg_level = SOL_SOCKET;
    header->cmsg_type = SCM_RIGHTS;
    *(int *)CMSG_DATA(header) = file;
    return CMSG_NXTHDR(&message, header) == 0 && sendmsg(fd, &message, 0) >= 0 &&
           recvmsg(fd, &message, MSG_CMSG_CLOEXEC | MSG_CMSG_CLOFORK) >= 0 &&
           !(message.msg_flags & MSG_CTRUNC);
}
int check_select(void) {
    fd_set writes;
    struct timeval delay = {0, 0};
    const struct timespec timeout = {0, 0};
    const sigset_t mask = SIG_BLOCK;
    FD_ZERO(&writes);
    FD_SET(1, &writes);
    if (select(2, 0, &writes, 0, &delay) != 1 || !FD_ISSET(1, &writes)) return 0;
    FD_CLR(1, &writes);
    return pselect(2, 0, &writes, 0, &timeout, &mask) == 0 && !FD_ISSET(1, &writes);
}
unsigned check_alarm(void) {
    alarm(60);
    return alarm(0);
}
int check_signal_wait(const sigset_t *mask) {
    int number;
    return sigwait(mask, &number) == 0 && number > 0 &&
           sigsuspend(mask) == -1 && pause() == -1 && errno == EINTR;
}
int check_signals(void (*handler)(int)) {
    struct sigaction action = {.sa_handler = handler, .sa_flags = SA_RESTART};
    struct sigaction child = {.sa_handler = handler, .sa_flags = SA_NOCLDSTOP | SA_NOCLDWAIT};
    if (sigaction(SIGCHLD, &child, 0) != 0) return 0;
    sigset_t set;
    return kill(getpid(), 0) == 0 && sigemptyset(&set) == 0 && sigaddset(&set, SIGUSR1) == 0 &&
           sigprocmask(SIG_BLOCK, &set, 0) == 0 && sigaction(SIGUSR1, &action, 0) == 0 &&
           raise(SIGUSR1) == 0 && sigpending(&set) == 0 && sigismember(&set, SIGUSR1) == 1;
}
static int check_fifo(void) {
    struct stat info;
    int dir = open("/tmp", O_RDONLY | O_DIRECTORY);
    return dir >= 0 && mknod("/tmp/c-fifo", S_IFIFO | 0610, (dev_t)0) == 0 &&
           mknodat(dir, "at-fifo", S_IFIFO | 0600, (dev_t)0) == 0 &&
           fstatat(dir, "at-fifo", &info, 0) == 0 && S_ISFIFO(info.st_mode) &&
           lstat("/tmp/c-fifo", &info) == 0 && S_ISFIFO(info.st_mode) &&
           unlinkat(dir, "at-fifo", 0) == 0 && unlink("/tmp/c-fifo") == 0 && close(dir) == 0;
}
_Static_assert(L_ctermid == sizeof("/dev/tty") && TTY_NAME_MAX >= sizeof("/dev/console"),
               "terminal pathname bounds include NUL");
static int check_terminal_names(void) {
    char controlling[L_ctermid], terminal[TTY_NAME_MAX];
    return ctermid(controlling) == controlling && ctermid(NULL) != NULL &&
           ttyname(STDIN_FILENO) != NULL && ttyname_r(STDIN_FILENO, terminal, sizeof(terminal)) == 0 &&
           sysconf(_SC_TTY_NAME_MAX) == TTY_NAME_MAX;
}
int check(void) {
    struct termios attrs;
    int fds[2];
    int fd = dup(STDOUT_FILENO);
    return check_terminal_names() && check_fifo() && pipe(fds) == 0 && pipe2(fds, O_NONBLOCK | O_CLOFORK) == 0 &&
           isatty(STDIN_FILENO) == 1 && isatty(fds[0]) == 0 && tcgetsid(STDIN_FILENO) == getsid(0) &&
           fcntl(fds[0], F_GETFD) == FD_CLOFORK && fcntl(fds[0], F_SETFD, FD_CLOEXEC) == 0 &&
           dup3(fds[1], STDERR_FILENO, O_CLOEXEC) == STDERR_FILENO &&
           open("/missing", O_RDONLY | O_CLOEXEC) == -1 && lseek(fd, 0, SEEK_CUR) == -1 &&
           tcgetattr(STDIN_FILENO, &attrs) == 0 && attrs.c_cc[VSUSP] == 0x1a && tcsetattr(STDIN_FILENO, TCSANOW, &attrs) == 0 &&
           tcflush(STDIN_FILENO, TCIFLUSH) == 0 && tcflush(STDOUT_FILENO, TCOFLUSH) == 0 &&
           tcflush(STDIN_FILENO, TCIOFLUSH) == 0 && tcdrain(STDOUT_FILENO) == 0 &&
           tcflow(STDOUT_FILENO, TCOOFF) == 0 && tcflow(STDOUT_FILENO, TCOON) == 0 &&
           read(STDIN_FILENO, 0, 0) == 0 && getpid() > 0 &&
           dup2(fd, STDERR_FILENO) == STDERR_FILENO &&
           close(fd) == 0 && write(STDERR_FILENO, "x", 1) == 1 && errno != EBADF;
}
_Static_assert(L_tmpnam >= 21 && TMP_MAX >= 10000, "tmpnam limits");
_Static_assert(_Generic(&tmpnam, char *(*)(char *): 1, default: 0), "tmpnam ABI");
C
RUSTC="$rustc" cargo build --manifest-path "$root/os/Cargo.toml" --release --locked \
    --target-dir "$out" --target "$target" -p dcpu32-user --example dcpu32c --example dcpu32crt
bins="$out/$target/release"
mkdir -p "$tmp/protocol-root/etc"
cp "$root/os/rootfs/etc/protocols" "$tmp/protocol-root/etc/protocols"
python3 -c 'import sys; sys.stdout.write("broken nope\nguest-test 222 alias second " + "x" * 600 + " # aliases\nfinal 223")' >> "$tmp/protocol-root/etc/protocols"
cp "$root/os/rootfs/etc/services" "$tmp/protocol-root/etc/services"
python3 -c 'import sys; sys.stdout.write("stream 1053/tcp\ndatagram 1053/udp\nbad 65536/tcp\nbad 1/\nbad +1/tcp\nbad 1/tcp/udp\ntest-service 65432/test " + "x" * 600 + " # aliases")' >> "$tmp/protocol-root/etc/services"
cp "$root/os/rootfs/etc/hosts" "$tmp/protocol-root/etc/hosts"
printf '%s\n' '127.0.0.2 local.example' ':: ignored' '192.0.2.19 guest.example guest' >> "$tmp/protocol-root/etc/hosts"
python3 -c 'print("192.0.2.23 dual.example dual"); print("#" + "x" * 800); print("2001:db8::23 dual.example dual")' >> "$tmp/protocol-root/etc/hosts"
python3 -c 'import sys; sys.stdout.write("bad-address invalid-record\n2001:db8::fe enumeration.example alias " + "x" * 700 + " # aliases")' >> "$tmp/protocol-root/etc/hosts"
cp "$root/os/rootfs/etc/networks" "$tmp/protocol-root/etc/networks"
python3 -c 'import sys; sys.stdout.write("broken 256\nprivate 172.16 corp\nsample 192.0.2 sample-net " + "x" * 650 + "\nlast 255.255.255.255")' >> "$tmp/protocol-root/etc/networks"
python3 - "$tmp/protocol-root/etc" <<'PY_CATALOG'
from pathlib import Path
import struct
import sys

root = Path(sys.argv[1])
(root / "catalog-invalid.cat").write_bytes(b"malformed")
for locale, first in [("ru_RU.UTF-8", b"First message"), ("C", b"C locale message")]:
    folder = root / locale
    folder.mkdir()
    messages = [first, b"Other set"]
    # One column with two collision rows. GNU tables store set ID plus one.
    row_words = (2, 1, 0, 3, 7, len(first) + 1)
    catalog = (struct.pack("<3I", 0x960408de, 1, 2)
               + struct.pack("<6I", *row_words) + struct.pack(">6I", *row_words)
               + b"\0".join(messages) + b"\0")
    (folder / "catalog.cat").write_bytes(catalog)
default = root.parent / "usr/share/locale/C/LC_MESSAGES"
default.mkdir(parents=True)
(default / "catalog.cat").write_bytes(catalog)
PY_CATALOG
tar --format=ustar --owner=0 --group=0 -C "$tmp/protocol-root" -cf "$tmp/protocols.ustar" etc usr
mkdir -p "$tmp/hostid-root/etc"
printf '\230\272\334\376' > "$tmp/hostid-root/etc/hostid"
chmod 0644 "$tmp/hostid-root/etc/hostid"
tar --format=ustar --owner=0 --group=0 -C "$tmp/hostid-root" -cf "$tmp/hostid.ustar" etc
chmod 0666 "$tmp/hostid-root/etc/hostid"
tar --format=ustar --owner=0 --group=0 -C "$tmp/hostid-root" -cf "$tmp/untrusted-hostid.ustar" etc
mkdir -p "$tmp/wordexp-root/bin" "$tmp/wordexp-root/etc" "$tmp/wordexp-root/wordexp"
install -m 755 "$bins/sh" "$bins/echo" "$tmp/wordexp-root/bin/"
touch "$tmp/wordexp-root/wordexp/a.dat" "$tmp/wordexp-root/wordexp/b.dat"
printf '%s\n' 'tildeprobe:x:42:42::/account space/*/:/bin/sh' > "$tmp/wordexp-root/etc/passwd"
tar --format=ustar --owner=0 --group=0 -C "$tmp/wordexp-root" -cf "$tmp/wordexp.ustar" bin etc wordexp
mkdir -p "$tmp/collation-root/usr/share/i18n"
cargo run --manifest-path "$root/os/Cargo.toml" --locked --target-dir "$out" --release \
    -p dcpu32-collation --example primary-equivalences > "$tmp/collation-root/usr/share/i18n/primary-equivalences.bin"
tar --format=ustar --owner=0 --group=0 -C "$tmp/collation-root" -cf "$tmp/collation.ustar" usr
for source in "$root/os/user/tests/collation.c" "$root/os/user/tests/epoll.c" "$root/os/user/tests/pty.c" "$root/os/user/tests/console-job.c" "$root/os/user/tests/aio.c" "$root/os/user/tests/fmtmsg.c" "$root/os/user/tests/monetary.c" "$root/os/user/tests/ndbm.c" "$root/os/user/tests/utmpx.c" "$root/os/user/tests/wordexp.c" "$root/os/user/tests/memory-lock.c" "$root/os/user/tests/host-identity.c" "$root/os/user/tests/catgets.c" "$root/os/user/tests/syslog.c" "$root/os/user/tests/getentropy.c" "$root/os/user/tests/devctl.c" "$root/os/user/tests/sysconf-options.c" "$root/os/user/tests/protocol-db.c" "$root/os/user/tests/nameinfo.c" "$root/os/user/tests/addrinfo.c" "$root/os/user/tests/uchar.c" "$root/os/user/tests/math-round.c" "$root/os/user/tests/fenv.c" "$root/os/user/tests/math-bessel.c" "$root/os/user/tests/math-complex.c" "$root/os/user/tests/math-tgmath.c" "$root/os/user/tests/random.c" "$root/os/user/tests/legacy-crypt.c" "$root/os/user/tests/float-limits.c" "$root/os/user/tests/atomic.c" "$root"/os/user/tests/pthread-*.c "$root/os/user/tests/network-order.c" "$root/os/user/tests/socket-rights.c"; do
    name=${source##*/}
    name=${name%.c}
    # These ILP32 probes use Clang only for C to IR. llc emits DCPU-32 code.
    frontend=armv7-unknown-none-eabi
    # wasm32 emits byval arguments for datum and sigval, matching the DCPU-32 C ABI.
    case "$name" in ndbm|aio|pthread-mq-notify|pthread-timer-thread) frontend=wasm32-unknown-unknown ;; esac
    # i386 Clang emits constrained operations for FENV_ACCESS. Code generation remains DCPU-32.
    if [ "$name" = fenv ]; then frontend=i386-unknown-none; fi
    "${CLANG:-$bindir/clang}" -target "$frontend" -ffreestanding -fno-builtin \
        -nostdinc -I"$root/os/user/include" -std=c17 -Wall -Werror -O1 -S -emit-llvm \
        "$source" -o "$tmp/frontend.ll"
    sed -E 's/^target datalayout = .*/target datalayout = "e-m:e-p:32:32-i64:64-n32-S128"/; s/ "target-(cpu|features)"="[^"]*"//g' \
        "$tmp/frontend.ll" > "$tmp/c-probe.ll"
    LD_PRELOAD="$plugin" "$bindir/llc" -march=dcpu32 -mtriple="$target" -filetype=obj \
        "$tmp/c-probe.ll" -o "$tmp/c-probe.o"
    "$sysroot/lib/rustlib/$host/bin/dcpu32-ld" --gc-sections -o "$tmp/c-probe" \
        "$tmp/c-probe.o" "$bins/examples/libdcpu32c.a"
    for server in posix-server posix-server-9p; do
        echo "$name ($server)"
        set --
        if [ "$server" = posix-server-9p ]; then set -- --archive "$bins/archive-server"; fi
        "$out/release/os-image" "$bins/microkernel" "$tmp/c-probe" "$bins/$server" "$tmp/image.bin" "$@"
        if [ "$name" = host-identity ]; then
            "$emulator" run "$tmp/image.bin" 50000000 --ram-mib 32 < /dev/null > "$tmp/out" 2> "$tmp/status"
            printf 'host-identity default ok\nconsole: stopped\n' | cmp - "$tmp/out"
            grep -q 'Halted ' "$tmp/status"
            "$emulator" run "$tmp/image.bin" 50000000 --ram-mib 32 --disk-ro "$tmp/untrusted-hostid.ustar" \
                < /dev/null > "$tmp/out" 2> "$tmp/status"
            printf 'host-identity untrusted ok\nconsole: stopped\n' | cmp - "$tmp/out"
            grep -q 'Halted ' "$tmp/status"
        fi
        set --
        if [ "$name" = host-identity ]; then set -- --disk-ro "$tmp/hostid.ustar"; fi
        if [ "$name" = collation ]; then set -- --disk-ro "$tmp/collation.ustar"; fi
        steps=50000000
        if [ "$name" = wordexp ]; then
            set -- --disk-ro "$tmp/wordexp.ustar"
            steps=500000000
        fi
        case "$name" in
            pthread-cancel-system|pthread-cancel-pclose|pthread-cancel-wordexp) set -- --disk-ro "$tmp/wordexp.ustar" ;;
        esac
        if [ "$name" = protocol-db ] || [ "$name" = nameinfo ] || [ "$name" = addrinfo ] || [ "$name" = catgets ]; then set -- --disk-ro "$tmp/protocols.ustar"; fi
        case "$name" in
            aio|epoll|pthread-cancel|pthread-cpu-clock|pthread-scheduling|pthread-timer-thread|pty|sysconf-options) set -- --console ;;
            pthread-calendar|pthread-iconv)
                # Exercise shared libc state under preemption as well as voluntary yields.
                awk 'BEGIN { for (step = 1900000; step < 18000000; step += 997) print step, "tick", 10000 }' > "$tmp/pthread-preemption.events"
                set -- --events "$tmp/pthread-preemption.events"
                steps=80000000 ;;
            pthread-cancel-terminal|pthread-cancel-console-read|pthread-terminal-attrs|console-job)
                # Inject input at the point where the guest has blocked in read.
                "$emulator" run "$tmp/image.bin" "$steps" --ram-mib 32 --rtc-us 0 \
                    < /dev/null > "$tmp/out" 2> "$tmp/status" || true
                waiting=$(sed -n 's/^Waiting steps=\([0-9]*\) .*/\1/p' "$tmp/status")
                test -n "$waiting"
                printf '%s rx 65\n%s rx 10\n' "$waiting" "$waiting" > "$tmp/terminal.events"
                if [ "$name" = pthread-terminal-attrs ] || [ "$name" = console-job ]; then
                    printf '%s rx 66\n%s rx 10\n' "$waiting" "$waiting" >> "$tmp/terminal.events"
                fi
                set -- --rtc-us 0 --events "$tmp/terminal.events"
                ;;
        esac
        "$emulator" run "$tmp/image.bin" "$steps" --ram-mib 32 "$@" < /dev/null > "$tmp/out" 2> "$tmp/status"
        if [ "$name" = fmtmsg ]; then
            printf 'DCPU:probe: ERROR: disk read\nTO FIX: retry DCPU:probe:1\nINFO: console only\nfmtmsg ok\nconsole: stopped\n' | cmp - "$tmp/out"
        elif [ "$name" = syslog ]; then
            sed -E 's/>[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}Z /> UTC /' "$tmp/out" > "$tmp/log"
            printf '%s\n' '<155> UTC probe[1]: 19 details Permission denied %m' '<140> UTC probe[1]: worker\x0aesc\x1b' '<11> UTC guest: default tag' 'syslog ok' 'console: stopped' | cmp - "$tmp/log"
        elif [ "$name" = pthread-cancel-terminal ] || [ "$name" = pthread-cancel-console-read ]; then
            printf 'A\n%s ok\nconsole: stopped\n' "${name#pthread-}" | cmp - "$tmp/out"
        elif [ "$name" = console-job ]; then
            printf 'A\nB\njob wrote\njob wrote\nconsole-job ok\nconsole: stopped\n' | cmp - "$tmp/out"
        elif [ "$name" = pthread-terminal-attrs ]; then
            printf 'A\nterminal-attrs ok\nconsole: stopped\n' | cmp - "$tmp/out"
        elif [ "$name" = pthread-cancel-console-write ]; then
            printf 'worker output\n%s ok\nconsole: stopped\n' "${name#pthread-}" | cmp - "$tmp/out"
        elif [ "$name" = pthread-terminal-controls ]; then
            printf 'held\n%s ok\nconsole: stopped\n' "${name#pthread-}" | cmp - "$tmp/out"
        elif [ "$name" = pthread-capacity ]; then
            printf 'pthread-capacity: 64 threads ok\nconsole: stopped\n' | cmp - "$tmp/out"
        else
            printf '%s ok\nconsole: stopped\n' "${name#pthread-}" | cmp - "$tmp/out"
        fi
        grep -q 'Halted ' "$tmp/status"
    done
done
LD_PRELOAD="$plugin" "$bindir/llvm-mc" -arch=dcpu32 -triple="$target" -filetype=obj \
    "$root/os/user/tests/abi.s" -o "$tmp/start.o"
"$sysroot/lib/rustlib/$host/bin/dcpu32-ld" --gc-sections -o "$tmp/probe" \
    "$tmp/start.o" "$out/$target/release/examples/libdcpu32c.a"
"$out/release/os-image" "$out/$target/release/microkernel" "$tmp/probe" \
    "$out/$target/release/posix-server" "$tmp/image.bin"
printf '0 rx 255\n' > "$tmp/events"
printf 'ABCDEFGH12345678Z' > "$tmp/data"
mkdir "$tmp/sub"
tar --format=ustar -C "$tmp" -cf "$tmp/volume.ustar" data sub
"$emulator" run "$tmp/image.bin" 5000000 --ram-mib 32 --events "$tmp/events" \
    --disk-ro "$tmp/volume.ustar" > "$tmp/out" 2> "$tmp/status"
printf 'C ABI ok\nconsole: stopped\n' | cmp - "$tmp/out"
grep -q 'Halted ' "$tmp/status"

LD_PRELOAD="$plugin" "$bindir/llvm-mc" -arch=dcpu32 -triple="$target" -filetype=obj \
    "$root/os/user/tests/jump.s" -o "$tmp/jump.o"
"$sysroot/lib/rustlib/$host/bin/dcpu32-ld" --gc-sections -o "$tmp/jump" \
    "$tmp/jump.o" "$out/$target/release/examples/libdcpu32c.a"
LD_PRELOAD="$plugin" "$bindir/llvm-mc" -arch=dcpu32 -triple="$target" -filetype=obj \
    "$root/os/user/tests/getopt.s" -o "$tmp/getopt.o"
"$sysroot/lib/rustlib/$host/bin/dcpu32-ld" --gc-sections -o "$tmp/getopt" \
    "$tmp/getopt.o" "$out/$target/release/examples/libdcpu32c.a"
LD_PRELOAD="$plugin" "$bindir/llvm-mc" -arch=dcpu32 -triple="$target" -filetype=obj \
    "$root/os/user/tests/regex.s" -o "$tmp/regex.o"
"$sysroot/lib/rustlib/$host/bin/dcpu32-ld" --gc-sections -o "$tmp/regex" \
    "$tmp/regex.o" "$out/$target/release/examples/libdcpu32c.a"
LD_PRELOAD="$plugin" "$bindir/llvm-mc" -arch=dcpu32 -triple="$target" -filetype=obj \
    "$root/os/user/tests/array.s" -o "$tmp/array.o"
"$sysroot/lib/rustlib/$host/bin/dcpu32-ld" --gc-sections -o "$tmp/array" \
    "$tmp/array.o" "$out/$target/release/examples/libdcpu32c.a"
LD_PRELOAD="$plugin" "$bindir/llvm-mc" -arch=dcpu32 -triple="$target" -filetype=obj \
    "$root/os/user/tests/tree-search.s" -o "$tmp/tree-search.o"
"$sysroot/lib/rustlib/$host/bin/dcpu32-ld" --gc-sections -o "$tmp/tree-search" \
    "$tmp/tree-search.o" "$out/$target/release/examples/libdcpu32c.a"
LD_PRELOAD="$plugin" "$bindir/llvm-mc" -arch=dcpu32 -triple="$target" -filetype=obj \
    "$root/os/user/tests/glob.s" -o "$tmp/glob.o"
"$sysroot/lib/rustlib/$host/bin/dcpu32-ld" --gc-sections -o "$tmp/glob" \
    "$tmp/glob.o" "$out/$target/release/examples/libdcpu32c.a"
LD_PRELOAD="$plugin" "$bindir/llvm-mc" -arch=dcpu32 -triple="$target" -filetype=obj \
    "$root/os/user/tests/passwd.s" -o "$tmp/passwd.o"
"$sysroot/lib/rustlib/$host/bin/dcpu32-ld" --gc-sections -o "$tmp/passwd" \
    "$tmp/passwd.o" "$out/$target/release/examples/libdcpu32c.a"
LD_PRELOAD="$plugin" "$bindir/llvm-mc" -arch=dcpu32 -triple="$target" -filetype=obj \
    "$root/os/user/tests/group.s" -o "$tmp/group.o"
"$sysroot/lib/rustlib/$host/bin/dcpu32-ld" --gc-sections -o "$tmp/group" \
    "$tmp/group.o" "$out/$target/release/examples/libdcpu32c.a"

LD_PRELOAD="$plugin" "$bindir/llvm-mc" -arch=dcpu32 -triple="$target" -filetype=obj \
    "$root/os/user/tests/crt-main.s" -o "$tmp/main.o"
mkdir "$tmp/bin"
"$sysroot/lib/rustlib/$host/bin/dcpu32-ld" --gc-sections -o "$tmp/bin/crt-test" \
    "$tmp/main.o" "$out/$target/release/examples/libdcpu32crt.rlib" \
    "$out/$target/release/examples/libdcpu32c.a"
chmod 755 "$tmp/bin/crt-test"
# stdio-probe executes a shell and external commands through popen/system.
bins="$out/$target/release"
for utility in sh echo cat; do
    install -m 755 "$bins/$utility" "$tmp/bin/$utility"
done
mkdir "$tmp/catalog"
index=23
while [ "$index" -ge 0 ]; do
    name=$(printf 'item-%02d' "$index")
    touch "$tmp/catalog/$name"
    index=$((index - 1))
done
ln -s /tmp/stream/new "$tmp/catalog-link"
tar --format=ustar -C "$tmp" -cf "$tmp/crt.ustar" bin catalog catalog-link
mkdir "$tmp/etc"
{
    printf 'wide:x:2000:10:'
    printf '%0600d' 0
    printf ':/home/wide:/bin/sh\nbad:x:err:10:::/bin/sh\nalice:x:1000:10:Alice:/home/alice:/bin/sh'
} > "$tmp/etc/passwd"
{
    printf 'wide:x:42:'
    printf '%0600d' 0
    printf '\nbad:x:err:\nstaff:x:18:,alice,,bob,\nempty::21:'
} > "$tmp/etc/group"
chmod 600 "$tmp/etc/passwd" "$tmp/etc/group"
tar --format=ustar --owner=0 --group=0 -C "$tmp" -cf "$tmp/accounts.ustar" etc
for server in posix-server posix-server-9p; do
    set --
    if [ "$server" = posix-server-9p ]; then
        set -- --archive "$bins/archive-server"
    fi
    "$out/release/os-image" "$bins/microkernel" "$tmp/glob" "$bins/$server" "$tmp/glob.bin" "$@"
    "$emulator" run "$tmp/glob.bin" 5000000 --ram-mib 32 \
        --disk-ro "$tmp/crt.ustar" > "$tmp/out" 2> "$tmp/status"
    printf 'glob ok\nconsole: stopped\n' | cmp - "$tmp/out"
    grep -q 'Halted ' "$tmp/status"
    for database in passwd group; do
        "$out/release/os-image" "$bins/microkernel" "$tmp/$database" "$bins/$server" "$tmp/$database.bin" "$@"
        "$emulator" run "$tmp/$database.bin" 30000000 --ram-mib 32 \
            --disk-ro "$tmp/accounts.ustar" > "$tmp/out" 2> "$tmp/status"
        printf '%s ok\nconsole: stopped\n' "$database" | cmp - "$tmp/out"
        grep -q 'Halted ' "$tmp/status"
    done
done
for server in posix-server posix-server-9p; do
    set --
    if [ "$server" = posix-server-9p ]; then
        set -- --archive "$bins/archive-server"
    fi
    "$out/release/os-image" "$bins/microkernel" "$tmp/jump" "$bins/$server" "$tmp/jump.bin" "$@"
    "$emulator" run "$tmp/jump.bin" 3000000 --ram-mib 32 > "$tmp/out" 2> "$tmp/status"
    printf 'jump ok\nconsole: stopped\n' | cmp - "$tmp/out"
    grep -q 'Halted ' "$tmp/status"
    "$out/release/os-image" "$bins/microkernel" "$tmp/array" "$bins/$server" "$tmp/array.bin" "$@"
    "$emulator" run "$tmp/array.bin" 3000000 --ram-mib 32 > "$tmp/out" 2> "$tmp/status"
    printf 'array ok\nconsole: stopped\n' | cmp - "$tmp/out"
    grep -q 'Halted ' "$tmp/status"
    "$out/release/os-image" "$bins/microkernel" "$tmp/tree-search" "$bins/$server" "$tmp/tree-search.bin" "$@"
    "$emulator" run "$tmp/tree-search.bin" 3000000 --ram-mib 32 > "$tmp/out" 2> "$tmp/status"
    printf 'tree search ok\nconsole: stopped\n' | cmp - "$tmp/out"
    grep -q 'Halted ' "$tmp/status"
    "$out/release/os-image" "$bins/microkernel" "$tmp/getopt" "$bins/$server" "$tmp/getopt.bin" "$@"
    "$emulator" run "$tmp/getopt.bin" 3000000 --ram-mib 32 > "$tmp/out" 2> "$tmp/status"
    printf 'getopt-probe: x: illegal option\ngetopt-probe: b: option requires an argument\ngetopt ok\nconsole: stopped\n' |
        cmp - "$tmp/out"
    grep -q 'Halted ' "$tmp/status"
    "$out/release/os-image" "$bins/microkernel" "$tmp/regex" "$bins/$server" "$tmp/regex.bin" "$@"
    "$emulator" run "$tmp/regex.bin" 3000000 --ram-mib 32 > "$tmp/out" 2> "$tmp/status"
    printf 'regex ABI ok\nconsole: stopped\n' | cmp - "$tmp/out"
    grep -q 'Halted ' "$tmp/status"
    "$out/release/os-image" "$bins/microkernel" "$tmp/bin/crt-test" "$bins/$server" \
        "$tmp/crt.bin" "$@"
    "$emulator" run "$tmp/crt.bin" 18000000 --ram-mib 32 \
        --disk-ro "$tmp/crt.ustar" > "$tmp/out" 2> "$tmp/status"
    printf 'callbacks ok\ncrt ok\nconsole: stopped\n' | cmp - "$tmp/out"
    grep -q 'Halted ' "$tmp/status"
    "$out/release/os-image" "$bins/microkernel" "$bins/stdio-probe" "$bins/$server" \
        "$tmp/stdio.bin" "$@"
    "$emulator" run "$tmp/stdio.bin" 250000000 --ram-mib 32 \
        --disk-ro "$tmp/crt.ustar" > "$tmp/out" 2> "$tmp/status"
    printf 'stdio ok\nconsole: stopped\n' | cmp - "$tmp/out"
    grep -q 'Halted ' "$tmp/status"
    "$out/release/os-image" "$bins/microkernel" "$bins/heap-probe" "$bins/$server" \
        "$tmp/heap.bin" "$@"
    "$emulator" run "$tmp/heap.bin" 20000000 --ram-mib 32 \
        --disk-ro "$tmp/crt.ustar" > "$tmp/out" 2> "$tmp/status"
    printf 'heap ok\nconsole: stopped\n' | cmp - "$tmp/out"
    grep -q 'Halted ' "$tmp/status"
    "$out/release/os-image" "$bins/microkernel" "$bins/directory-probe" "$bins/$server" \
        "$tmp/directory.bin" "$@"
    # The directory probe walks a deep tree through 9P and checks readlink.
    "$emulator" run "$tmp/directory.bin" 70000000 --ram-mib 32 \
        --disk-ro "$tmp/crt.ustar" > "$tmp/out" 2> "$tmp/status"
    printf 'directory ok\nconsole: stopped\n' | cmp - "$tmp/out"
    grep -q 'Halted ' "$tmp/status"
done

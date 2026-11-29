#ifndef _DCPU32_LIMITS_H
#define _DCPU32_LIMITS_H

#define CHAR_BIT __CHAR_BIT__
#define SCHAR_MAX __SCHAR_MAX__
#define SCHAR_MIN (-SCHAR_MAX - 1)
#define UCHAR_MAX (SCHAR_MAX * 2 + 1)
#ifdef __CHAR_UNSIGNED__
#define CHAR_MAX UCHAR_MAX
#define CHAR_MIN 0
#else
#define CHAR_MAX SCHAR_MAX
#define CHAR_MIN SCHAR_MIN
#endif

#define SHRT_MAX __SHRT_MAX__
#define SHRT_MIN (-SHRT_MAX - 1)
#define USHRT_MAX (SHRT_MAX * 2 + 1)
#define INT_MAX __INT_MAX__
#define INT_MIN (-INT_MAX - 1)
#define UINT_MAX (INT_MAX * 2U + 1U)
#define LONG_MAX __LONG_MAX__
#define LONG_MIN (-LONG_MAX - 1L)
#define ULONG_MAX (LONG_MAX * 2UL + 1UL)
#define LLONG_MAX __LONG_LONG_MAX__
#define LLONG_MIN (-LLONG_MAX - 1LL)
#define ULLONG_MAX (LLONG_MAX * 2ULL + 1ULL)
#define MB_LEN_MAX 1

#define _POSIX_ARG_MAX 4096
#define _POSIX_CHILD_MAX 25
#define CHILD_MAX 25
#define ARG_MAX 5128
#define _POSIX_PATH_MAX 256
#define _POSIX_RTSIG_MAX 8
#define NZERO 20
#define _POSIX_SIGQUEUE_MAX 32
#define RTSIG_MAX 8
#define SIGQUEUE_MAX 32
#define _POSIX_TIMER_MAX 32
#define TIMER_MAX 32
#define _POSIX_DELAYTIMER_MAX 32
#define DELAYTIMER_MAX INT_MAX
#define _XOPEN_PATH_MAX 1024
#define PATH_MAX 1024
#define SSIZE_MAX __PTRDIFF_MAX__

#endif

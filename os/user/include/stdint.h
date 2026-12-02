#ifndef _DCPU32_STDINT_H
#define _DCPU32_STDINT_H

/* Integer types for the guest ILP32 ABI. */
typedef signed char int8_t;
typedef unsigned char uint8_t;
typedef short int16_t;
typedef unsigned short uint16_t;
typedef int int32_t;
typedef unsigned int uint32_t;
typedef long long int64_t;
typedef unsigned long long uint64_t;

typedef int8_t int_least8_t;
typedef uint8_t uint_least8_t;
typedef int16_t int_least16_t;
typedef uint16_t uint_least16_t;
typedef int32_t int_least32_t;
typedef uint32_t uint_least32_t;
typedef int64_t int_least64_t;
typedef uint64_t uint_least64_t;

typedef int32_t int_fast8_t;
typedef uint32_t uint_fast8_t;
typedef int32_t int_fast16_t;
typedef uint32_t uint_fast16_t;
typedef int32_t int_fast32_t;
typedef uint32_t uint_fast32_t;
typedef int64_t int_fast64_t;
typedef uint64_t uint_fast64_t;

typedef int32_t intptr_t;
typedef uint32_t uintptr_t;
typedef int64_t intmax_t;
typedef uint64_t uintmax_t;

#define INT8_MAX 127
#define INT8_MIN (-INT8_MAX - 1)
#define UINT8_MAX 255
#define INT16_MAX 32767
#define INT16_MIN (-INT16_MAX - 1)
#define UINT16_MAX 65535
#define INT32_MAX 2147483647
#define INT32_MIN (-INT32_MAX - 1)
#define UINT32_MAX 4294967295U
#define INT64_MAX 9223372036854775807LL
#define INT64_MIN (-INT64_MAX - 1LL)
#define UINT64_MAX 18446744073709551615ULL

#define INTLEAST8_MIN INT8_MIN
#define INTLEAST8_MAX INT8_MAX
#define UINTLEAST8_MAX UINT8_MAX
#define INTLEAST16_MIN INT16_MIN
#define INTLEAST16_MAX INT16_MAX
#define UINTLEAST16_MAX UINT16_MAX
#define INTLEAST32_MIN INT32_MIN
#define INTLEAST32_MAX INT32_MAX
#define UINTLEAST32_MAX UINT32_MAX
#define INTLEAST64_MIN INT64_MIN
#define INTLEAST64_MAX INT64_MAX
#define UINTLEAST64_MAX UINT64_MAX

#define INTFAST8_MIN INT32_MIN
#define INTFAST8_MAX INT32_MAX
#define UINTFAST8_MAX UINT32_MAX
#define INTFAST16_MIN INT32_MIN
#define INTFAST16_MAX INT32_MAX
#define UINTFAST16_MAX UINT32_MAX
#define INTFAST32_MIN INT32_MIN
#define INTFAST32_MAX INT32_MAX
#define UINTFAST32_MAX UINT32_MAX
#define INTFAST64_MIN INT64_MIN
#define INTFAST64_MAX INT64_MAX
#define UINTFAST64_MAX UINT64_MAX

#define INTPTR_MIN INT32_MIN
#define INTPTR_MAX INT32_MAX
#define UINTPTR_MAX UINT32_MAX

#define INTMAX_MIN INT64_MIN
#define INTMAX_MAX INT64_MAX
#define UINTMAX_MAX UINT64_MAX

#define PTRDIFF_MIN INT32_MIN
#define PTRDIFF_MAX INT32_MAX
#define SIG_ATOMIC_MIN INT32_MIN
#define SIG_ATOMIC_MAX INT32_MAX
#define SIZE_MAX UINT32_MAX
#ifndef WCHAR_MAX
#define WCHAR_MAX __WCHAR_MAX__
#endif
#ifndef WCHAR_MIN
#define WCHAR_MIN (-WCHAR_MAX - 1)
#endif
#define WINT_MIN 0U
#define WINT_MAX UINT32_MAX

#define INT8_C(value) value
#define UINT8_C(value) value
#define INT16_C(value) value
#define UINT16_C(value) value
#define INT32_C(value) value
#define UINT32_C(value) value ## U
#define INT64_C(value) value ## LL
#define UINT64_C(value) value ## ULL
#define INTMAX_C(value) INT64_C(value)
#define UINTMAX_C(value) UINT64_C(value)

#endif

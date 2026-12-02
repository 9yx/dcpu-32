#ifndef _DCPU32_STDDEF_H
#define _DCPU32_STDDEF_H

typedef __SIZE_TYPE__ size_t;
typedef __PTRDIFF_TYPE__ ptrdiff_t;
#ifndef __cplusplus
typedef __WCHAR_TYPE__ wchar_t;
#endif

/* The greatest fundamental alignment in the DCPU-32 ABI is eight bytes. */
typedef struct __attribute__((__aligned__(8))) {
    unsigned char __storage;
} max_align_t;

#ifndef NULL
#ifdef __cplusplus
#define NULL 0
#else
#define NULL ((void *)0)
#endif
#endif

#define offsetof(type, member) __builtin_offsetof(type, member)

#endif

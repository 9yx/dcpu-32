#ifndef _DCPU32_WCHAR_H
#define _DCPU32_WCHAR_H

#include <sys/types.h>
#include <wctype.h>

#ifndef NULL
#ifdef __cplusplus
#define NULL 0
#else
#define NULL ((void *)0)
#endif
#endif

#ifndef __cplusplus
typedef __WCHAR_TYPE__ wchar_t;
#endif
typedef struct { unsigned int __reserved; } mbstate_t;

#define WCHAR_MIN (-WCHAR_MAX - 1)
#define WCHAR_MAX __WCHAR_MAX__

#ifdef __cplusplus
extern "C" {
#endif

wint_t btowc(int byte);
int wctob(wint_t wc);
int mbsinit(const mbstate_t *state);
size_t mbrlen(const char *s, size_t n, mbstate_t *state);
size_t mbrtowc(wchar_t *out, const char *s, size_t n, mbstate_t *state);
size_t wcrtomb(char *out, wchar_t wc, mbstate_t *state);
size_t mbsrtowcs(wchar_t *out, const char **src, size_t len, mbstate_t *state);
size_t mbsnrtowcs(wchar_t *out, const char **src, size_t nmc, size_t len, mbstate_t *state);
size_t wcsrtombs(char *out, const wchar_t **src, size_t len, mbstate_t *state);
size_t wcsnrtombs(char *out, const wchar_t **src, size_t nwc, size_t len, mbstate_t *state);

#ifdef __cplusplus
}
#endif
#endif

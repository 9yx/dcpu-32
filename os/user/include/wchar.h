#ifndef _DCPU32_WCHAR_H
#define _DCPU32_WCHAR_H

#include <stdio.h>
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

#ifndef WCHAR_MAX
#define WCHAR_MAX __WCHAR_MAX__
#endif
#ifndef WCHAR_MIN
#define WCHAR_MIN (-WCHAR_MAX - 1)
#endif

#ifdef __cplusplus
extern "C" {
#endif

FILE *open_wmemstream(wchar_t **buffer, size_t *length);
int fwide(FILE *stream, int mode);
int fwprintf(FILE *stream, const wchar_t *format, ...);
int wprintf(const wchar_t *format, ...);
int wscanf(const wchar_t *format, ...);
int fwscanf(FILE *stream, const wchar_t *format, ...);
int swscanf(const wchar_t *input, const wchar_t *format, ...);
int vwscanf(const wchar_t *format, va_list args);
int vfwscanf(FILE *stream, const wchar_t *format, va_list args);
int vswscanf(const wchar_t *input, const wchar_t *format, va_list args);
int swprintf(wchar_t *out, size_t capacity, const wchar_t *format, ...);
int vfwprintf(FILE *stream, const wchar_t *format, va_list args);
int vwprintf(const wchar_t *format, va_list args);
int vswprintf(wchar_t *out, size_t capacity, const wchar_t *format, va_list args);
struct tm;
size_t wcsftime(wchar_t *out, size_t capacity, const wchar_t *format, const struct tm *time);
wint_t fgetwc(FILE *stream);
wint_t getwc(FILE *stream);
wint_t getwchar(void);
wchar_t *fgetws(wchar_t *out, int size, FILE *stream);
wint_t fputwc(wchar_t wc, FILE *stream);
wint_t putwc(wchar_t wc, FILE *stream);
wint_t putwchar(wchar_t wc);
int fputws(const wchar_t *s, FILE *stream);
wint_t ungetwc(wint_t wc, FILE *stream);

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

wchar_t *wcpcpy(wchar_t *dst, const wchar_t *src);
wchar_t *wcpncpy(wchar_t *dst, const wchar_t *src, size_t count);
int wcscasecmp(const wchar_t *left, const wchar_t *right);
int wcscasecmp_l(const wchar_t *left, const wchar_t *right, locale_t locale);
wchar_t *wcscat(wchar_t *dst, const wchar_t *src);
wchar_t *wcschr(const wchar_t *s, wchar_t wc);
int wcscmp(const wchar_t *left, const wchar_t *right);
int wcscoll(const wchar_t *left, const wchar_t *right);
int wcscoll_l(const wchar_t *left, const wchar_t *right, locale_t locale);
wchar_t *wcscpy(wchar_t *dst, const wchar_t *src);
size_t wcscspn(const wchar_t *s, const wchar_t *reject);
wchar_t *wcsdup(const wchar_t *s);
size_t wcslcat(wchar_t *dst, const wchar_t *src, size_t capacity);
size_t wcslcpy(wchar_t *dst, const wchar_t *src, size_t capacity);
size_t wcslen(const wchar_t *s);
int wcsncasecmp(const wchar_t *left, const wchar_t *right, size_t count);
int wcsncasecmp_l(const wchar_t *left, const wchar_t *right, size_t count, locale_t locale);
wchar_t *wcsncat(wchar_t *dst, const wchar_t *src, size_t count);
int wcsncmp(const wchar_t *left, const wchar_t *right, size_t count);
wchar_t *wcsncpy(wchar_t *dst, const wchar_t *src, size_t count);
size_t wcsnlen(const wchar_t *s, size_t count);
wchar_t *wcspbrk(const wchar_t *s, const wchar_t *accept);
wchar_t *wcsrchr(const wchar_t *s, wchar_t wc);
size_t wcsspn(const wchar_t *s, const wchar_t *accept);
wchar_t *wcsstr(const wchar_t *s, const wchar_t *needle);
float wcstof(const wchar_t *input, wchar_t **end);
double wcstod(const wchar_t *input, wchar_t **end);
long double wcstold(const wchar_t *input, wchar_t **end);
long wcstol(const wchar_t *input, wchar_t **end, int base);
long long wcstoll(const wchar_t *input, wchar_t **end, int base);
unsigned long wcstoul(const wchar_t *input, wchar_t **end, int base);
unsigned long long wcstoull(const wchar_t *input, wchar_t **end, int base);
wchar_t *wcstok(wchar_t *s, const wchar_t *delimiters, wchar_t **saved);
int wcswidth(const wchar_t *s, size_t count);
size_t wcsxfrm(wchar_t *dst, const wchar_t *src, size_t count);
size_t wcsxfrm_l(wchar_t *dst, const wchar_t *src, size_t count, locale_t locale);
int wcwidth(wchar_t wc);
wchar_t *wmemchr(const wchar_t *s, wchar_t wc, size_t count);
int wmemcmp(const wchar_t *left, const wchar_t *right, size_t count);
wchar_t *wmemcpy(wchar_t *dst, const wchar_t *src, size_t count);
wchar_t *wmemmove(wchar_t *dst, const wchar_t *src, size_t count);
wchar_t *wmemset(wchar_t *dst, wchar_t wc, size_t count);

#ifdef __cplusplus
}
#endif
#endif

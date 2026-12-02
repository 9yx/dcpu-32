#ifndef _DCPU32_STRING_H
#define _DCPU32_STRING_H

#include <sys/types.h>
#include <locale.h>

#ifndef NULL
#ifdef __cplusplus
#define NULL 0
#else
#define NULL ((void *)0)
#endif
#endif

#ifdef __cplusplus
extern "C" {
#endif

void *memccpy(void *dst, const void *src, int byte, size_t count);
void *memchr(const void *src, int byte, size_t count);
int memcmp(const void *left, const void *right, size_t count);
void *memcpy(void *dst, const void *src, size_t count);
void *memmem(const void *haystack, size_t size, const void *needle, size_t needle_size);
void *memmove(void *dst, const void *src, size_t count);
void *memset(void *dst, int byte, size_t count);

char *stpcpy(char *dst, const char *src);
char *stpncpy(char *dst, const char *src, size_t count);
char *strcat(char *dst, const char *src);
char *strchr(const char *string, int byte);
int strcmp(const char *left, const char *right);
int strcoll(const char *left, const char *right);
int strcoll_l(const char *left, const char *right, locale_t locale);
char *strcpy(char *dst, const char *src);
size_t strcspn(const char *string, const char *reject);
char *strdup(const char *src);
char *strerror(int error);
char *strerror_l(int error, locale_t locale);
int strerror_r(int error, char *buffer, size_t capacity);
size_t strlcat(char *dst, const char *src, size_t capacity);
size_t strlcpy(char *dst, const char *src, size_t capacity);
size_t strlen(const char *string);
char *strncat(char *dst, const char *src, size_t count);
int strncmp(const char *left, const char *right, size_t count);
char *strncpy(char *dst, const char *src, size_t count);
char *strndup(const char *src, size_t count);
size_t strnlen(const char *string, size_t count);
char *strpbrk(const char *string, const char *accept);
char *strrchr(const char *string, int byte);
char *strsignal(int signal);
size_t strspn(const char *string, const char *accept);
char *strstr(const char *haystack, const char *needle);
char *strtok(char *string, const char *delimiters);
char *strtok_r(char *string, const char *delimiters, char **save);
size_t strxfrm(char *dst, const char *src, size_t capacity);
size_t strxfrm_l(char *dst, const char *src, size_t capacity, locale_t locale);

#ifdef __cplusplus
}
#endif
#endif

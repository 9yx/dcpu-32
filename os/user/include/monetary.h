#ifndef _DCPU32_MONETARY_H
#define _DCPU32_MONETARY_H

#include <locale.h>
#include <stddef.h>
#include <sys/types.h>

#ifdef __cplusplus
extern "C" {
#endif

ssize_t strfmon(char *output, size_t size, const char *format, ...);
ssize_t strfmon_l(char *output, size_t size, locale_t locale, const char *format, ...);

#ifdef __cplusplus
}
#endif

#endif

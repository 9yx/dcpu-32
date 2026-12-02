#ifndef _DCPU32_UCHAR_H
#define _DCPU32_UCHAR_H

#include <stddef.h>
#include <stdint.h>
#include <sys/mbstate.h>

#ifdef __cplusplus
extern "C" {
#else
typedef uint_least16_t char16_t;
typedef uint_least32_t char32_t;
#endif

size_t mbrtoc16(char16_t *out, const char *s, size_t n, mbstate_t *state);
size_t mbrtoc32(char32_t *out, const char *s, size_t n, mbstate_t *state);
size_t c16rtomb(char *out, char16_t unit, mbstate_t *state);
size_t c32rtomb(char *out, char32_t unit, mbstate_t *state);

#ifdef __cplusplus
}
#endif
#endif

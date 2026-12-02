#ifndef _DCPU32_SEARCH_H
#define _DCPU32_SEARCH_H

#include <stddef.h>

#ifdef __cplusplus
extern "C" {
#endif

void *lfind(const void *key, const void *base, size_t *count, size_t width,
            int (*compare)(const void *, const void *));
void *lsearch(const void *key, void *base, size_t *count, size_t width,
              int (*compare)(const void *, const void *));
void insque(void *element, void *predecessor);
void remque(void *element);

#ifdef __cplusplus
}
#endif

#endif

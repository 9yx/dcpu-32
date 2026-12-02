#ifndef _DCPU32_SEARCH_H
#define _DCPU32_SEARCH_H

#include <stddef.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct entry {
    char *key;
    void *data;
} ENTRY;

typedef enum { FIND, ENTER } ACTION;

int hcreate(size_t count);
void hdestroy(void);
ENTRY *hsearch(ENTRY item, ACTION action);

void *lfind(const void *key, const void *base, size_t *count, size_t width,
            int (*compare)(const void *, const void *));
void *lsearch(const void *key, void *base, size_t *count, size_t width,
              int (*compare)(const void *, const void *));
void insque(void *element, void *predecessor);
void remque(void *element);

typedef void posix_tnode;
typedef enum { preorder, postorder, endorder, leaf } VISIT;

void *tdelete(const void *key, posix_tnode **root,
              int (*compare)(const void *, const void *));
posix_tnode *tfind(const void *key, posix_tnode *const *root,
                  int (*compare)(const void *, const void *));
posix_tnode *tsearch(const void *key, posix_tnode **root,
                    int (*compare)(const void *, const void *));
void twalk(const posix_tnode *root, void (*visit)(const posix_tnode *, VISIT, int));

#ifdef __cplusplus
}
#endif

#endif

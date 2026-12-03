#ifndef _DCPU32_NL_TYPES_H
#define _DCPU32_NL_TYPES_H

typedef void *nl_catd;
typedef int nl_item;

#define NL_SETD 1
#define NL_CAT_LOCALE 1

#ifdef __cplusplus
extern "C" {
#endif

nl_catd catopen(const char *name, int oflag);
char *catgets(nl_catd catd, int set_id, int msg_id, const char *fallback);
int catclose(nl_catd catd);

#ifdef __cplusplus
}
#endif

#endif

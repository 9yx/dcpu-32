#ifndef _DCPU32_NET_IF_H
#define _DCPU32_NET_IF_H

#define IF_NAMESIZE 16

struct if_nameindex {
    unsigned if_index;
    char *if_name;
};

#ifdef __cplusplus
extern "C" {
#endif

void if_freenameindex(struct if_nameindex *interfaces);
char *if_indextoname(unsigned index, char name[IF_NAMESIZE]);
struct if_nameindex *if_nameindex(void);
unsigned if_nametoindex(const char *name);

#ifdef __cplusplus
}
#endif

#endif

#ifndef _DCPU32_NETDB_H
#define _DCPU32_NETDB_H

struct protoent {
    char *p_name;
    char **p_aliases;
    int p_proto;
};

#ifdef __cplusplus
extern "C" {
#endif
struct protoent *getprotoent(void);
struct protoent *getprotobyname(const char *name);
struct protoent *getprotobynumber(int number);
void setprotoent(int stayopen);
void endprotoent(void);
#ifdef __cplusplus
}
#endif
#endif

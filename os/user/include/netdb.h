#ifndef _DCPU32_NETDB_H
#define _DCPU32_NETDB_H

struct protoent {
    char *p_name;
    char **p_aliases;
    int p_proto;
};

struct servent {
    char *s_name;
    char **s_aliases;
    int s_port;
    char *s_proto;
};

#ifdef __cplusplus
extern "C" {
#endif
struct servent *getservent(void);
struct servent *getservbyname(const char *name, const char *proto);
struct servent *getservbyport(int port, const char *proto);
void setservent(int stayopen);
void endservent(void);
struct protoent *getprotoent(void);
struct protoent *getprotobyname(const char *name);
struct protoent *getprotobynumber(int number);
void setprotoent(int stayopen);
void endprotoent(void);
#ifdef __cplusplus
}
#endif
#endif

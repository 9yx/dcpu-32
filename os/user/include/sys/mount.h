#ifndef _DCPU_SYS_MOUNT_H
#define _DCPU_SYS_MOUNT_H
#ifdef __cplusplus
extern "C" {
#endif
#define MS_BIND 4096UL
int mount(const char *, const char *, const char *, unsigned long, const void *);
int pivot_root(const char *, const char *);
#ifdef __cplusplus
}
#endif
#endif

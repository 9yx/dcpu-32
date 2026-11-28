#ifndef _DCPU32_STDIO_H
#define _DCPU32_STDIO_H

#ifdef __cplusplus
extern "C" {
#endif
int rename(const char *old_path, const char *new_path);
int renameat(int oldfd, const char *old_path, int newfd, const char *new_path);
#ifdef __cplusplus
}
#endif
#endif

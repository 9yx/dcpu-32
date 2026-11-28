#ifndef _DCPU32_ERRNO_H
#define _DCPU32_ERRNO_H

#ifdef __cplusplus
extern "C" {
#endif
int *__dcpu_errno_location(void);
#ifdef __cplusplus
}
#endif

#define errno (*__dcpu_errno_location())
#define EIO 5
#define EBADF 9
#define EFAULT 14
#define EINVAL 22
#define EMFILE 24
#define ENOSYS 38

#endif

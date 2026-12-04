#ifndef DCPU32_LINUX_FUTEX_H
#define DCPU32_LINUX_FUTEX_H
#include <stdint.h>
#include <time.h>

#define FUTEX_WAIT 0
#define FUTEX_WAKE 1
#define FUTEX_PRIVATE_FLAG 128
#define FUTEX_WAIT_PRIVATE (FUTEX_WAIT | FUTEX_PRIVATE_FLAG)
#define FUTEX_WAKE_PRIVATE (FUTEX_WAKE | FUTEX_PRIVATE_FLAG)

#ifdef __cplusplus
extern "C" {
#endif
int futex(uint32_t *address, int op, uint32_t value, const struct timespec *timeout,
          uint32_t *address2, uint32_t value3);
#ifdef __cplusplus
}
#endif
#endif

#ifndef _DCPU_LINUX_SECCOMP_H
#define _DCPU_LINUX_SECCOMP_H
#include <stdint.h>
#define SECCOMP_MODE_FILTER 2
#define SECCOMP_SET_MODE_FILTER 1
#define SECCOMP_GET_ACTION_AVAIL 2
#define SECCOMP_FILTER_FLAG_TSYNC 1
#define SECCOMP_RET_ALLOW 0x7fff0000U
#define SECCOMP_RET_ERRNO 0x00050000U
#define SECCOMP_RET_KILL_PROCESS 0x80000000U
#define SECCOMP_RET_DATA 0x0000ffffU
#define AUDIT_ARCH_DCPU32 0x40000000U
/* nr is the microkernel trap (EX); args are zero-extended A, B, C, X, Y, Z. */
struct seccomp_data {
    int nr;
    uint32_t arch;
    uint64_t instruction_pointer;
    uint64_t args[6];
};
#ifdef __cplusplus
extern "C" {
#endif
int seccomp(unsigned, unsigned, void *);
#ifdef __cplusplus
}
#endif
#endif

#ifndef _DCPU32_SYS_SHM_H
#define _DCPU32_SYS_SHM_H

#include <stdint.h>
#include <sys/ipc.h>

#define SHM_RDONLY 010000
#define SHM_RND 020000
#define SHMLBA 4096
#define SHM_FAILED ((void *)(intptr_t)-1)

typedef unsigned int shmatt_t;

struct shmid_ds {
    struct ipc_perm shm_perm;
    size_t shm_segsz;
    pid_t shm_lpid;
    pid_t shm_cpid;
    shmatt_t shm_nattch;
    unsigned int __reserved;
    time_t shm_atime;
    time_t shm_dtime;
    time_t shm_ctime;
};

#ifdef __cplusplus
extern "C" {
#endif
int shmget(key_t key, size_t size, int shmflg);
void *shmat(int shmid, const void *shmaddr, int shmflg);
int shmdt(const void *shmaddr);
int shmctl(int shmid, int cmd, struct shmid_ds *buf);
#ifdef __cplusplus
}
#endif

#endif

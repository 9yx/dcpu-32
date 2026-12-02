#ifndef _DCPU32_SYS_SEM_H
#define _DCPU32_SYS_SEM_H

#include <sys/ipc.h>

#define SEM_UNDO 010000
#define GETPID 11
#define GETVAL 12
#define GETALL 13
#define GETNCNT 14
#define GETZCNT 15
#define SETVAL 16
#define SETALL 17

struct sembuf {
    unsigned short sem_num;
    short sem_op;
    short sem_flg;
};

struct semid_ds {
    struct ipc_perm sem_perm;
    unsigned short sem_nsems;
    unsigned short __reserved;
    time_t sem_otime;
    time_t sem_ctime;
};

#ifdef __cplusplus
extern "C" {
#endif
int semget(key_t key, int nsems, int semflg);
int semop(int semid, struct sembuf *sops, size_t nsops);
int semctl(int semid, int semnum, int cmd, ...);
#ifdef __cplusplus
}
#endif

#endif

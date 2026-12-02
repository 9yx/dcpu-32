#ifndef _DCPU32_SYS_MSG_H
#define _DCPU32_SYS_MSG_H

#include <sys/ipc.h>

#define MSG_NOERROR 010000

typedef unsigned int msgqnum_t;
typedef unsigned int msglen_t;

struct msqid_ds {
    struct ipc_perm msg_perm;
    msgqnum_t msg_qnum;
    msglen_t msg_qbytes;
    pid_t msg_lspid;
    pid_t msg_lrpid;
    unsigned int __reserved;
    time_t msg_stime;
    time_t msg_rtime;
    time_t msg_ctime;
};

#ifdef __cplusplus
extern "C" {
#endif
int msgget(key_t key, int msgflg);
int msgctl(int msqid, int cmd, struct msqid_ds *buf);
int msgsnd(int msqid, const void *msgp, size_t msgsz, int msgflg);
ssize_t msgrcv(int msqid, void *msgp, size_t msgsz, long msgtyp, int msgflg);
#ifdef __cplusplus
}
#endif

#endif

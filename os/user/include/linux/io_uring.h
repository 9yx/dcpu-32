#ifndef _DCPU_LINUX_IO_URING_H
#define _DCPU_LINUX_IO_URING_H
#include <stdint.h>
#include <stddef.h>
struct io_sqring_offsets {
    uint32_t head, tail, ring_mask, ring_entries;
    uint32_t flags, dropped, array, resv1;
    uint64_t user_addr;
};

struct io_cqring_offsets {
    uint32_t head, tail, ring_mask, ring_entries;
    uint32_t overflow, cqes, flags, resv1;
    uint64_t user_addr;
};

struct io_uring_params {
    uint32_t sq_entries, cq_entries, flags;
    uint32_t sq_thread_cpu, sq_thread_idle, features, wq_fd;
    uint32_t resv[3];
    struct io_sqring_offsets sq_off;
    struct io_cqring_offsets cq_off;
};

struct io_uring_sqe {
    uint8_t opcode, flags;
    uint16_t ioprio;
    int32_t fd;
    uint64_t off, addr;
    uint32_t len;
    union {
        uint32_t rw_flags, poll32_events, cancel_flags;
        uint16_t poll_events;
    };
    uint64_t user_data;
    uint16_t buf_index, personality;
    int32_t splice_fd_in;
    uint64_t addr3, __pad2;
};

struct io_uring_cqe {
    uint64_t user_data;
    int32_t res;
    uint32_t flags;
};

struct io_uring_probe_op {
    uint8_t op, resv;
    uint16_t flags;
    uint32_t resv2;
};

struct io_uring_probe {
    uint8_t last_op, ops_len;
    uint16_t resv;
    uint32_t resv2[3];
    struct io_uring_probe_op ops[];
};

#define IORING_OFF_SQ_RING 0
#define IORING_OFF_CQ_RING 0x08000000
#define IORING_OFF_SQES 0x10000000
#define IORING_SETUP_CQSIZE (1U << 3)
#define IORING_SETUP_CLAMP (1U << 4)
#define IORING_FEAT_SINGLE_MMAP 1
#define IORING_ENTER_GETEVENTS 1
#define IORING_REGISTER_FILES 2
#define IORING_UNREGISTER_FILES 3
#define IOSQE_FIXED_FILE 1
#define IORING_REGISTER_PROBE 8
#define IO_URING_OP_SUPPORTED 1
#define IORING_OP_NOP 0
#define IORING_OP_POLL_ADD 6
#define IORING_OP_POLL_REMOVE 7
#define IORING_OP_ASYNC_CANCEL 14
#define IORING_OP_READ 22
#define IORING_OP_WRITE 23

int io_uring_setup(unsigned entries, struct io_uring_params *params);
int io_uring_enter(int fd, unsigned submit, unsigned min_complete, unsigned flags,
                   const uint32_t *signal_mask, size_t mask_bytes);
int io_uring_register(int fd, unsigned opcode, void *argument, unsigned entries);
#endif

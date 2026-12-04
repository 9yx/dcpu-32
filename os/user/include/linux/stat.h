#ifndef _DCPU32_LINUX_STAT_H
#define _DCPU32_LINUX_STAT_H
#include <stdint.h>
struct statx_timestamp {
    int64_t tv_sec;
    uint32_t tv_nsec;
    int32_t __reserved;
};
struct statx {
    uint32_t stx_mask, stx_blksize;
    uint64_t stx_attributes;
    uint32_t stx_nlink, stx_uid, stx_gid;
    uint16_t stx_mode, __spare0;
    uint64_t stx_ino, stx_size, stx_blocks, stx_attributes_mask;
    struct statx_timestamp stx_atime, stx_btime, stx_ctime, stx_mtime;
    uint32_t stx_rdev_major, stx_rdev_minor, stx_dev_major, stx_dev_minor;
    uint64_t stx_mnt_id;
    uint32_t stx_dio_mem_align, stx_dio_offset_align;
    uint64_t stx_subvol;
    uint32_t stx_atomic_write_unit_min, stx_atomic_write_unit_max;
    uint32_t stx_atomic_write_segments_max, stx_dio_read_offset_align;
    uint32_t stx_atomic_write_unit_max_opt, __reserved;
    uint64_t __spare[8];
};
#define STATX_TYPE 0x0001
#define STATX_MODE 0x0002
#define STATX_NLINK 0x0004
#define STATX_UID 0x0008
#define STATX_GID 0x0010
#define STATX_ATIME 0x0020
#define STATX_MTIME 0x0040
#define STATX_CTIME 0x0080
#define STATX_INO 0x0100
#define STATX_SIZE 0x0200
#define STATX_BLOCKS 0x0400
#define STATX_BASIC_STATS 0x07ff
#define STATX_BTIME 0x0800
#define STATX_ALL 0x0fff
#define STATX_MNT_ID 0x1000
#define STATX_DIOALIGN 0x2000
#define STATX_MNT_ID_UNIQUE 0x4000
#define STATX_SUBVOL 0x8000
#define STATX_WRITE_ATOMIC 0x10000
#define STATX_DIO_READ_ALIGN 0x20000
#define STATX__RESERVED 0x80000000U
#endif

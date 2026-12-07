#ifndef _DCPU_LINUX_BPF_H
#define _DCPU_LINUX_BPF_H
#include <stdint.h>
#include <linux/bpf_common.h>

#define BPF_JMP32 0x06
#define BPF_ALU64 0x07
#define BPF_DW 0x18
#define BPF_MEMSX 0x80
#define BPF_ATOMIC 0xc0
#define BPF_XADD BPF_ATOMIC
#define BPF_FETCH 1
#define BPF_XCHG (0xe0 | BPF_FETCH)
#define BPF_CMPXCHG (0xf0 | BPF_FETCH)
#define BPF_MOV 0xb0
#define BPF_ARSH 0xc0
#define BPF_END 0xd0
#define BPF_TO_LE 0
#define BPF_TO_BE 8
#define BPF_JNE 0x50
#define BPF_JSGT 0x60
#define BPF_JSGE 0x70
#define BPF_CALL 0x80
#define BPF_EXIT 0x90
#define BPF_JLT 0xa0
#define BPF_JLE 0xb0
#define BPF_JSLT 0xc0
#define BPF_JSLE 0xd0
#define BPF_OBJ_NAME_LEN 16
#define BPF_PSEUDO_MAP_FD 1

enum { BPF_REG_0, BPF_REG_1, BPF_REG_2, BPF_REG_3, BPF_REG_4, BPF_REG_5,
       BPF_REG_6, BPF_REG_7, BPF_REG_8, BPF_REG_9, BPF_REG_10 };
enum bpf_func_id { BPF_FUNC_unspec, BPF_FUNC_map_lookup_elem,
                   BPF_FUNC_map_update_elem, BPF_FUNC_map_delete_elem,
                   BPF_FUNC_skb_load_bytes = 26, BPF_FUNC_map_push_elem = 87,
                   BPF_FUNC_map_pop_elem, BPF_FUNC_map_peek_elem };
enum bpf_cmd { BPF_MAP_CREATE, BPF_MAP_LOOKUP_ELEM, BPF_MAP_UPDATE_ELEM,
               BPF_MAP_DELETE_ELEM, BPF_MAP_GET_NEXT_KEY, BPF_PROG_LOAD,
               BPF_PROG_TEST_RUN = 10, BPF_PROG_RUN = BPF_PROG_TEST_RUN,
               BPF_PROG_GET_NEXT_ID, BPF_MAP_GET_NEXT_ID, BPF_PROG_GET_FD_BY_ID,
               BPF_MAP_GET_FD_BY_ID, BPF_OBJ_GET_INFO_BY_FD,
               BPF_MAP_LOOKUP_AND_DELETE_ELEM = 21, BPF_MAP_FREEZE = 22 };
enum bpf_map_type { BPF_MAP_TYPE_UNSPEC, BPF_MAP_TYPE_HASH, BPF_MAP_TYPE_ARRAY,
                    BPF_MAP_TYPE_QUEUE = 22, BPF_MAP_TYPE_STACK };
enum bpf_prog_type { BPF_PROG_TYPE_UNSPEC, BPF_PROG_TYPE_SOCKET_FILTER, BPF_PROG_TYPE_TRACEPOINT = 5 };
/* Attach the program fd in the first u32 of bpf_attr to this guest process. */
#define DCPU_BPF_TRACE_ATTACH_SELF 0x44500001
#define DCPU_BPF_PROG_TYPE_CPU_SAMPLE 0x44500002
struct dcpu_bpf_cpu_event { uint32_t pid, tid, pc; };
#define DCPU_BPF_PROG_TYPE_PROFILE_EVENT 0x44500005
enum dcpu_profile_event_type {
    DCPU_PROFILE_CPU, DCPU_PROFILE_TRAP, DCPU_PROFILE_POSIX, DCPU_PROFILE_PREEMPT,
    DCPU_PROFILE_IN_PROGRESS
};
#define DCPU_PROFILE_PARTIAL (1U << 31)
struct dcpu_bpf_profile_event {
    uint32_t pid, tid, pc, event, operation, user_us;
    uint64_t system_us, ipc_us, ready_us, blocked_us;
};
struct dcpu_bpf_request_event { uint32_t pid, tid, operation; };
enum { BPF_ANY, BPF_NOEXIST, BPF_EXIST };

struct bpf_insn {
    uint8_t code;
    uint8_t dst_reg:4, src_reg:4;
    int16_t off;
    int32_t imm;
};

/* The Linux wire layout aligns pointer fields to eight bytes even on ILP32. */
typedef uint64_t __dcpu_bpf_u64 __attribute__((aligned(8)));
struct __sk_buff {
    uint32_t len, pkt_type, mark, queue_mapping, protocol;
    uint32_t vlan_present, vlan_tci, vlan_proto, priority, ingress_ifindex, ifindex, tc_index;
    uint32_t cb[5], hash, tc_classid, data, data_end, napi_id;
    uint32_t family, remote_ip4, local_ip4, remote_ip6[4], local_ip6[4];
    uint32_t remote_port, local_port, data_meta;
    union { struct bpf_flow_keys *flow_keys; __dcpu_bpf_u64 __flow_keys_slot; };
    __dcpu_bpf_u64 tstamp;
    uint32_t wire_len, gso_segs;
    union { struct bpf_sock *sk; __dcpu_bpf_u64 __sk_slot; };
    uint32_t gso_size;
    uint8_t tstamp_type;
    uint32_t :24;
    __dcpu_bpf_u64 hwtstamp;
};
struct bpf_map_info {
    uint32_t type, id, key_size, value_size, max_entries, map_flags;
    char name[BPF_OBJ_NAME_LEN];
} __attribute__((aligned(8)));
struct bpf_prog_info {
    uint32_t type, id;
} __attribute__((aligned(8)));
union bpf_attr {
    struct {
        union { uint32_t start_id, map_id, prog_id; };
        uint32_t next_id, open_flags;
    };
    struct {
        uint32_t bpf_fd, info_len;
        __dcpu_bpf_u64 info;
    } info;
    struct {
        uint32_t map_type, key_size, value_size, max_entries, map_flags;
        uint32_t inner_map_fd, numa_node;
        char map_name[BPF_OBJ_NAME_LEN];
        uint32_t map_ifindex;
    };
    struct {
        uint32_t map_fd;
        __dcpu_bpf_u64 key;
        union { __dcpu_bpf_u64 value, next_key; };
        __dcpu_bpf_u64 flags;
    };
    struct {
        uint32_t prog_type, insn_cnt;
        __dcpu_bpf_u64 insns, license;
        uint32_t log_level, log_size;
        __dcpu_bpf_u64 log_buf;
        uint32_t kern_version, prog_flags;
        char prog_name[BPF_OBJ_NAME_LEN];
    };
    struct {
        uint32_t prog_fd, retval, data_size_in, data_size_out;
        __dcpu_bpf_u64 data_in, data_out;
        uint32_t repeat, duration, ctx_size_in, ctx_size_out;
        __dcpu_bpf_u64 ctx_in, ctx_out;
        uint32_t flags, cpu, batch_size;
    } test;
};
#endif

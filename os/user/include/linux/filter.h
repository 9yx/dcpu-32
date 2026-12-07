#ifndef _DCPU_LINUX_FILTER_H
#define _DCPU_LINUX_FILTER_H
#include <stdint.h>
#include <linux/bpf_common.h>
struct sock_filter { uint16_t code; uint8_t jt, jf; uint32_t k; };
struct sock_fprog { uint16_t len; struct sock_filter *filter; };
#define BPF_STMT(code, k) { (uint16_t)(code), 0, 0, (uint32_t)(k) }
#define BPF_JUMP(code, k, jt, jf) { (uint16_t)(code), (jt), (jf), (uint32_t)(k) }
#define BPF_RVAL(code) ((code) & 0x18)
#define BPF_A 0x10
#define BPF_MISCOP(code) ((code) & 0xf8)
#define BPF_MEMWORDS 16
#define BPF_TAX 0
#define BPF_TXA 0x80
#endif

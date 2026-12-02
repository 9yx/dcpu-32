#ifndef _DCPU32_STDATOMIC_H
#define _DCPU32_STDATOMIC_H

#include <stddef.h>
#include <stdint.h>

/* Guest ILP32 ABI: CAS operates on one aligned 32-bit word. */
#define ATOMIC_BOOL_LOCK_FREE 2
#define ATOMIC_CHAR_LOCK_FREE 2
#define ATOMIC_CHAR16_T_LOCK_FREE 2
#define ATOMIC_CHAR32_T_LOCK_FREE 2
#define ATOMIC_WCHAR_T_LOCK_FREE 2
#define ATOMIC_SHORT_LOCK_FREE 2
#define ATOMIC_INT_LOCK_FREE 2
#define ATOMIC_LONG_LOCK_FREE 2
#define ATOMIC_LLONG_LOCK_FREE 0
#define ATOMIC_POINTER_LOCK_FREE 2

#define atomic_is_lock_free(p) ((void)(p), (sizeof(*(p)) == 1 || sizeof(*(p)) == 2 || sizeof(*(p)) == 4))

typedef enum {
    memory_order_relaxed = __ATOMIC_RELAXED,
    memory_order_consume = __ATOMIC_CONSUME,
    memory_order_acquire = __ATOMIC_ACQUIRE,
    memory_order_release = __ATOMIC_RELEASE,
    memory_order_acq_rel = __ATOMIC_ACQ_REL,
    memory_order_seq_cst = __ATOMIC_SEQ_CST,
} memory_order;

#ifdef __cplusplus
typedef _Atomic(bool) atomic_bool;
#else
typedef _Atomic(_Bool) atomic_bool;
#endif
typedef _Atomic(char) atomic_char;
typedef _Atomic(signed char) atomic_schar;
typedef _Atomic(unsigned char) atomic_uchar;
typedef _Atomic(short) atomic_short;
typedef _Atomic(unsigned short) atomic_ushort;
typedef _Atomic(int) atomic_int;
typedef _Atomic(unsigned int) atomic_uint;
typedef _Atomic(long) atomic_long;
typedef _Atomic(unsigned long) atomic_ulong;
typedef _Atomic(long long) atomic_llong;
typedef _Atomic(unsigned long long) atomic_ullong;
typedef _Atomic(uint_least16_t) atomic_char16_t;
typedef _Atomic(uint_least32_t) atomic_char32_t;
typedef _Atomic(wchar_t) atomic_wchar_t;
typedef _Atomic(int_least8_t) atomic_int_least8_t;
typedef _Atomic(uint_least8_t) atomic_uint_least8_t;
typedef _Atomic(int_least16_t) atomic_int_least16_t;
typedef _Atomic(uint_least16_t) atomic_uint_least16_t;
typedef _Atomic(int_least32_t) atomic_int_least32_t;
typedef _Atomic(uint_least32_t) atomic_uint_least32_t;
typedef _Atomic(int_least64_t) atomic_int_least64_t;
typedef _Atomic(uint_least64_t) atomic_uint_least64_t;
typedef _Atomic(int_fast8_t) atomic_int_fast8_t;
typedef _Atomic(uint_fast8_t) atomic_uint_fast8_t;
typedef _Atomic(int_fast16_t) atomic_int_fast16_t;
typedef _Atomic(uint_fast16_t) atomic_uint_fast16_t;
typedef _Atomic(int_fast32_t) atomic_int_fast32_t;
typedef _Atomic(uint_fast32_t) atomic_uint_fast32_t;
typedef _Atomic(int_fast64_t) atomic_int_fast64_t;
typedef _Atomic(uint_fast64_t) atomic_uint_fast64_t;
typedef _Atomic(intptr_t) atomic_intptr_t;
typedef _Atomic(uintptr_t) atomic_uintptr_t;
typedef _Atomic(size_t) atomic_size_t;
typedef _Atomic(ptrdiff_t) atomic_ptrdiff_t;
typedef _Atomic(intmax_t) atomic_intmax_t;
typedef _Atomic(uintmax_t) atomic_uintmax_t;

typedef struct { atomic_bool value; } atomic_flag;
#define ATOMIC_FLAG_INIT { 0 }
#if !defined(__STDC_VERSION__) || __STDC_VERSION__ < 202311L
#define ATOMIC_VAR_INIT(value) (value)
#endif
#define atomic_init __c11_atomic_init
#define kill_dependency(value) (value)

#ifdef __cplusplus
extern "C" {
#define _DCPU32_FLAG_RESULT bool
#else
#define _DCPU32_FLAG_RESULT _Bool
#endif
_DCPU32_FLAG_RESULT atomic_flag_test_and_set(volatile atomic_flag *);
_DCPU32_FLAG_RESULT atomic_flag_test_and_set_explicit(volatile atomic_flag *, memory_order);
void atomic_flag_clear(volatile atomic_flag *);
void atomic_flag_clear_explicit(volatile atomic_flag *, memory_order);
void atomic_thread_fence(memory_order);
void atomic_signal_fence(memory_order);
#undef _DCPU32_FLAG_RESULT
#ifdef __cplusplus
}
#endif

#define atomic_thread_fence(order) __c11_atomic_thread_fence(order)
#define atomic_signal_fence(order) __c11_atomic_signal_fence(order)

#define atomic_load_explicit __c11_atomic_load
#define atomic_load(p) __c11_atomic_load(p, memory_order_seq_cst)
#define atomic_store_explicit __c11_atomic_store
#define atomic_store(p, v) __c11_atomic_store(p, v, memory_order_seq_cst)
#define atomic_exchange_explicit __c11_atomic_exchange
#define atomic_exchange(p, v) __c11_atomic_exchange(p, v, memory_order_seq_cst)
#define atomic_compare_exchange_strong_explicit __c11_atomic_compare_exchange_strong
#define atomic_compare_exchange_strong(p, expected, v) __c11_atomic_compare_exchange_strong(p, expected, v, memory_order_seq_cst, memory_order_seq_cst)
#define atomic_compare_exchange_weak_explicit __c11_atomic_compare_exchange_weak
#define atomic_compare_exchange_weak(p, expected, v) __c11_atomic_compare_exchange_weak(p, expected, v, memory_order_seq_cst, memory_order_seq_cst)
#define atomic_fetch_add_explicit __c11_atomic_fetch_add
#define atomic_fetch_add(p, v) __c11_atomic_fetch_add(p, v, memory_order_seq_cst)
#define atomic_fetch_sub_explicit __c11_atomic_fetch_sub
#define atomic_fetch_sub(p, v) __c11_atomic_fetch_sub(p, v, memory_order_seq_cst)
#define atomic_fetch_or_explicit __c11_atomic_fetch_or
#define atomic_fetch_or(p, v) __c11_atomic_fetch_or(p, v, memory_order_seq_cst)
#define atomic_fetch_xor_explicit __c11_atomic_fetch_xor
#define atomic_fetch_xor(p, v) __c11_atomic_fetch_xor(p, v, memory_order_seq_cst)
#define atomic_fetch_and_explicit __c11_atomic_fetch_and
#define atomic_fetch_and(p, v) __c11_atomic_fetch_and(p, v, memory_order_seq_cst)

#endif

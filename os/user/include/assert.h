/* The macro must follow the current value of NDEBUG on every inclusion. */
#ifndef _DCPU32_ASSERT_H
#define _DCPU32_ASSERT_H

#ifdef __cplusplus
extern "C" {
#endif
void __dcpu_assert_fail(const char *expression, const char *file, unsigned int line,
                        const char *function) __attribute__((__noreturn__));
#ifdef __cplusplus
}
#endif

#endif

#undef assert
#ifdef NDEBUG
#define assert(expression) ((void)0)
#else
#define assert(expression) ((expression) ? (void)0 : \
    __dcpu_assert_fail(#expression, __FILE__, __LINE__, __func__))
#endif

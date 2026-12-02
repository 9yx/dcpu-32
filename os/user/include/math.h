#ifndef _DCPU32_MATH_H
#define _DCPU32_MATH_H

/* FLT_EVAL_METHOD is zero in the guest ABI. */
typedef float float_t;
typedef double double_t;

#define HUGE_VALF __builtin_huge_valf()
#define HUGE_VAL  __builtin_huge_val()
#define HUGE_VALL __builtin_huge_vall()
#define INFINITY  __builtin_inff()
#define NAN       __builtin_nanf("")

#define FP_NAN 0
#define FP_INFINITE 1
#define FP_ZERO 2
#define FP_SUBNORMAL 3
#define FP_NORMAL 4

#define fpclassify(x) __builtin_fpclassify(FP_NAN, FP_INFINITE, FP_NORMAL, FP_SUBNORMAL, FP_ZERO, (x))
#define isfinite(x) __builtin_isfinite(x)
#define isinf(x) __builtin_isinf(x)
#define isnan(x) __builtin_isnan(x)
#define isnormal(x) __builtin_isnormal(x)
#define signbit(x) __builtin_signbit(x)

#define isgreater(x, y) __builtin_isgreater((x), (y))
#define isgreaterequal(x, y) __builtin_isgreaterequal((x), (y))
#define isless(x, y) __builtin_isless((x), (y))
#define islessequal(x, y) __builtin_islessequal((x), (y))
#define islessgreater(x, y) __builtin_islessgreater((x), (y))
#define isunordered(x, y) __builtin_isunordered((x), (y))

#ifdef __cplusplus
extern "C" {
#endif
float fabsf(float x);
double fabs(double x);
long double fabsl(long double x);
float copysignf(float x, float y);
double copysign(double x, double y);
long double copysignl(long double x, long double y);
float ceilf(float x);
double ceil(double x);
long double ceill(long double x);
float floorf(float x);
double floor(double x);
long double floorl(long double x);
float truncf(float x);
double trunc(double x);
long double truncl(long double x);
float roundf(float x);
double round(double x);
long double roundl(long double x);
#ifdef __cplusplus
}
#endif

#endif

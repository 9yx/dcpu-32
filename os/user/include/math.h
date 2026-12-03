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

/* DCPU-32 represents both double and long double as binary64. */
#define M_E 0x1.5bf0a8b145769p+1
#define M_El ((long double)M_E)
#define M_EGAMMA 0x1.2788cfc6fb619p-1
#define M_EGAMMAl ((long double)M_EGAMMA)
#define M_LOG2E 0x1.71547652b82fep+0
#define M_LOG2El ((long double)M_LOG2E)
#define M_LOG10E 0x1.bcb7b1526e50ep-2
#define M_LOG10El ((long double)M_LOG10E)
#define M_LN2 0x1.62e42fefa39efp-1
#define M_LN2l ((long double)M_LN2)
#define M_LN10 0x1.26bb1bbb55516p+1
#define M_LN10l ((long double)M_LN10)
#define M_PHI 0x1.9e3779b97f4a8p+0
#define M_PHIl ((long double)M_PHI)
#define M_PI 0x1.921fb54442d18p+1
#define M_PIl ((long double)M_PI)
#define M_PI_2 0x1.921fb54442d18p+0
#define M_PI_2l ((long double)M_PI_2)
#define M_PI_4 0x1.921fb54442d18p-1
#define M_PI_4l ((long double)M_PI_4)
#define M_1_PI 0x1.45f306dc9c883p-2
#define M_1_PIl ((long double)M_1_PI)
#define M_1_SQRTPI 0x1.20dd750429b6dp-1
#define M_1_SQRTPIl ((long double)M_1_SQRTPI)
#define M_2_PI 0x1.45f306dc9c883p-1
#define M_2_PIl ((long double)M_2_PI)
#define M_2_SQRTPI 0x1.20dd750429b6dp+0
#define M_2_SQRTPIl ((long double)M_2_SQRTPI)
#define M_SQRT2 0x1.6a09e667f3bcdp+0
#define M_SQRT2l ((long double)M_SQRT2)
#define M_SQRT3 0x1.bb67ae8584caap+0
#define M_SQRT3l ((long double)M_SQRT3)
#define M_SQRT1_2 0x1.6a09e667f3bcdp-1
#define M_SQRT1_2l ((long double)M_SQRT1_2)
#define M_SQRT1_3 0x1.279a74590331cp-1
#define M_SQRT1_3l ((long double)M_SQRT1_3)

#define MATH_ERRNO 1
#define MATH_ERREXCEPT 2
#define math_errhandling MATH_ERRNO

#define FP_ILOGB0 (-__INT_MAX__ - 1)
#define FP_ILOGBNAN FP_ILOGB0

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
float fminf(float x, float y);
double fmin(double x, double y);
long double fminl(long double x, long double y);
float fmaxf(float x, float y);
double fmax(double x, double y);
long double fmaxl(long double x, long double y);
float ceilf(float x);
double ceil(double x);
long double ceill(long double x);
float floorf(float x);
double floor(double x);
long double floorl(long double x);
float truncf(float x);
double trunc(double x);
long double truncl(long double x);
float frexpf(float x, int *exponent);
double frexp(double x, int *exponent);
long double frexpl(long double x, int *exponent);
float modff(float x, float *integral);
double modf(double x, double *integral);
long double modfl(long double x, long double *integral);
float roundf(float x);
double round(double x);
long double roundl(long double x);
float ldexpf(float x, int exp);
double ldexp(double x, int exp);
long double ldexpl(long double x, int exp);
float scalbnf(float x, int exp);
double scalbn(double x, int exp);
long double scalbnl(long double x, int exp);
float scalblnf(float x, long exp);
double scalbln(double x, long exp);
long double scalblnl(long double x, long exp);
float nextafterf(float x, float y);
double nextafter(double x, double y);
long double nextafterl(long double x, long double y);
float nexttowardf(float x, long double y);
double nexttoward(double x, long double y);
long double nexttowardl(long double x, long double y);
float fmodf(float x, float y);
double fmod(double x, double y);
long double fmodl(long double x, long double y);
float remainderf(float x, float y);
double remainder(double x, double y);
long double remainderl(long double x, long double y);
float remquof(float x, float y, int *quo);
double remquo(double x, double y, int *quo);
long double remquol(long double x, long double y, int *quo);
float sqrtf(float x);
double sqrt(double x);
long double sqrtl(long double x);
float fmaf(float x, float y, float z);
double fma(double x, double y, double z);
long double fmal(long double x, long double y, long double z);
float expf(float x);
double exp(double x);
long double expl(long double x);
float exp2f(float x);
double exp2(double x);
long double exp2l(long double x);
float expm1f(float x);
double expm1(double x);
long double expm1l(long double x);
float logf(float x);
double log(double x);
long double logl(long double x);
float log2f(float x);
double log2(double x);
long double log2l(long double x);
float log10f(float x);
double log10(double x);
long double log10l(long double x);
float log1pf(float x);
double log1p(double x);
long double log1pl(long double x);
float powf(float x, float y);
double pow(double x, double y);
long double powl(long double x, long double y);
float hypotf(float x, float y);
double hypot(double x, double y);
long double hypotl(long double x, long double y);
float cbrtf(float x);
double cbrt(double x);
long double cbrtl(long double x);
float sinf(float x);
double sin(double x);
long double sinl(long double x);
float cosf(float x);
double cos(double x);
long double cosl(long double x);
float tanf(float x);
double tan(double x);
long double tanl(long double x);
float asinf(float x);
double asin(double x);
long double asinl(long double x);
float acosf(float x);
double acos(double x);
long double acosl(long double x);
float atanf(float x);
double atan(double x);
long double atanl(long double x);
float atan2f(float y, float x);
double atan2(double y, double x);
long double atan2l(long double y, long double x);
float sinhf(float x);
double sinh(double x);
long double sinhl(long double x);
float coshf(float x);
double cosh(double x);
long double coshl(long double x);
float tanhf(float x);
double tanh(double x);
long double tanhl(long double x);
float asinhf(float x);
double asinh(double x);
long double asinhl(long double x);
float acoshf(float x);
double acosh(double x);
long double acoshl(long double x);
float atanhf(float x);
double atanh(double x);
long double atanhl(long double x);
float rintf(float x);
double rint(double x);
long double rintl(long double x);
float nearbyintf(float x);
double nearbyint(double x);
long double nearbyintl(long double x);
long lrintf(float x);
long lrint(double x);
long lrintl(long double x);
long long llrintf(float x);
long long llrint(double x);
long long llrintl(long double x);
long lroundf(float x);
long lround(double x);
long lroundl(long double x);
long long llroundf(float x);
long long llround(double x);
long long llroundl(long double x);
int ilogbf(float x);
int ilogb(double x);
int ilogbl(long double x);
float logbf(float x);
double logb(double x);
long double logbl(long double x);
float fdimf(float x, float y);
double fdim(double x, double y);
long double fdiml(long double x, long double y);
float erff(float x);
double erf(double x);
long double erfl(long double x);
float erfcf(float x);
double erfc(double x);
long double erfcl(long double x);
float tgammaf(float x);
double tgamma(double x);
long double tgammal(long double x);
double j0(double x);
double j1(double x);
double jn(int n, double x);
double y0(double x);
double y1(double x);
double yn(int n, double x);
float lgammaf(float x);
double lgamma(double x);
long double lgammal(long double x);
extern int signgam;
float nanf(const char *tag);
double nan(const char *tag);
long double nanl(const char *tag);
#ifdef __cplusplus
}
#endif

#endif

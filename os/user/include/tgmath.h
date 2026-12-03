#ifndef _DCPU32_TGMATH_H
#define _DCPU32_TGMATH_H

#include <math.h>
#include <complex.h>

#ifndef __cplusplus

/* Map integers to double before combining types. These operands are used
   only in _Generic controlling expressions, so evaluation happens at the call. */
#define _DCPU32_TG_TYPE(x) _Generic(+(x), \
    float: 0.0f, long double: 0.0L, \
    float complex: (float complex)0, double complex: (double complex)0, \
    long double complex: (long double complex)0, default: 0.0)
#define _DCPU32_TG_COMMON(x, y) (_DCPU32_TG_TYPE(x) + _DCPU32_TG_TYPE(y))

#define _DCPU32_TG_REAL(name, x) _Generic(+(x), \
    float: name##f, long double: name##l, default: name)
#define _DCPU32_TG_COMPLEX(name, x) _Generic(+(x), \
    float: name##f, float complex: name##f, \
    long double: name##l, long double complex: name##l, default: name)
#define _DCPU32_TG_EITHER(real, cmplx, x) _Generic(+(x), \
    float: real##f, long double: real##l, \
    float complex: cmplx##f, double complex: cmplx, \
    long double complex: cmplx##l, default: real)

#define acos(x)  _DCPU32_TG_EITHER(acos, cacos, x)(x)
#define acosh(x) _DCPU32_TG_EITHER(acosh, cacosh, x)(x)
#define asin(x)  _DCPU32_TG_EITHER(asin, casin, x)(x)
#define asinh(x) _DCPU32_TG_EITHER(asinh, casinh, x)(x)
#define atan(x)  _DCPU32_TG_EITHER(atan, catan, x)(x)
#define atanh(x) _DCPU32_TG_EITHER(atanh, catanh, x)(x)
#define cos(x)   _DCPU32_TG_EITHER(cos, ccos, x)(x)
#define cosh(x)  _DCPU32_TG_EITHER(cosh, ccosh, x)(x)
#define exp(x)   _DCPU32_TG_EITHER(exp, cexp, x)(x)
#define fabs(x)  _DCPU32_TG_EITHER(fabs, cabs, x)(x)
#define log(x)   _DCPU32_TG_EITHER(log, clog, x)(x)
#define pow(x, y) _DCPU32_TG_EITHER(pow, cpow, _DCPU32_TG_COMMON(x, y))((x), (y))
#define sin(x)   _DCPU32_TG_EITHER(sin, csin, x)(x)
#define sinh(x)  _DCPU32_TG_EITHER(sinh, csinh, x)(x)
#define sqrt(x)  _DCPU32_TG_EITHER(sqrt, csqrt, x)(x)
#define tan(x)   _DCPU32_TG_EITHER(tan, ctan, x)(x)
#define tanh(x)  _DCPU32_TG_EITHER(tanh, ctanh, x)(x)

#define cbrt(x)      _DCPU32_TG_REAL(cbrt, x)(x)
#define ceil(x)      _DCPU32_TG_REAL(ceil, x)(x)
#define erf(x)       _DCPU32_TG_REAL(erf, x)(x)
#define erfc(x)      _DCPU32_TG_REAL(erfc, x)(x)
#define exp2(x)      _DCPU32_TG_REAL(exp2, x)(x)
#define expm1(x)     _DCPU32_TG_REAL(expm1, x)(x)
#define floor(x)     _DCPU32_TG_REAL(floor, x)(x)
#define ilogb(x)     _DCPU32_TG_REAL(ilogb, x)(x)
#define lgamma(x)    _DCPU32_TG_REAL(lgamma, x)(x)
#define llrint(x)    _DCPU32_TG_REAL(llrint, x)(x)
#define llround(x)   _DCPU32_TG_REAL(llround, x)(x)
#define log10(x)     _DCPU32_TG_REAL(log10, x)(x)
#define log1p(x)     _DCPU32_TG_REAL(log1p, x)(x)
#define log2(x)      _DCPU32_TG_REAL(log2, x)(x)
#define logb(x)      _DCPU32_TG_REAL(logb, x)(x)
#define lrint(x)     _DCPU32_TG_REAL(lrint, x)(x)
#define lround(x)    _DCPU32_TG_REAL(lround, x)(x)
#define nearbyint(x) _DCPU32_TG_REAL(nearbyint, x)(x)
#define rint(x)      _DCPU32_TG_REAL(rint, x)(x)
#define round(x)     _DCPU32_TG_REAL(round, x)(x)
#define tgamma(x)    _DCPU32_TG_REAL(tgamma, x)(x)
#define trunc(x)     _DCPU32_TG_REAL(trunc, x)(x)

#define atan2(y, x)     _DCPU32_TG_REAL(atan2, _DCPU32_TG_COMMON(y, x))((y), (x))
#define copysign(x, y)  _DCPU32_TG_REAL(copysign, _DCPU32_TG_COMMON(x, y))((x), (y))
#define fdim(x, y)      _DCPU32_TG_REAL(fdim, _DCPU32_TG_COMMON(x, y))((x), (y))
#define fmax(x, y)      _DCPU32_TG_REAL(fmax, _DCPU32_TG_COMMON(x, y))((x), (y))
#define fmin(x, y)      _DCPU32_TG_REAL(fmin, _DCPU32_TG_COMMON(x, y))((x), (y))
#define fmod(x, y)      _DCPU32_TG_REAL(fmod, _DCPU32_TG_COMMON(x, y))((x), (y))
#define hypot(x, y)     _DCPU32_TG_REAL(hypot, _DCPU32_TG_COMMON(x, y))((x), (y))
#define nextafter(x, y) _DCPU32_TG_REAL(nextafter, _DCPU32_TG_COMMON(x, y))((x), (y))
#define remainder(x, y) _DCPU32_TG_REAL(remainder, _DCPU32_TG_COMMON(x, y))((x), (y))
#define remquo(x, y, q) _DCPU32_TG_REAL(remquo, _DCPU32_TG_COMMON(x, y))((x), (y), (q))
#define fma(x, y, z) \
    _DCPU32_TG_REAL(fma, _DCPU32_TG_COMMON(x, y) + _DCPU32_TG_TYPE(z))((x), (y), (z))

/* Only the first argument corresponds to a generic double parameter. */
#define frexp(x, e)     _DCPU32_TG_REAL(frexp, x)((x), (e))
#define ldexp(x, e)     _DCPU32_TG_REAL(ldexp, x)((x), (e))
#define nexttoward(x, y) _DCPU32_TG_REAL(nexttoward, x)((x), (y))
#define scalbln(x, e)   _DCPU32_TG_REAL(scalbln, x)((x), (e))
#define scalbn(x, e)    _DCPU32_TG_REAL(scalbn, x)((x), (e))

#define carg(x)  _DCPU32_TG_COMPLEX(carg, x)(x)
#define cimag(x) _DCPU32_TG_COMPLEX(cimag, x)(x)
#define conj(x)  _DCPU32_TG_COMPLEX(conj, x)(x)
#define cproj(x) _DCPU32_TG_COMPLEX(cproj, x)(x)
#define creal(x) _DCPU32_TG_COMPLEX(creal, x)(x)

#endif
#endif

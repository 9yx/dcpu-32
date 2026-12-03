#ifndef _DCPU32_COMPLEX_H
#define _DCPU32_COMPLEX_H

#define complex _Complex
#define _Complex_I (__builtin_complex(0.0F, 1.0F))
#define I _Complex_I

#define CMPLX(real, imag)  (__builtin_complex((double)(real), (double)(imag)))
#define CMPLXF(real, imag) (__builtin_complex((float)(real), (float)(imag)))
#define CMPLXL(real, imag) (__builtin_complex((long double)(real), (long double)(imag)))

#ifdef __cplusplus
extern "C" {
#endif

float cabsf(float complex z);
double cabs(double complex z);
long double cabsl(long double complex z);

float cargf(float complex z);
double carg(double complex z);
long double cargl(long double complex z);

float crealf(float complex z);
double creal(double complex z);
long double creall(long double complex z);

float cimagf(float complex z);
double cimag(double complex z);
long double cimagl(long double complex z);

float complex conjf(float complex z);
double complex conj(double complex z);
long double complex conjl(long double complex z);

float complex cprojf(float complex z);
double complex cproj(double complex z);
long double complex cprojl(long double complex z);

float complex csqrtf(float complex z);
double complex csqrt(double complex z);
long double complex csqrtl(long double complex z);

float complex cexpf(float complex z);
double complex cexp(double complex z);
long double complex cexpl(long double complex z);

float complex clogf(float complex z);
double complex clog(double complex z);
long double complex clogl(long double complex z);

float complex ccosf(float complex z);
double complex ccos(double complex z);
long double complex ccosl(long double complex z);

float complex csinf(float complex z);
double complex csin(double complex z);
long double complex csinl(long double complex z);

float complex ctanf(float complex z);
double complex ctan(double complex z);
long double complex ctanl(long double complex z);

float complex ccoshf(float complex z);
double complex ccosh(double complex z);
long double complex ccoshl(long double complex z);

float complex csinhf(float complex z);
double complex csinh(double complex z);
long double complex csinhl(long double complex z);

float complex ctanhf(float complex z);
double complex ctanh(double complex z);
long double complex ctanhl(long double complex z);

#ifdef __cplusplus
}
#endif

#endif

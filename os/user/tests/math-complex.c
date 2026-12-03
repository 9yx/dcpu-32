#include <complex.h>
#include <errno.h>
#include <float.h>
#include <math.h>
#include <stdlib.h>
#include <unistd.h>

_Static_assert(sizeof(long double complex) == 16, "guest long double is binary64");
#define CHECK(condition) do { if (!(condition)) _Exit(__LINE__); } while (0)

#define CHECK_FAMILY(type, suffix, construct, epsilon) do { \
    type complex z = construct(3, -4); \
    CHECK(creal##suffix(z) == 3 && cimag##suffix(z) == -4); \
    CHECK(cabs##suffix(z) == 5); \
    z = conj##suffix(z); \
    CHECK(creal##suffix(z) == 3 && cimag##suffix(z) == 4); \
    z = cproj##suffix(z); \
    CHECK(creal##suffix(z) == 3 && cimag##suffix(z) == 4); \
    z = cproj##suffix(construct(NAN, -INFINITY)); \
    CHECK(creal##suffix(z) == INFINITY && cimag##suffix(z) == 0 && signbit(cimag##suffix(z))); \
    z = cproj##suffix(construct(-INFINITY, 2)); \
    CHECK(creal##suffix(z) == INFINITY && cimag##suffix(z) == 0 && !signbit(cimag##suffix(z))); \
    CHECK(cabs##suffix(construct(NAN, INFINITY)) == INFINITY); \
    CHECK(isnan(cabs##suffix(construct(NAN, 4)))); \
    type angle = carg##suffix(construct(-1, -0.0)); \
    CHECK(fabs((double)angle + M_PI) <= 2 * epsilon); \
    CHECK(signbit(carg##suffix(construct(1, -0.0)))); \
    z = csqrt##suffix(construct(3, -4)); \
    CHECK(creal##suffix(z) == 2 && cimag##suffix(z) == -1); \
    z = csqrt##suffix(construct(-3, 4)); \
    CHECK(creal##suffix(z) == 1 && cimag##suffix(z) == 2); \
    z = csqrt##suffix(construct(-4, -0.0)); \
    CHECK(creal##suffix(z) == 0 && !signbit(creal##suffix(z)) && cimag##suffix(z) == -2); \
    z = csqrt##suffix(construct(-4, 0.0)); \
    CHECK(creal##suffix(z) == 0 && cimag##suffix(z) == 2); \
    z = csqrt##suffix(construct(-0.0, -0.0)); \
    CHECK(creal##suffix(z) == 0 && !signbit(creal##suffix(z)) && cimag##suffix(z) == 0 && signbit(cimag##suffix(z))); \
    z = csqrt##suffix(construct(NAN, -INFINITY)); \
    CHECK(creal##suffix(z) == INFINITY && cimag##suffix(z) == -INFINITY); \
    z = csqrt##suffix(construct(-INFINITY, -1)); \
    CHECK(creal##suffix(z) == 0 && cimag##suffix(z) == -INFINITY); \
    z = csqrt##suffix(construct(INFINITY, NAN)); \
    CHECK(creal##suffix(z) == INFINITY && isnan(cimag##suffix(z))); \
    z = csqrt##suffix(construct(1, NAN)); \
    CHECK(isnan(creal##suffix(z)) && isnan(cimag##suffix(z))); \
} while (0)

void _start(void) {
    errno = EBUSY;
    CHECK(crealf(I) == 0 && cimagf(I) == 1);
    int x = 1, y = 2;
    double complex constructed = CMPLX(x++, y++);
    CHECK(x == 2 && y == 3 && creal(constructed) == 1 && cimag(constructed) == 2);
    CHECK(creal(CMPLX(-0.0, -INFINITY)) == 0 && signbit(creal(CMPLX(-0.0, -INFINITY))));
    CHECK_FAMILY(float, f, CMPLXF, FLT_EPSILON);
    CHECK_FAMILY(double, , CMPLX, DBL_EPSILON);
    CHECK_FAMILY(long double, l, CMPLXL, LDBL_EPSILON);

    double complex z = csqrt(CMPLX(DBL_MAX, DBL_MAX));
    double s = sqrt(DBL_MAX);
    double re = creal(z) / s, im = cimag(z) / s;
    CHECK(isfinite(re) && isfinite(im));
    CHECK(fabs(re * re - im * im - 1) <= 8 * DBL_EPSILON);
    CHECK(fabs(2 * re * im - 1) <= 8 * DBL_EPSILON);
    z = csqrt(CMPLX(DBL_TRUE_MIN, -0.0));
    CHECK(creal(z) == 0x1p-537 && signbit(cimag(z)));
    CHECK(cabs(CMPLX(DBL_MAX, 1)) == DBL_MAX);
    CHECK(errno == EBUSY);
    CHECK(write(1, "math-complex ok\n", 16) == 16);
    _Exit(0);
}

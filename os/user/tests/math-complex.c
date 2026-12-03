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

#define CHECK_EXP_LOG(type, suffix, construct, epsilon) do { \
    type complex z = clog##suffix(construct(-1, -0.0)); \
    CHECK(creal##suffix(z) == 0 && fabs((double)cimag##suffix(z) + M_PI) <= 2 * epsilon); \
    z = clog##suffix(construct(-0.0, 0.0)); \
    CHECK(creal##suffix(z) == -INFINITY && fabs((double)cimag##suffix(z) - M_PI) <= 2 * epsilon); \
    z = clog##suffix(construct(INFINITY, NAN)); \
    CHECK(creal##suffix(z) == INFINITY && isnan(cimag##suffix(z))); \
    z = cexp##suffix(construct(0, 0.5)); \
    CHECK(fabs((double)creal##suffix(z) - 0.8775825618903728) <= 2 * epsilon); \
    CHECK(fabs((double)cimag##suffix(z) - 0.4794255386042030) <= 2 * epsilon); \
    z = cexp##suffix(construct(-INFINITY, -1)); \
    CHECK(creal##suffix(z) == 0 && !signbit(creal##suffix(z))); \
    CHECK(cimag##suffix(z) == 0 && signbit(cimag##suffix(z))); \
    z = cexp##suffix(construct(INFINITY, INFINITY)); \
    CHECK(creal##suffix(z) == INFINITY && isnan(cimag##suffix(z))); \
    z = cexp##suffix(construct(1, INFINITY)); \
    CHECK(isnan(creal##suffix(z)) && isnan(cimag##suffix(z))); \
    z = cexp##suffix(construct(NAN, -0.0)); \
    CHECK(isnan(creal##suffix(z)) && cimag##suffix(z) == 0 && signbit(cimag##suffix(z))); \
} while (0)

#define CHECK_TRIG(type, suffix, construct, epsilon) do { \
    type complex arg = construct(0.5, -0.75); \
    type complex z = ccos##suffix(arg); \
    CHECK(fabs((double)creal##suffix(z) - 1.1361914738033483) <= 4 * epsilon); \
    CHECK(fabs((double)cimag##suffix(z) - 0.3942396421115833) <= 4 * epsilon); \
    z = csin##suffix(arg); \
    CHECK(fabs((double)creal##suffix(z) - 0.6207042310780551) <= 4 * epsilon); \
    CHECK(fabs((double)cimag##suffix(z) + 0.7216508242975646) <= 4 * epsilon); \
    z = ctan##suffix(arg); \
    CHECK(fabs((double)creal##suffix(z) - 0.2908934618296180) <= 4 * epsilon); \
    CHECK(fabs((double)cimag##suffix(z) + 0.7360841705511909) <= 4 * epsilon); \
    z = ccosh##suffix(arg); \
    CHECK(fabs((double)creal##suffix(z) - 0.8250713669946073) <= 4 * epsilon); \
    CHECK(fabs((double)cimag##suffix(z) + 0.3551987578907385) <= 4 * epsilon); \
    z = csinh##suffix(arg); \
    CHECK(fabs((double)creal##suffix(z) - 0.3812796346521782) <= 4 * epsilon); \
    CHECK(fabs((double)cimag##suffix(z) + 0.7686335646933926) <= 4 * epsilon); \
    z = ctanh##suffix(arg); \
    CHECK(fabs((double)creal##suffix(z) - 0.7282118012804724) <= 4 * epsilon); \
    CHECK(fabs((double)cimag##suffix(z) + 0.6180963948062024) <= 4 * epsilon); \
} while (0)

#define CHECK_INVERSE(type, suffix, construct, epsilon) do { \
    type complex arg = construct(0.5, -0.75); \
    type complex z = cacos##suffix(arg); \
    CHECK(fabs((double)creal##suffix(z) - 1.172518453256588) <= 5 * epsilon); \
    CHECK(fabs((double)cimag##suffix(z) - 0.7433204263252785) <= 5 * epsilon); \
    z = casin##suffix(arg); \
    CHECK(fabs((double)creal##suffix(z) - 0.3982778735383082) <= 5 * epsilon); \
    CHECK(fabs((double)cimag##suffix(z) + 0.7433204263252785) <= 5 * epsilon); \
    z = catan##suffix(arg); \
    CHECK(fabs((double)creal##suffix(z) - 0.6927241883996009) <= 5 * epsilon); \
    CHECK(fabs((double)cimag##suffix(z) + 0.5902135002795054) <= 5 * epsilon); \
    z = cacosh##suffix(arg); \
    CHECK(fabs((double)creal##suffix(z) - 0.7433204263252785) <= 5 * epsilon); \
    CHECK(fabs((double)cimag##suffix(z) + 1.172518453256588) <= 5 * epsilon); \
    z = casinh##suffix(arg); \
    CHECK(fabs((double)creal##suffix(z) - 0.6063349998873513) <= 5 * epsilon); \
    CHECK(fabs((double)cimag##suffix(z) + 0.6822039655834322) <= 5 * epsilon); \
    z = catanh##suffix(arg); \
    CHECK(fabs((double)creal##suffix(z) - 0.3104282830771958) <= 5 * epsilon); \
    CHECK(fabs((double)cimag##suffix(z) + 0.7232206661240675) <= 5 * epsilon); \
} while (0)

#define CHECK_POWER(type, suffix, construct, epsilon) do { \
    type complex z = cpow##suffix(construct(1.25, -0.75), construct(-0.375, 0.5)); \
    CHECK(fabs((double)creal##suffix(z) - 1.051654565758) <= 8 * epsilon); \
    CHECK(fabs((double)cimag##suffix(z) - 0.4336409978609222) <= 8 * epsilon); \
    z = cpow##suffix(construct(-4, 0.0), construct(0.5, 0.0)); \
    CHECK(creal##suffix(z) == 0 && cimag##suffix(z) == 2); \
    z = cpow##suffix(construct(-4, -0.0), construct(0.5, 0.0)); \
    CHECK(creal##suffix(z) == 0 && cimag##suffix(z) == -2); \
    z = cpow##suffix(construct(-16, -0.0), construct(0.25, 0.0)); \
    CHECK(fabs((double)creal##suffix(z) - 1.4142135623730950) <= 4 * epsilon); \
    CHECK(fabs((double)cimag##suffix(z) + 1.4142135623730950) <= 4 * epsilon); \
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
    CHECK_EXP_LOG(float, f, CMPLXF, FLT_EPSILON);
    CHECK_EXP_LOG(double, , CMPLX, DBL_EPSILON);
    CHECK_EXP_LOG(long double, l, CMPLXL, LDBL_EPSILON);

    z = clog(CMPLX(DBL_MAX, DBL_MAX));
    CHECK(fabs(creal(z) - 0x1.63108c75a1936p+9) <= 0x1p-42);
    CHECK(fabs(cimag(z) - M_PI / 4) <= DBL_EPSILON);
    z = clog(CMPLX(1, 0x1p-30));
    CHECK(creal(z) == 0x1p-61);
    z = cexp(CMPLX(1450, -DBL_TRUE_MIN));
    CHECK(creal(z) == INFINITY);
    CHECK(fabs(cimag(z) / -0x1.e04e460d5f564p+1017 - 1) <= 8 * DBL_EPSILON);
    z = cexp(CMPLX(-744, -1));
    CHECK(creal(z) == DBL_TRUE_MIN && cimag(z) == -DBL_TRUE_MIN);
    float complex f = cexpf(CMPLXF(100, 0x1p-30f));
    CHECK(crealf(f) == INFINITY && isfinite(cimagf(f)) && cimagf(f) > 0);
    CHECK_TRIG(float, f, CMPLXF, FLT_EPSILON);
    CHECK_TRIG(double, , CMPLX, DBL_EPSILON);
    CHECK_TRIG(long double, l, CMPLXL, LDBL_EPSILON);

    z = ccosh(CMPLX(710, -DBL_TRUE_MIN));
    CHECK(fabs(creal(z) / 0x1.3e21a464507f9p+1023 - 1) <= 4 * DBL_EPSILON);
    CHECK(fabs(cimag(z) / -0x1.3e21a464507f9p-51 - 1) <= 4 * DBL_EPSILON);
    z = csinh(CMPLX(-1450, DBL_TRUE_MIN));
    CHECK(creal(z) == -INFINITY);
    CHECK(fabs(cimag(z) / 0x1.e04e460d5f564p+1016 - 1) <= 8 * DBL_EPSILON);
    z = ctanh(CMPLX(0x1p-54, M_PI / 2));
    CHECK(fabs(creal(z) / 8126491953878936.0 - 1) <= 8 * DBL_EPSILON);
    CHECK(fabs(cimag(z) / 8964038881264123.0 - 1) <= 8 * DBL_EPSILON);
    z = ctanh(CMPLX(372.5, -0.5));
    CHECK(creal(z) == 1 && cimag(z) == -DBL_TRUE_MIN);
    z = ctan(CMPLX(-1, INFINITY));
    CHECK(creal(z) == 0 && signbit(creal(z)) && cimag(z) == 1);
    z = ccos(CMPLX(-0.0, -0.0));
    CHECK(creal(z) == 1 && cimag(z) == 0 && signbit(cimag(z)));
    z = csin(CMPLX(0.0, -0.0));
    CHECK(creal(z) == 0 && !signbit(creal(z)) && cimag(z) == 0 && signbit(cimag(z)));
    z = csinh(CMPLX(-0.0, INFINITY));
    CHECK(creal(z) == 0 && isnan(cimag(z)));
    z = ccosh(CMPLX(INFINITY, NAN));
    CHECK(creal(z) == INFINITY && isnan(cimag(z)));
    z = ctanh(CMPLX(NAN, -0.0));
    CHECK(isnan(creal(z)) && cimag(z) == 0 && signbit(cimag(z)));
    CHECK_INVERSE(float, f, CMPLXF, FLT_EPSILON);
    CHECK_INVERSE(double, , CMPLX, DBL_EPSILON);
    CHECK_INVERSE(long double, l, CMPLXL, LDBL_EPSILON);

    const double acosh_two = 1.3169578969248167;
    const double half_log_three = 0.54930614433405485;
    z = cacos(CMPLX(-2, -0.0));
    CHECK(creal(z) == M_PI && fabs(cimag(z) - acosh_two) <= DBL_EPSILON);
    z = cacos(CMPLX(-2, 0.0));
    CHECK(creal(z) == M_PI && fabs(cimag(z) + acosh_two) <= DBL_EPSILON);
    z = casin(CMPLX(2, -0.0));
    CHECK(creal(z) == M_PI / 2 && fabs(cimag(z) + acosh_two) <= DBL_EPSILON);
    z = cacosh(CMPLX(-0.5, -0.0));
    CHECK(creal(z) == 0 && !signbit(creal(z)) && fabs(cimag(z) + 2 * M_PI / 3) <= 4 * DBL_EPSILON);
    z = casinh(CMPLX(-0.0, 2));
    CHECK(fabs(creal(z) + acosh_two) <= DBL_EPSILON && cimag(z) == M_PI / 2);
    z = catan(CMPLX(-0.0, 2));
    CHECK(creal(z) == -M_PI / 2 && fabs(cimag(z) - half_log_three) <= DBL_EPSILON);
    z = catanh(CMPLX(-2, -0.0));
    CHECK(fabs(creal(z) + half_log_three) <= DBL_EPSILON && cimag(z) == -M_PI / 2);
    z = catanh(CMPLX(1, -0.0));
    CHECK(creal(z) == INFINITY && cimag(z) == 0 && signbit(cimag(z)));

    z = cacos(CMPLX(1, DBL_TRUE_MIN));
    CHECK(creal(z) == 0x1p-537 && cimag(z) == -0x1p-537);
    z = cacos(CMPLX(1, 0x1p-80));
    CHECK(fabs(creal(z) / 0x1p-40 - 1) <= 4 * DBL_EPSILON);
    CHECK(fabs(cimag(z) / -0x1p-40 - 1) <= 4 * DBL_EPSILON);
    z = casin(CMPLX(0.8, DBL_TRUE_MIN));
    CHECK(cimag(z) == 2 * DBL_TRUE_MIN);
    z = catanh(CMPLX(1, DBL_TRUE_MIN));
    CHECK(fabs(creal(z) / (537.5 * M_LN2) - 1) <= 4 * DBL_EPSILON && cimag(z) == M_PI / 4);
    z = cacosh(CMPLX(DBL_MAX, DBL_MAX));
    CHECK(fabs(creal(z) - 710.8224336642239) <= 0x1p-42);
    CHECK(cimag(z) == M_PI / 4);
    z = catanh(CMPLX(DBL_MAX, -DBL_MAX));
    CHECK(creal(z) == 0x1p-1025 && cimag(z) == -M_PI / 2);
    z = cacos(CMPLX(-0.0, NAN));
    CHECK(creal(z) == M_PI / 2 && isnan(cimag(z)));
    z = casinh(CMPLX(NAN, -0.0));
    CHECK(isnan(creal(z)) && cimag(z) == 0 && signbit(cimag(z)));
    z = cacosh(CMPLX(-INFINITY, -INFINITY));
    CHECK(creal(z) == INFINITY && fabs(cimag(z) + 3 * M_PI / 4) <= 4 * DBL_EPSILON);
    z = catanh(CMPLX(-INFINITY, NAN));
    CHECK(creal(z) == 0 && signbit(creal(z)) && isnan(cimag(z)));
    CHECK_POWER(float, f, CMPLXF, FLT_EPSILON);
    CHECK_POWER(double, , CMPLX, DBL_EPSILON);
    CHECK_POWER(long double, l, CMPLXL, LDBL_EPSILON);

    z = cpow(CMPLX(-1, 0.0), CMPLX(0x1.fffffffffffffp+52, 0.0));
    CHECK(creal(z) == -1 && cimag(z) == 0 && !signbit(cimag(z)));
    z = cpow(CMPLX(-1, -0.0), CMPLX(0x1.fffffffffffffp+52, 0.0));
    CHECK(creal(z) == -1 && cimag(z) == 0 && signbit(cimag(z)));
    z = cpow(CMPLX(0, 1), CMPLX(0x1p1023, 0.25));
    CHECK(fabs(creal(z) - 0.6752319066557772) <= 4 * DBL_EPSILON && cimag(z) == 0);
    z = cpow(CMPLX(-2, 0.0), CMPLX(1025.125, 0.0));
    CHECK(creal(z) == -INFINITY && isfinite(cimag(z)));
    CHECK(fabs(cimag(z) / -0x1.ab55bc443936ep+1023 - 1) <= 1024 * DBL_EPSILON);
    z = cpow(CMPLX(1 + 0x1p-52, 0.0), CMPLX(0, 0x1p52));
    CHECK(fabs(creal(z) - 0.5403023058681398) <= 4 * DBL_EPSILON);
    CHECK(fabs(cimag(z) - 0.8414709848078965) <= 4 * DBL_EPSILON);
    z = cpow(CMPLX(0, -0.0), CMPLX(3, 0.0));
    CHECK(creal(z) == 0 && cimag(z) == 0 && signbit(cimag(z)));
    z = cpow(CMPLX(0, 0), CMPLX(0, 0));
    CHECK(creal(z) == 1 && cimag(z) == 0);
    CHECK(errno == EBUSY);
    CHECK(write(1, "math-complex ok\n", 16) == 16);
    _Exit(0);
}

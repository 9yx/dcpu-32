#include <tgmath.h>
#include <stdlib.h>
#include <unistd.h>

#define ASSERT_TYPE(expr, type) _Static_assert(_Generic((expr), type: 1, default: 0), #expr)
#define CHECK(condition) do { if (!(condition)) _Exit(__LINE__); } while (0)

#if defined(modf) || defined(j0) || defined(j1) || defined(jn) || defined(y0) || defined(y1) || defined(yn)
#error modf and the XSI Bessel functions are excluded from tgmath
#endif

ASSERT_TYPE(sqrt((const float)4), float);
ASSERT_TYPE(sqrt(4), double);
ASSERT_TYPE(sqrt(4.0L), long double);
ASSERT_TYPE(sqrt(CMPLXF(-4, 0)), float complex);
ASSERT_TYPE(sqrt(CMPLX(-4, 0)), double complex);
ASSERT_TYPE(sqrt(CMPLXL(-4, 0)), long double complex);
ASSERT_TYPE(fabs(CMPLXF(3, 4)), float);
ASSERT_TYPE(ceill(4.0f), long double);
ASSERT_TYPE(ceil(4.0f), float);
ASSERT_TYPE(pow(CMPLXF(1, 2), 3.0f), float complex);
ASSERT_TYPE(pow(3, CMPLXF(1, 2)), double complex);
ASSERT_TYPE(pow(CMPLXF(1, 2), 3.0L), long double complex);
ASSERT_TYPE(pow(CMPLXL(1, 2), 3), long double complex);
ASSERT_TYPE(fma(2.0f, 3.0f, 4.0f), float);
ASSERT_TYPE(fma(2.0f, 3.0f, 4), double);
ASSERT_TYPE(fma(2.0f, 3.0L, 4), long double);
ASSERT_TYPE(nextafter(1.0f, 2.0L), long double);
ASSERT_TYPE(nexttoward(1.0f, 2.0L), float);
ASSERT_TYPE(scalbn(1.0f, 2), float);
ASSERT_TYPE(frexp(1.0f, (int *)0), float);
ASSERT_TYPE(remquo(1.0f, 2.0f, (int *)0), float);
ASSERT_TYPE(remquo(1.0f, 2, (int *)0), double);
ASSERT_TYPE(cproj(1.0f), float complex);
ASSERT_TYPE(conj(1.0L), long double complex);
ASSERT_TYPE(carg(1), double);
ASSERT_TYPE(cimag(CMPLXL(1, 2)), long double);
ASSERT_TYPE(&pow, double (*)(double, double));

void _start(void) {
    float base = 4;
    int exponent = 2;
    CHECK(pow(base++, exponent++) == 16);
    CHECK(base == 5 && exponent == 3);

    const float complex z = pow(CMPLXF(-4, -0.0f), 0.5f);
    CHECK(creal(z) == 0 && cimag(z) == -2);
    const double complex positive = pow(CMPLXF(-4, 0.0f), 0.5);
    CHECK(creal(positive) == 0 && cimag(positive) == 2);
    const long double complex wide = pow(CMPLXF(-4, 0.0f), 0.5L);
    CHECK(creal(wide) == 0 && cimag(wide) == 2);
    const float complex projected = cproj(3.0f);
    CHECK(creal(projected) == 3 && cimag(projected) == 0);
    CHECK(fabs(CMPLXL(3, -4)) == 5);
    CHECK(fma(2.0f, 3.0L, 4) == 10);
    CHECK(nexttoward(1.0f, 2.0L) == 0x1.000002p0f);
    CHECK((sqrt)(9) == 3);

    int out[2] = {0, 0};
    int index = 0;
    CHECK(frexp(8.0f, &out[index++]) == 0.5f && index == 1 && out[0] == 4);
    CHECK(remquo(7.0f, 2.0f, &out[index++]) == -1 && index == 2 && out[1] == 4);
    CHECK(scalbn(1.0f, exponent++) == 8 && exponent == 4);
    CHECK(write(1, "math-tgmath ok\n", 15) == 15);
    _Exit(0);
}

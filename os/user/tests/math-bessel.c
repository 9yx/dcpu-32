#include <errno.h>
#include <float.h>
#include <limits.h>
#include <math.h>
#include <stdlib.h>
#include <unistd.h>

#define CHECK(condition) do { if (!(condition)) _Exit(__LINE__); } while (0)

static void near(double actual, double expected) {
    CHECK(fabs(actual - expected) <= 8 * DBL_EPSILON * fabs(expected));
}

void _start(void) {
    errno = EBUSY;
    near(j0(1), 0x1.87c7fdbd7b8f0p-1);
    near(j1(1), 0x1.c29c9ee970c6cp-2);
    near(jn(4, 3.5), 0x1.a29f3e05b44f0p-3);
    near(y0(1), 0x1.6980226f358e1p-4);
    near(y1(1), -0x1.8ffb207d66b94p-1);
    near(yn(3, 3.5), -0x1.6eef7603ab0c6p-2);
    near(j0(-1), j0(1));
    near(j1(-1), -j1(1));
    near(jn(-3, 3.5), -jn(3, 3.5));
    near(yn(-3, 3.5), -yn(3, 3.5));
    CHECK(j0(0) == 1 && jn(0, 0) == 1);
    CHECK(j1(-0.0) == 0 && signbit(j1(-0.0)));
    CHECK(jn(INT_MIN, 0) == 0);
    CHECK(j0(INFINITY) == 0 && j1(INFINITY) == 0 && jn(-3, INFINITY) == 0);
    CHECK(y0(INFINITY) == 0 && y1(INFINITY) == 0 && yn(-3, INFINITY) == 0);
    CHECK(isnan(j0(NAN)) && isnan(j1(NAN)) && isnan(jn(2, NAN)));
    CHECK(isnan(y0(NAN)) && isnan(y1(NAN)) && isnan(yn(2, NAN)));
    CHECK(errno == EBUSY);

    errno = 0;
    CHECK(isnan(y0(-1)) && errno == EDOM);
    errno = 0;
    CHECK(isnan(y1(-INFINITY)) && errno == EDOM);
    errno = 0;
    CHECK(isnan(yn(-3, -1)) && errno == EDOM);
    errno = 0;
    CHECK(y0(0) == -INFINITY && errno == ERANGE);
    errno = 0;
    CHECK(y1(-0.0) == -INFINITY && errno == ERANGE);
    errno = 0;
    CHECK(yn(-3, 0) == INFINITY && errno == ERANGE);
    errno = 0;
    CHECK(yn(INT_MIN, 0) == -INFINITY && errno == ERANGE);
    errno = 0;
    CHECK(yn(2, DBL_MIN) == -INFINITY && errno == ERANGE);
    errno = 0;
    CHECK(jn(41, -0x1p-100) == 0 && signbit(jn(41, -0x1p-100)) && errno == ERANGE);

    CHECK(write(1, "math-bessel ok\n", 15) == 15);
    _Exit(0);
}

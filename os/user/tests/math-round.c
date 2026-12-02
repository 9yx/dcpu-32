#include <math.h>
#include <stdlib.h>
#include <unistd.h>

/* Volatile function pointers force the C client to link and call each symbol. */
#define CHECK_FAMILY(type, suffix) do { \
    type (*volatile magnitude)(type) = fabs##suffix; \
    type (*volatile sign)(type, type) = copysign##suffix; \
    type (*volatile minimum)(type, type) = fmin##suffix; \
    type (*volatile maximum)(type, type) = fmax##suffix; \
    if (minimum(3, -4) != -4 || maximum(-4, 3) != 3 || \
        minimum(INFINITY, 3) != 3 || maximum(-INFINITY, 3) != 3 || \
        minimum(NAN, 4) != 4 || minimum(4, NAN) != 4 || \
        maximum(NAN, -4) != -4 || maximum(-4, NAN) != -4 || \
        !isnan(minimum(NAN, NAN)) || !isnan(maximum(NAN, NAN))) _Exit(97); \
    type (*volatile up)(type) = ceil##suffix; \
    type (*volatile down)(type) = floor##suffix; \
    type (*volatile chop)(type) = trunc##suffix; \
    type (*volatile nearest)(type) = round##suffix; \
    if (magnitude(-3.5) != 3.5 || signbit(magnitude(-0.0)) || \
        !signbit(sign(0.0, -0.0)) || sign(-3.5, 0.0) != 3.5 || \
        up(-1.75) != -1 || down(-1.25) != -2 || chop(-1.75) != -1 || \
        nearest(-2.5) != -3 || nearest(2.5) != 3 || nearest(2.25) != 2 || \
        !signbit(up(-0.25)) || !signbit(chop(-0.25)) || !signbit(nearest(-0.25)) || \
        down(-INFINITY) != -INFINITY || !isnan(nearest(NAN))) _Exit(99); \
} while (0)

void _start(void) {
    volatile float f = -1.75f;
    volatile double d = 2.5;
    if (__builtin_ceilf(f) != -1 || __builtin_floorf(f) != -2 ||
        __builtin_truncf(f) != -1 || __builtin_roundf(f) != -2 ||
        __builtin_ceil(d) != 3 || __builtin_floor(d) != 2 ||
        __builtin_trunc(d) != 2 || __builtin_round(d) != 3) _Exit(98);
    if (__builtin_fminf(f, 1.0f) != f || __builtin_fmaxf(f, 1.0f) != 1.0f ||
        __builtin_fmin(d, -1.0) != -1.0 || __builtin_fmax(d, -1.0) != d) _Exit(96);
    CHECK_FAMILY(float, f);
    CHECK_FAMILY(double, );
    CHECK_FAMILY(long double, l);
    write(1, "math-round ok\n", 14);
    _Exit(0);
}

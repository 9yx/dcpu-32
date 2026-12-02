#include <float.h>
#include <math.h>
#include <stdint.h>
#include <stdlib.h>
#include <unistd.h>

_Static_assert(FLT_RADIX == 2 && FLT_ROUNDS == 1 && FLT_EVAL_METHOD == 0, "guest evaluation");
_Static_assert(FLT_MANT_DIG == 24 && DBL_MANT_DIG == 53 && LDBL_MANT_DIG == 53, "significands");
_Static_assert(FLT_DIG == 6 && DBL_DIG == 15 && LDBL_DIG == 15, "decimal precision");
_Static_assert(FLT_DECIMAL_DIG == 9 && DBL_DECIMAL_DIG == 17 && LDBL_DECIMAL_DIG == DECIMAL_DIG,
               "round-trip decimal precision");
_Static_assert(FLT_MIN_EXP == -125 && FLT_MAX_EXP == 128 && DBL_MIN_EXP == -1021 &&
               DBL_MAX_EXP == 1024 && LDBL_MIN_EXP == DBL_MIN_EXP && LDBL_MAX_EXP == DBL_MAX_EXP,
               "binary exponents");
_Static_assert(FLT_MIN_10_EXP == -37 && FLT_MAX_10_EXP == 38 && DBL_MIN_10_EXP == -307 &&
               DBL_MAX_10_EXP == 308 && LDBL_MIN_10_EXP == DBL_MIN_10_EXP &&
               LDBL_MAX_10_EXP == DBL_MAX_10_EXP, "decimal exponents");
_Static_assert(FLT_HAS_SUBNORM == 1 && DBL_HAS_SUBNORM == 1 && LDBL_HAS_SUBNORM == 1,
               "subnormal support");
_Static_assert(_Generic(FLT_MIN, float: 1, default: 0) && _Generic(DBL_MIN, double: 1, default: 0) &&
               _Generic(LDBL_MIN, long double: 1, default: 0), "constant types");
_Static_assert(sizeof(long double) == sizeof(uint64_t), "guest long double ABI");

static volatile union { float value; uint32_t bits; } singles[] = {
    { FLT_TRUE_MIN }, { FLT_MIN }, { FLT_EPSILON }, { FLT_MAX }
};
static volatile union { double value; uint64_t bits; } doubles[] = {
    { DBL_TRUE_MIN }, { DBL_MIN }, { DBL_EPSILON }, { DBL_MAX }
};
static volatile union { long double value; uint64_t bits; } extended[] = {
    { LDBL_TRUE_MIN }, { LDBL_MIN }, { LDBL_EPSILON }, { LDBL_MAX }
};

static void classification(void) {
    volatile float values[] = { NAN, -INFINITY, -0.0F, FLT_TRUE_MIN, FLT_MIN };
    const int classes[] = { FP_NAN, FP_INFINITE, FP_ZERO, FP_SUBNORMAL, FP_NORMAL };
    unsigned cursor = 0;
    for (unsigned i = 0; i < 5; ++i) {
        if (fpclassify(values[cursor++]) != classes[i] || cursor != i + 1) _Exit(98);
    }
    if (!isnan(values[0]) || !isinf(values[1]) || !signbit(values[2]) ||
        !isfinite(values[3]) || isnormal(values[3]) || !isnormal(values[4])) _Exit(97);

    volatile double huge = HUGE_VAL, tiny = DBL_TRUE_MIN;
    volatile long double zero = 0.0L, negative = -LDBL_TRUE_MIN;
    if (fpclassify(tiny) != FP_SUBNORMAL || fpclassify(negative) != FP_SUBNORMAL ||
        signbit(zero) || !isgreaterequal(zero, values[2]) || !islessequal(zero, values[2]) ||
        !isgreater(huge, tiny) || !isless(negative, tiny) || !islessgreater(negative, tiny)) _Exit(96);

    unsigned left = 0, right = 0;
    if (!isunordered(values[left++], values[right++]) || left != 1 || right != 1 ||
        isgreater(values[0], huge) || islessgreater(huge, values[0])) _Exit(95);
}

void _start(void) {
    classification();
    const uint32_t bits32[] = { 1, 0x00800000, 0x34000000, 0x7f7fffff };
    const uint64_t bits64[] = {
        1, UINT64_C(0x0010000000000000), UINT64_C(0x3cb0000000000000), UINT64_C(0x7fefffffffffffff)
    };
    for (unsigned i = 0; i < 4; ++i) {
        if (singles[i].bits != bits32[i] || doubles[i].bits != bits64[i] ||
            extended[i].bits != bits64[i]) _Exit(99);
    }
    write(1, "float-limits ok\n", 16);
    _Exit(0);
}

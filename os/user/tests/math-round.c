#include <errno.h>
#include <float.h>
#include <limits.h>
#include <math.h>
#include <stdlib.h>
#include <string.h>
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

#define CHECK_SPLIT(type, suffix, tiny) do { \
    type (*volatile split)(type, type *) = modf##suffix; \
    type whole, fraction; \
    if (split(-3.75, &whole) != -0.75 || whole != -3 || \
        split(2.5, &whole) != 0.5 || whole != 2) _Exit(95); \
    fraction = split(-4, &whole); \
    if (fraction != 0 || !signbit(fraction) || whole != -4) _Exit(94); \
    fraction = split(-0.0, &whole); \
    if (fraction != 0 || whole != 0 || !signbit(fraction) || !signbit(whole)) _Exit(93); \
    fraction = split(-INFINITY, &whole); \
    if (fraction != 0 || !signbit(fraction) || whole != -INFINITY) _Exit(92); \
    fraction = split(INFINITY, &whole); \
    if (fraction != 0 || signbit(fraction) || whole != INFINITY) _Exit(91); \
    if (split(-(tiny), &whole) != -(tiny) || whole != 0 || !signbit(whole)) _Exit(90); \
    if (!isnan(split(NAN, &whole)) || !isnan(whole)) _Exit(89); \
} while (0)

#define CHECK_EXPONENT(type, suffix, prefix) do { \
    type (*volatile decompose)(type, int *) = frexp##suffix; \
    int exponent = 99; \
    if (decompose(-12, &exponent) != -0.75 || exponent != 4 || \
        decompose(0.5, &exponent) != 0.5 || exponent != 0 || \
        decompose(prefix##_TRUE_MIN, &exponent) != 0.5 || \
        exponent != prefix##_MIN_EXP - prefix##_MANT_DIG + 1 || \
        decompose(-prefix##_MIN, &exponent) != -0.5 || exponent != prefix##_MIN_EXP || \
        decompose(prefix##_MIN - prefix##_TRUE_MIN, &exponent) != 1 - prefix##_EPSILON || \
        exponent != prefix##_MIN_EXP - 1 || \
        decompose(prefix##_MAX, &exponent) != 1 - prefix##_EPSILON / 2 || \
        exponent != prefix##_MAX_EXP) _Exit(87); \
    type zero = decompose(-0.0, &exponent); \
    if (zero != 0 || !signbit(zero) || exponent != 0 || \
        decompose(-INFINITY, &exponent) != -INFINITY || !isnan(decompose(NAN, &exponent))) _Exit(86); \
} while (0)

#define CHECK_SCALE(type, suffix, prefix) do { \
    type (*volatile scale)(type, int) = scalbn##suffix; \
    type (*volatile scale_long)(type, long) = scalbln##suffix; \
    type (*volatile binary)(type, int) = ldexp##suffix; \
    const type tiny = prefix##_TRUE_MIN; \
    const type minimum = prefix##_MIN; \
    errno = EINVAL; \
    if (binary(-0.75, 4) != -12 || scale_long(12, -4L) != 0.75 || \
        scale(tiny, prefix##_MANT_DIG - 1) != minimum || \
        binary(minimum, 1 - prefix##_MANT_DIG) != tiny || errno != EINVAL) _Exit(84); \
    if (scale(-INFINITY, INT_MIN) != -INFINITY || !isnan(scale(NAN, INT_MAX)) || \
        !signbit(scale_long(-0.0, LONG_MAX)) || errno != EINVAL) _Exit(83); \
    errno = 0; \
    type value = scale(-3 * tiny, -1); \
    if (value != -2 * tiny || errno != ERANGE) _Exit(82); \
    errno = 0; \
    value = binary(5 * tiny, -1); \
    if (value != 2 * tiny || errno != ERANGE) _Exit(81); \
    errno = 0; \
    value = scale_long(-tiny, LONG_MIN); \
    if (value != 0 || !signbit(value) || errno != ERANGE) _Exit(80); \
    errno = 0; \
    value = binary(prefix##_MAX, INT_MAX); \
    if (value != INFINITY || errno != ERANGE) _Exit(79); \
    value = scale(2 * minimum - tiny, -1); \
    if (value != minimum) _Exit(78); \
} while (0)

#define CHECK_NEIGHBOR(type, suffix, prefix) do { \
    type (*volatile after)(type, type) = nextafter##suffix; \
    type (*volatile toward)(type, long double) = nexttoward##suffix; \
    const type tiny = prefix##_TRUE_MIN; \
    errno = EINVAL; \
    if (after(1, INFINITY) != 1 + prefix##_EPSILON || \
        toward(-1, INFINITY) != -1 + prefix##_EPSILON / 2 || \
        after(INFINITY, 0) != prefix##_MAX || toward(-INFINITY, 0) != -prefix##_MAX || \
        !signbit(after(0.0, -0.0)) || signbit(toward(-0.0, 0.0L)) || \
        !isnan(after(NAN, 1)) || !isnan(toward(1, NAN)) || errno != EINVAL) _Exit(77); \
    if (after(INFINITY, INFINITY) != INFINITY || errno != EINVAL) _Exit(76); \
    errno = 0; \
    if (after(0, -1) != -tiny || errno != ERANGE) _Exit(75); \
    errno = 0; \
    type zero = toward(-tiny, 1); \
    if (zero != 0 || !signbit(zero) || errno != ERANGE) _Exit(74); \
    errno = 0; \
    if (after(prefix##_MIN, 0) != prefix##_MIN - tiny || errno != ERANGE) _Exit(73); \
    errno = 0; \
    if (toward(-prefix##_MAX, -INFINITY) != -INFINITY || errno != ERANGE) _Exit(72); \
} while (0)

#define CHECK_REMAINDER(type, suffix, prefix) do { \
    type (*volatile modulus)(type, type) = fmod##suffix; \
    type (*volatile rem)(type, type) = remainder##suffix; \
    type (*volatile with_quotient)(type, type, int *) = remquo##suffix; \
    const type tiny = prefix##_TRUE_MIN; \
    int q = 99; \
    errno = EINVAL; \
    if (modulus(-7, 4) != -3 || rem(-7, 4) != 1 || rem(1.75, 2) != -0.25 || \
        rem(10, -4) != 2 || rem(14, 4) != -2 || rem(1, 2) != 1) _Exit(70); \
    if (with_quotient(11, -4, &q) != -1 || q != -3 || \
        with_quotient(30, 4, &q) != -2 || q != 0 || \
        with_quotient(0x1p100, 3, &q) != 1 || q != 5) _Exit(69); \
    if (modulus(7 * tiny, 4 * tiny) != 3 * tiny || \
        with_quotient(7 * tiny, 4 * tiny, &q) != -tiny || q != 2 || \
        with_quotient(-prefix##_MAX, tiny, &q) != 0 || q != 0) _Exit(68); \
    type zero = rem(-8, -4); \
    type equal = with_quotient(-4, 4, &q); \
    if (equal != 0 || !signbit(equal) || q != -1) _Exit(62); \
    if (zero != 0 || !signbit(zero) || !signbit(modulus(-0.0, 4)) || \
        with_quotient(-23, INFINITY, &q) != -23 || q != 0 || errno != EINVAL) _Exit(67); \
    if (!isnan(modulus(NAN, 0)) || !isnan(with_quotient(INFINITY, NAN, &q)) || errno != EINVAL) _Exit(66); \
    errno = 0; \
    if (!isnan(modulus(1, -0.0)) || errno != EDOM) _Exit(65); \
    errno = 0; \
    if (!isnan(rem(INFINITY, 2)) || errno != EDOM) _Exit(64); \
    errno = 0; \
    if (!isnan(with_quotient(1, 0, &q)) || errno != EDOM) _Exit(63); \
} while (0)

#define CHECK_ROOT_FUSED(type, suffix, prefix) do { \
    type (*volatile root)(type) = sqrt##suffix; \
    type (*volatile fused)(type, type, type) = fma##suffix; \
    const type eps = prefix##_EPSILON; \
    errno = EINVAL; \
    if (root(4) != 2 || root(INFINITY) != INFINITY || !signbit(root(-0.0)) || \
        !isnan(root(NAN)) || errno != EINVAL) _Exit(61); \
    if (fused(1 + eps, 1 - eps, -1) != -eps * eps || \
        fused(prefix##_MAX, 2, -prefix##_MAX) != prefix##_MAX || \
        fused(prefix##_TRUE_MIN, 1, prefix##_TRUE_MIN) != 2 * prefix##_TRUE_MIN || \
        fused(INFINITY, 2, INFINITY) != INFINITY || \
        !isnan(fused(INFINITY, 0, NAN)) || errno != EINVAL) _Exit(60); \
    errno = 0; \
    if (!isnan(root(-1)) || errno != EDOM) _Exit(59); \
    errno = 0; \
    if (!isnan(root(-INFINITY)) || errno != EDOM) _Exit(58); \
    errno = 0; \
    if (!isnan(fused(-INFINITY, 2, INFINITY)) || errno != EDOM) _Exit(57); \
    errno = 0; \
    if (!isnan(fused(0, INFINITY, 1)) || errno != EDOM) _Exit(56); \
    errno = 0; \
    if (fused(-prefix##_MAX, 2, 0) != -INFINITY || errno != ERANGE) _Exit(55); \
} while (0)

#define CHECK_EXP_LOG(type, suffix, prefix) do { \
    type (*volatile e)(type) = exp##suffix; \
    type (*volatile two)(type) = exp2##suffix; \
    type (*volatile em1)(type) = expm1##suffix; \
    type (*volatile ln)(type) = log##suffix; \
    type (*volatile lg2)(type) = log2##suffix; \
    type (*volatile lg10)(type) = log10##suffix; \
    type (*volatile ln1p)(type) = log1p##suffix; \
    const type eps = prefix##_EPSILON; \
    const type tiny = prefix##_TRUE_MIN; \
    const int tiny_exponent = prefix##_MIN_EXP - prefix##_MANT_DIG; \
    errno = EINVAL; \
    if (e(-0.0) != 1 || two(-4) != 0.0625 || two(tiny_exponent) != tiny || \
        !(fabs##suffix(e(1) - (type)M_E) <= 4 * eps) || \
        !(fabs##suffix(em1(1) - (type)0x1.b7e151628aed3p+0) <= 4 * eps)) _Exit(53); \
    if (ln(1) != 0 || lg2(tiny) != tiny_exponent || lg2(8) != 3 || \
        !(fabs##suffix(lg10(100) - 2) <= 4 * eps) || \
        !(fabs##suffix(ln(2) - (type)M_LN2) <= eps) || \
        !(fabs##suffix(ln1p(1) - (type)M_LN2) <= eps)) _Exit(52); \
    if (em1(tiny) != tiny || ln1p(-tiny) != -tiny || \
        em1(eps / 8) <= 0 || ln1p(-eps / 8) >= 0 || \
        !signbit(em1(-0.0)) || !signbit(ln1p(-0.0)) || \
        e(-INFINITY) != 0 || two(INFINITY) != INFINITY || \
        em1(-INFINITY) != -1 || ln(INFINITY) != INFINITY || \
        !isnan(ln1p(NAN)) || errno != EINVAL) _Exit(51); \
    errno = 0; \
    if (e(prefix##_MAX) != INFINITY || errno != ERANGE) _Exit(50); \
    errno = 0; \
    if (two(tiny_exponent - 2) != 0 || errno != ERANGE) _Exit(49); \
    errno = 0; \
    if (em1(prefix##_MAX) != INFINITY || errno != ERANGE) _Exit(48); \
    errno = 0; \
    if (ln(-0.0) != -INFINITY || errno != ERANGE) _Exit(47); \
    errno = 0; \
    if (!isnan(lg2(-1)) || errno != EDOM) _Exit(46); \
    errno = 0; \
    if (lg10(0) != -INFINITY || errno != ERANGE) _Exit(45); \
    errno = 0; \
    if (ln1p(-1) != -INFINITY || errno != ERANGE) _Exit(44); \
    errno = 0; \
    if (!isnan(ln1p(-2)) || errno != EDOM) _Exit(43); \
} while (0)

#define CHECK_POWER(type, suffix, prefix) do { \
    type (*volatile power)(type, type) = pow##suffix; \
    type (*volatile hypotenuse)(type, type) = hypot##suffix; \
    type (*volatile cube)(type) = cbrt##suffix; \
    const type large = ldexp##suffix(1, prefix##_MAX_EXP - 4); \
    const type tiny = prefix##_TRUE_MIN; \
    errno = EINVAL; \
    if (power(-2, 3) != -8 || power(-2, 4) != 16 || power(-2, -3) != -0.125 || \
        power(NAN, 0) != 1 || power(1, NAN) != 1 || power(-1, INFINITY) != 1 || \
        !isnan(power(2, NAN)) || power(0.5, INFINITY) != 0 || \
        power(-INFINITY, 0.5) != INFINITY || errno != EINVAL) _Exit(42); \
    type zero = power(-0.0, 3); \
    if (zero != 0 || !signbit(zero) || signbit(power(-0.0, 4)) || \
        !signbit(power(-INFINITY, -3)) || errno != EINVAL) _Exit(41); \
    if (hypotenuse(3, -4) != 5 || hypotenuse(3 * large, 4 * large) != 5 * large || \
        hypotenuse(3 * tiny, 4 * tiny) != 5 * tiny || hypotenuse(NAN, -INFINITY) != INFINITY || \
        signbit(hypotenuse(-0.0, -0.0)) || !isnan(hypotenuse(NAN, 1)) || errno != EINVAL) _Exit(40); \
    if (!(fabs##suffix(cube(-27) + 3) <= 4 * prefix##_EPSILON) || \
        cube(-INFINITY) != -INFINITY || !signbit(cube(-0.0)) || \
        !isnan(cube(NAN)) || errno != EINVAL) _Exit(39); \
    errno = 0; \
    if (!isnan(power(-2, 0.5)) || errno != EDOM) _Exit(38); \
    errno = 0; \
    if (power(-0.0, -3) != -INFINITY || errno != ERANGE) _Exit(37); \
    errno = 0; \
    if (power(-0.0, -0.5) != INFINITY || errno != ERANGE) _Exit(36); \
    errno = 0; \
    if (power(-2, 2 * prefix##_MAX_EXP + 1) != -INFINITY || errno != ERANGE) _Exit(35); \
    errno = 0; \
    zero = power(-2, -2 * prefix##_MAX_EXP - 1); \
    if (zero != 0 || !signbit(zero) || errno != ERANGE) _Exit(34); \
    errno = 0; \
    if (hypotenuse(prefix##_MAX, prefix##_MAX) != INFINITY || errno != ERANGE) _Exit(33); \
} while (0)

#define CHECK_TRIG(type, suffix, prefix) do { \
    type (*volatile sine)(type) = sin##suffix; \
    type (*volatile cosine)(type) = cos##suffix; \
    type (*volatile tangent)(type) = tan##suffix; \
    type (*volatile arcsine)(type) = asin##suffix; \
    type (*volatile arccosine)(type) = acos##suffix; \
    type (*volatile arctangent)(type) = atan##suffix; \
    type (*volatile angle)(type, type) = atan2##suffix; \
    const type pi = (type)M_PI; \
    const type tolerance = 8 * prefix##_EPSILON; \
    errno = EINVAL; \
    if (!signbit(sine(-0.0)) || cosine(-0.0) != 1 || !signbit(tangent(-0.0)) || \
        !signbit(arcsine(-0.0)) || arccosine(1) != 0 || !signbit(arctangent(-0.0)) || \
        sine(prefix##_TRUE_MIN) != prefix##_TRUE_MIN || errno != EINVAL) _Exit(32); \
    if (!(fabs##suffix(sine(0x1p80) - (type)-0x1.b7727fa80ca37p-1) <= tolerance) || \
        !(fabs##suffix(cosine(0x1p80) - (type)0x1.06bc5dfae2da3p-1) <= tolerance) || \
        !(fabs##suffix(tangent(0x1p80) - (type)-0x1.ac2e5a4f666cbp+0) <= tolerance)) _Exit(31); \
    if (!(fabs##suffix(arcsine(1) - pi / 2) <= tolerance) || \
        !(fabs##suffix(arccosine(-1) - pi) <= tolerance) || \
        !(fabs##suffix(arctangent(-INFINITY) + pi / 2) <= tolerance)) _Exit(30); \
    if (!(fabs##suffix(angle(1, 1) - pi / 4) <= tolerance) || \
        !(fabs##suffix(angle(1, -1) - 3 * pi / 4) <= tolerance) || \
        !(fabs##suffix(angle(-1, -1) + 3 * pi / 4) <= tolerance) || \
        !(fabs##suffix(angle(-1, 1) + pi / 4) <= tolerance) || \
        !(fabs##suffix(angle(-INFINITY, -INFINITY) + 3 * pi / 4) <= tolerance)) _Exit(29); \
    type zero = angle(-0.0, +0.0); \
    if (zero != 0 || !signbit(zero) || angle(-0.0, -0.0) != -pi || \
        angle(+0.0, -0.0) != pi || !signbit(angle(-1, INFINITY)) || \
        !isnan(angle(NAN, 1)) || !isnan(tangent(NAN)) || errno != EINVAL) _Exit(28); \
    errno = 0; \
    if (!isnan(sine(INFINITY)) || errno != EDOM) _Exit(27); \
    errno = 0; \
    if (!isnan(cosine(-INFINITY)) || errno != EDOM) _Exit(26); \
    errno = 0; \
    if (!isnan(tangent(INFINITY)) || errno != EDOM) _Exit(25); \
    errno = 0; \
    if (!isnan(arcsine(-2)) || errno != EDOM) _Exit(24); \
    errno = 0; \
    if (!isnan(arccosine(INFINITY)) || errno != EDOM) _Exit(23); \
    errno = 0; \
    zero = angle(-prefix##_TRUE_MIN, prefix##_MAX); \
    if (zero != 0 || !signbit(zero) || errno != ERANGE) _Exit(22); \
} while (0)

#define CHECK_HYPERBOLIC(type, suffix, prefix, near_pole) do { \
    type (*volatile sh)(type) = sinh##suffix; \
    type (*volatile ch)(type) = cosh##suffix; \
    type (*volatile th)(type) = tanh##suffix; \
    type (*volatile ash)(type) = asinh##suffix; \
    type (*volatile ach)(type) = acosh##suffix; \
    type (*volatile ath)(type) = atanh##suffix; \
    const type eps = prefix##_EPSILON; \
    const type tiny = prefix##_TRUE_MIN; \
    errno = EINVAL; \
    if (!(fabs##suffix(sh(1) - (type)0x1.2cd9fc44eb982p+0) <= 4 * eps) || \
        !(fabs##suffix(ch(1) - (type)0x1.8b07551d9f550p+0) <= 4 * eps) || \
        !(fabs##suffix(th(1) - (type)0x1.85efab514f394p-1) <= 4 * eps) || \
        !(fabs##suffix(ash(1) - (type)0x1.c34366179d427p-1) <= 4 * eps) || \
        !(fabs##suffix(ach(2) - (type)0x1.5124271980434p+0) <= 4 * eps) || \
        !(fabs##suffix(ath(-0.5) + (type)0x1.193ea7aad030ap-1) <= 4 * eps) || \
        !(fabs##suffix(ath(1 - eps / 2) - (type)(near_pole)) <= 32 * eps)) _Exit(21); \
    type large = log##suffix(prefix##_MAX) + 0.25; \
    if (!isfinite(sh(large)) || !isfinite(ch(large)) || errno != EINVAL) _Exit(13); \
    if (!signbit(sh(-0.0)) || ch(-0.0) != 1 || !signbit(th(-0.0)) || \
        !signbit(ash(-0.0)) || ach(1) != 0 || !signbit(ath(-0.0)) || \
        ath(-tiny) != -tiny || ash(tiny) != tiny || th(tiny) != tiny || \
        sh(-INFINITY) != -INFINITY || ch(-INFINITY) != INFINITY || \
        th(-INFINITY) != -1 || ash(INFINITY) != INFINITY || ach(INFINITY) != INFINITY || \
        !isnan(ath(NAN)) || errno != EINVAL) _Exit(20); \
    errno = 0; \
    if (sh(-prefix##_MAX) != -INFINITY || errno != ERANGE) _Exit(19); \
    errno = 0; \
    if (ch(prefix##_MAX) != INFINITY || errno != ERANGE) _Exit(18); \
    errno = 0; \
    if (!isnan(ach(1 - eps / 2)) || errno != EDOM) _Exit(17); \
    errno = 0; \
    if (ath(-1) != -INFINITY || errno != ERANGE) _Exit(16); \
    errno = 0; \
    if (ath(1) != INFINITY || errno != ERANGE) _Exit(15); \
    errno = 0; \
    if (!isnan(ath(1 + eps)) || errno != EDOM) _Exit(14); \
} while (0)

#define CHECK_INTEGER_ROUNDING(type, suffix, prefix) do { \
    type (*volatile ties_even)(type) = rint##suffix; \
    type (*volatile nearby)(type) = nearbyint##suffix; \
    long (*volatile to_long_even)(type) = lrint##suffix; \
    long (*volatile to_long_away)(type) = lround##suffix; \
    long long (*volatile to_wide_even)(type) = llrint##suffix; \
    long long (*volatile to_wide_away)(type) = llround##suffix; \
    errno = EINVAL; \
    if (ties_even(2.5) != 2 || ties_even(3.5) != 4 || nearby(-2.5) != -2 || \
        nearby(-3.5) != -4 || !signbit(nearby(-prefix##_TRUE_MIN)) || \
        !signbit(ties_even(-0.5)) || ties_even(-INFINITY) != -INFINITY || \
        !isnan(nearby(NAN)) || errno != EINVAL) _Exit(12); \
    if (to_long_even(-2.5) != -2 || to_long_away(-2.5) != -3 || \
        to_wide_even(2.5) != 2 || to_wide_away(2.5) != 3 || \
        to_long_even(-0x1p31) != LONG_MIN || to_long_away(-0x1p31) != LONG_MIN || \
        to_wide_even(-0x1p63) != LLONG_MIN || to_wide_away(-0x1p63) != LLONG_MIN) _Exit(11); \
    type largest = nextafter##suffix(0x1p63, 0); \
    long long expected = LLONG_MAX - ((1LL << (63 - prefix##_MANT_DIG)) - 1); \
    if (to_wide_even(largest) != expected || to_wide_away(largest) != expected || \
        errno != EINVAL) _Exit(10); \
    errno = 0; \
    (void)to_long_even(0x1p31); \
    if (errno != EDOM) _Exit(9); \
    errno = 0; \
    (void)to_long_away(INFINITY); \
    if (errno != EDOM) _Exit(8); \
    errno = 0; \
    (void)to_wide_even(NAN); \
    if (errno != EDOM) _Exit(7); \
    errno = 0; \
    (void)to_wide_away(0x1p63); \
    if (errno != EDOM) _Exit(6); \
    errno = 0; \
    (void)to_wide_even(nextafter##suffix(-0x1p63, -INFINITY)); \
    if (errno != EDOM) _Exit(5); \
} while (0)

#define CHECK_EXPONENT_DIFFERENCE(type, suffix, prefix) do { \
    int (*volatile integer_exp)(type) = ilogb##suffix; \
    type (*volatile float_exp)(type) = logb##suffix; \
    type (*volatile dim)(type, type) = fdim##suffix; \
    const type tiny = prefix##_TRUE_MIN; \
    const int tiny_exponent = prefix##_MIN_EXP - prefix##_MANT_DIG; \
    errno = EINVAL; \
    if (integer_exp(-7) != 2 || float_exp(-7) != 2 || \
        integer_exp(-tiny) != tiny_exponent || float_exp(3 * tiny) != tiny_exponent + 1 || \
        integer_exp(prefix##_MAX) != prefix##_MAX_EXP - 1 || \
        float_exp(prefix##_MIN) != prefix##_MIN_EXP - 1 || \
        !isnan(float_exp(NAN)) || float_exp(-INFINITY) != INFINITY || errno != EINVAL) _Exit(100); \
    if (dim(-2, -5) != 3 || dim(3 * tiny, tiny) != 2 * tiny || \
        dim(2, 4) != 0 || signbit(dim(-0.0, 0.0)) || \
        dim(-INFINITY, -INFINITY) != 0 || dim(INFINITY, 2) != INFINITY || \
        !isnan(dim(INFINITY, NAN)) || errno != EINVAL) _Exit(101); \
    errno = 0; \
    if (float_exp(-0.0) != -INFINITY || errno != ERANGE) _Exit(102); \
    errno = 0; \
    if (integer_exp(0.0) != FP_ILOGB0 || errno != EDOM) _Exit(103); \
    errno = 0; \
    if (integer_exp(NAN) != FP_ILOGBNAN || errno != EDOM) _Exit(104); \
    errno = 0; \
    if (integer_exp(-INFINITY) != INT_MAX || errno != EDOM) _Exit(105); \
    errno = 0; \
    if (dim(prefix##_MAX, -prefix##_MAX) != INFINITY || errno != ERANGE) _Exit(106); \
} while (0)

#define CHECK_SPECIAL(type, suffix, prefix) do { \
    type (*volatile error_fn)(type) = erf##suffix; \
    type (*volatile complement)(type) = erfc##suffix; \
    type (*volatile gamma_fn)(type) = tgamma##suffix; \
    const type eps = prefix##_EPSILON; \
    const type tail = (type)0x1.c74fc41217dfcp-97; \
    errno = EINVAL; \
    type zero = error_fn(-0.0); \
    if (zero != 0 || !signbit(zero) || error_fn(INFINITY) != 1 || error_fn(-INFINITY) != -1 || \
        complement(0) != 1 || complement(INFINITY) != 0 || complement(-INFINITY) != 2 || \
        !isnan(error_fn(NAN)) || !isnan(complement(NAN)) || errno != EINVAL) _Exit(107); \
    if (!(fabs##suffix(error_fn(1) - (type)0x1.af767a741088bp-1) <= 4 * eps) || \
        !(fabs##suffix(complement(8) - tail) <= 8 * eps * tail)) _Exit(108); \
    if (gamma_fn(1) != 1 || gamma_fn(5) != 24 || gamma_fn(INFINITY) != INFINITY || \
        !isnan(gamma_fn(NAN)) || !(fabs##suffix(gamma_fn(0.5) - (type)0x1.c5bf891b4ef6ap+0) <= 12 * eps) || \
        !(fabs##suffix(gamma_fn(-0.5) + (type)0x1.c5bf891b4ef6bp+1) <= 16 * eps) || \
        errno != EINVAL) _Exit(109); \
    errno = 0; \
    if (complement(100) != 0 || errno != ERANGE) _Exit(110); \
    errno = 0; \
    if (!isnan(gamma_fn(-2)) || errno != EDOM) _Exit(111); \
    errno = 0; \
    if (!isnan(gamma_fn(-INFINITY)) || errno != EDOM) _Exit(112); \
    errno = 0; \
    if (gamma_fn(-0.0) != -INFINITY || errno != ERANGE) _Exit(113); \
    errno = 0; \
    if (gamma_fn(0.0) != INFINITY || errno != ERANGE) _Exit(114); \
    errno = 0; \
    if (gamma_fn(prefix##_MAX) != INFINITY || errno != ERANGE) _Exit(115); \
    errno = 0; \
    zero = gamma_fn(-400.5); \
    if (zero != 0 || !signbit(zero) || errno != ERANGE) _Exit(116); \
} while (0)

#define CHECK_LOG_GAMMA(type, suffix, prefix, parse) do { \
    type (*volatile log_gamma)(type) = lgamma##suffix; \
    type (*volatile make_nan)(const char *) = nan##suffix; \
    const type eps = prefix##_EPSILON; \
    errno = EINVAL; \
    type value = log_gamma(-0.5); \
    if (!(fabs##suffix(value - (type)0x1.43f89a3f0edd4p+0) <= 8 * eps) || signgam != -1) _Exit(117); \
    value = log_gamma(-1.5); \
    if (!(fabs##suffix(value - (type)0x1.b858151820f88p-1) <= 8 * eps) || signgam != 1) _Exit(118); \
    value = log_gamma(200); \
    if (!(fabs##suffix(value - (type)0x1.acf7827e2ba8fp+9) <= 4096 * eps) || signgam != 1) _Exit(119); \
    value = log_gamma(2); \
    if (value != 0 || signbit(value) || log_gamma(-INFINITY) != INFINITY || \
        log_gamma(INFINITY) != INFINITY || signgam != 1 || !isnan(log_gamma(NAN)) || \
        errno != EINVAL) _Exit(120); \
    type tagged = make_nan("sample_42"); \
    type parsed = parse("NaN(sample_42)", 0); \
    type empty = make_nan(""); \
    type invalid = make_nan("invalid-tag"); \
    if (!isnan(tagged) || memcmp(&tagged, &parsed, sizeof(type)) || \
        memcmp(&empty, &parsed, sizeof(type)) || memcmp(&invalid, &parsed, sizeof(type)) || \
        errno != EINVAL) _Exit(121); \
    errno = 0; \
    if (log_gamma(-2) != INFINITY || errno != ERANGE) _Exit(122); \
    errno = 0; \
    if (log_gamma(-0.0) != INFINITY || errno != ERANGE || signgam != -1) _Exit(123); \
    errno = 0; \
    if (log_gamma(prefix##_MAX) != INFINITY || errno != ERANGE) _Exit(124); \
} while (0)

void _start(void) {
    CHECK_LOG_GAMMA(float, f, FLT, strtof);
    CHECK_LOG_GAMMA(double, , DBL, strtod);
    CHECK_LOG_GAMMA(long double, l, LDBL, strtold);
    CHECK_SPECIAL(float, f, FLT);
    CHECK_SPECIAL(double, , DBL);
    CHECK_SPECIAL(long double, l, LDBL);
    CHECK_EXPONENT_DIFFERENCE(float, f, FLT);
    CHECK_EXPONENT_DIFFERENCE(double, , DBL);
    CHECK_EXPONENT_DIFFERENCE(long double, l, LDBL);
    CHECK_INTEGER_ROUNDING(float, f, FLT);
    CHECK_INTEGER_ROUNDING(double, , DBL);
    CHECK_INTEGER_ROUNDING(long double, l, LDBL);
    long (*volatile even_boundary)(double) = lrint;
    long (*volatile away_boundary)(double) = lround;
    errno = 0;
    if (even_boundary(-2147483648.5) != LONG_MIN || errno) _Exit(4);
    if (away_boundary(2147483647.25) != LONG_MAX || errno) _Exit(3);
    (void)away_boundary(-2147483648.5);
    if (errno != EDOM) _Exit(2);
    CHECK_HYPERBOLIC(float, f, FLT, 0x1.1542456b37d43p+3);
    CHECK_HYPERBOLIC(double, , DBL, 0x1.2b708872320e2p+4);
    CHECK_HYPERBOLIC(long double, l, LDBL, 0x1.2b708872320e2p+4);
    CHECK_TRIG(float, f, FLT);
    CHECK_TRIG(double, , DBL);
    CHECK_TRIG(long double, l, LDBL);
    CHECK_POWER(float, f, FLT);
    CHECK_POWER(double, , DBL);
    CHECK_POWER(long double, l, LDBL);
    CHECK_EXP_LOG(float, f, FLT);
    CHECK_EXP_LOG(double, , DBL);
    CHECK_EXP_LOG(long double, l, LDBL);
    CHECK_ROOT_FUSED(float, f, FLT);
    CHECK_ROOT_FUSED(double, , DBL);
    CHECK_ROOT_FUSED(long double, l, LDBL);
    float (*volatile root32)(float) = sqrtf;
    double (*volatile root64)(double) = sqrt;
    if (root32(2 * FLT_TRUE_MIN) != 0x1p-74f || root64(DBL_TRUE_MIN) != 0x1p-537) _Exit(54);
    CHECK_REMAINDER(float, f, FLT);
    CHECK_REMAINDER(double, , DBL);
    CHECK_REMAINDER(long double, l, LDBL);
    CHECK_NEIGHBOR(float, f, FLT);
    CHECK_NEIGHBOR(double, , DBL);
    CHECK_NEIGHBOR(long double, l, LDBL);
    float (*volatile toward_float)(float, long double) = nexttowardf;
    if (toward_float(1, 0x1.0000000000001p0L) != 1 + FLT_EPSILON ||
        toward_float(1, 0x1.fffffffffffffp-1L) != 1 - FLT_EPSILON / 2) _Exit(71);
    CHECK_SCALE(float, f, FLT);
    CHECK_SCALE(double, , DBL);
    CHECK_SCALE(long double, l, LDBL);
    volatile float f = -1.75f;
    volatile double d = 2.5;
    if (__builtin_ceilf(f) != -1 || __builtin_floorf(f) != -2 ||
        __builtin_truncf(f) != -1 || __builtin_roundf(f) != -2 ||
        __builtin_ceil(d) != 3 || __builtin_floor(d) != 2 ||
        __builtin_trunc(d) != 2 || __builtin_round(d) != 3) _Exit(98);
    if (__builtin_fminf(f, 1.0f) != f || __builtin_fmaxf(f, 1.0f) != 1.0f ||
        __builtin_fmin(d, -1.0) != -1.0 || __builtin_fmax(d, -1.0) != d) _Exit(96);
    float whole32;
    double whole64;
    if (__builtin_modff(f, &whole32) != -0.75f || whole32 != -1 ||
        __builtin_modf(d, &whole64) != 0.5 || whole64 != 2) _Exit(88);
    int exponent;
    if (__builtin_frexpf(f, &exponent) != -0.875f || exponent != 1 ||
        __builtin_frexp(d, &exponent) != 0.625 || exponent != 2) _Exit(85);
    CHECK_EXPONENT(float, f, FLT);
    CHECK_EXPONENT(double, , DBL);
    CHECK_EXPONENT(long double, l, LDBL);
    CHECK_SPLIT(float, f, FLT_TRUE_MIN);
    CHECK_SPLIT(double, , DBL_TRUE_MIN);
    CHECK_SPLIT(long double, l, LDBL_TRUE_MIN);
    CHECK_FAMILY(float, f);
    CHECK_FAMILY(double, );
    CHECK_FAMILY(long double, l);
    write(1, "math-round ok\n", 14);
    _Exit(0);
}

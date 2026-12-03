#include <errno.h>
#include <fenv.h>
#include <float.h>
#include <math.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

#pragma STDC FENV_ACCESS ON

#define CHECK(condition) do { \
    if (!(condition)) { dprintf(2, "fenv line %d errno %d\n", __LINE__, errno); _Exit(1); } \
} while (0)

static volatile double even = 0x1p53;
static volatile double odd = 0x1.0000000000001p53;
static volatile double half_step = 1.0;
static volatile double zero;

void _start(void)
{
    fenv_t original, held;
    fexcept_t flags = (fexcept_t)-1;
    memset(&original, 0xA5, sizeof(original));
    memset(&held, 0x5A, sizeof(held));

    errno = EAGAIN;
    CHECK(FLT_ROUNDS == 1 && fegetround() == FE_TONEAREST);
    CHECK(fesetround(FE_TONEAREST) == 0 && fesetround(123) != 0);
    CHECK(fegetround() == FE_TONEAREST);
    CHECK(fegetenv(&original) == 0 && feholdexcept(&held) == 0);
    CHECK(fesetenv(&original) == 0 && feupdateenv(&held) == 0);
    CHECK(fesetenv(FE_DFL_ENV) == 0 && feupdateenv(FE_DFL_ENV) == 0);

    CHECK(even + half_step == 0x1p53);
    CHECK(odd + half_step == 0x1.0000000000002p53);
    CHECK(rint(2.5) == 2.0 && nearbyint(-3.5) == -4.0);
    CHECK(isinf(half_step / zero));
    CHECK(FE_ALL_EXCEPT == 0 && fetestexcept(FE_ALL_EXCEPT) == 0);
    CHECK(fegetexceptflag(&flags, FE_ALL_EXCEPT) == 0 && flags == 0);
    CHECK(fesetexceptflag(&flags, FE_ALL_EXCEPT) == 0);
    CHECK(feclearexcept(FE_ALL_EXCEPT) == 0 && feraiseexcept(FE_ALL_EXCEPT) == 0);
    CHECK(feraiseexcept(1) != 0 && feclearexcept(1) != 0);
    CHECK(fesetenv(&original) == 0 && fegetround() == FE_TONEAREST && errno == EAGAIN);

    CHECK(write(1, "fenv ok\n", 8) == 8);
    _Exit(0);
}

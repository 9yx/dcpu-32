#ifndef _DCPU32_FENV_H
#define _DCPU32_FENV_H

typedef struct {
    unsigned int __state;
} fenv_t;

typedef unsigned int fexcept_t;

#define FE_TONEAREST 0
#define FE_ALL_EXCEPT 0

#ifdef __cplusplus
extern "C" {
#endif

extern const fenv_t __dcpu32_default_fenv;
#define FE_DFL_ENV (&__dcpu32_default_fenv)

int feclearexcept(int excepts);
int fegetenv(fenv_t *env);
int fegetexceptflag(fexcept_t *flags, int excepts);
int fegetround(void);
int feholdexcept(fenv_t *env);
int feraiseexcept(int excepts);
int fesetenv(const fenv_t *env);
int fesetexceptflag(const fexcept_t *flags, int excepts);
int fesetround(int rounding);
int fetestexcept(int excepts);
int feupdateenv(const fenv_t *env);

#ifdef __cplusplus
}
#endif

#endif

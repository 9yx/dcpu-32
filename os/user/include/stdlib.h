#ifndef _DCPU32_STDLIB_H
#define _DCPU32_STDLIB_H

#include <sys/types.h>
#include <sys/wait.h>
#include <wchar.h>

#define MB_CUR_MAX (__dcpu_mb_cur_max())

#define RAND_MAX 2147483647

#define EXIT_SUCCESS 0
#define EXIT_FAILURE 1

#ifdef __cplusplus
extern "C" {
#endif
size_t __dcpu_mb_cur_max(void);
void setkey(const char *key);
int rand(void);
void srand(unsigned seed);
long random(void);
void srandom(unsigned seed);
char *initstate(unsigned seed, char *state, size_t size);
char *setstate(char *state);
double drand48(void);
double erand48(unsigned short state[3]);
long lrand48(void);
long nrand48(unsigned short state[3]);
long mrand48(void);
long jrand48(unsigned short state[3]);
void srand48(long seed);
unsigned short *seed48(unsigned short seed[3]);
void lcong48(unsigned short params[7]);
int mblen(const char *s, size_t n);
int mbtowc(wchar_t *out, const char *s, size_t n);
int wctomb(char *out, wchar_t wc);
size_t mbstowcs(wchar_t *out, const char *s, size_t len);
size_t wcstombs(char *out, const wchar_t *ws, size_t len);
float strtof(const char *input, char **end);
double atof(const char *input);
double strtod(const char *input, char **end);
long double strtold(const char *input, char **end);
typedef struct { int quot, rem; } div_t;
typedef struct { long quot, rem; } ldiv_t;
typedef struct { long long quot, rem; } lldiv_t;
int abs(int value);
long labs(long value);
long long llabs(long long value);
div_t div(int numerator, int denominator);
ldiv_t ldiv(long numerator, long denominator);
lldiv_t lldiv(long long numerator, long long denominator);
int atoi(const char *input);
long atol(const char *input);
long long atoll(const char *input);
long a64l(const char *input);
char *l64a(long value);
long strtol(const char *input, char **end, int base);
long long strtoll(const char *input, char **end, int base);
unsigned long strtoul(const char *input, char **end, int base);
unsigned long long strtoull(const char *input, char **end, int base);
char *getenv(const char *name);
char *secure_getenv(const char *name);
int setenv(const char *name, const char *value, int overwrite);
int unsetenv(const char *name);
int putenv(char *string);
int getsubopt(char **optionp, char *const *keylistp, char **valuep);
int system(const char *command);
char *realpath(const char *path, char *resolved);
int mkstemp(char *path_template);
int posix_openpt(int flags);
int grantpt(int fd);
int unlockpt(int fd);
char *ptsname(int fd);
int ptsname_r(int fd, char *name, size_t namesize);
int mkostemp(char *path_template, int flags);
char *mkdtemp(char *path_template);
void qsort(void *base, size_t count, size_t width,
           int (*compare)(const void *, const void *));
void qsort_r(void *base, size_t count, size_t width,
             int (*compare)(const void *, const void *, void *), void *context);
void *bsearch(const void *key, const void *base, size_t count, size_t width,
              int (*compare)(const void *, const void *));
void *malloc(size_t size);
void *calloc(size_t count, size_t size);
void *realloc(void *address, size_t size);
void *reallocarray(void *address, size_t count, size_t size);
void *aligned_alloc(size_t alignment, size_t size);
int posix_memalign(void **out, size_t alignment, size_t size);
void free(void *address);
int atexit(void (*function)(void));
int at_quick_exit(void (*function)(void));
void quick_exit(int status) __attribute__((__noreturn__));
void abort(void) __attribute__((__noreturn__));
void exit(int status) __attribute__((__noreturn__));
void _Exit(int status) __attribute__((__noreturn__));
#ifdef __cplusplus
}
#endif

#endif

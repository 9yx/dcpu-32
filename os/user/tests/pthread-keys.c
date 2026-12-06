#include <errno.h>
#include <limits.h>
#include <locale.h>
#include <pthread.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>
#include <sys/wait.h>

static pthread_key_t key;
static int main_value, worker_value, calls, cleaned;

static void check(int ok) {
    if (!ok) _Exit(1);
}

static void cleanup(void *arg) {
    check(pthread_getspecific(key) == arg);
    cleaned = 1;
}

static void destroy(void *arg) {
    check(arg == &worker_value && pthread_getspecific(key) == 0 && cleaned);
    ++calls;
    check(pthread_setspecific(key, arg) == 0);
}

static void *worker(void *explicit_exit) {
    check(pthread_getspecific(key) == 0);
    check(pthread_setspecific(key, &worker_value) == 0);
    pthread_cleanup_push(cleanup, &worker_value);
    if (explicit_exit) pthread_exit(explicit_exit);
    pthread_cleanup_pop(1);
    return 0;
}

static void *locale_worker(void *argument) {
    locale_t locale = argument;
    check(uselocale(NULL) == LC_GLOBAL_LOCALE);
    check(uselocale(locale) == LC_GLOBAL_LOCALE);
    check(uselocale(NULL) == locale);
    return NULL;
}

static void check_thread_locales(void) {
    locale_t parent = newlocale(LC_ALL_MASK, "C", NULL);
    locale_t worker = duplocale(LC_GLOBAL_LOCALE);
    check(parent && worker && parent != worker);
    check(uselocale(parent) == LC_GLOBAL_LOCALE);
    pthread_t thread;
    check(pthread_create(&thread, NULL, locale_worker, worker) == 0);
    check(pthread_join(thread, NULL) == 0);
    check(uselocale(NULL) == parent);
    freelocale(worker);

    pid_t child = fork();
    check(child >= 0);
    if (child == 0) {
        check(uselocale(NULL) == parent);
        check(uselocale(LC_GLOBAL_LOCALE) == parent);
        _Exit(0);
    }
    int status;
    check(waitpid(child, &status, 0) == child && WIFEXITED(status) && WEXITSTATUS(status) == 0);
    check(uselocale(LC_GLOBAL_LOCALE) == parent);
    freelocale(parent);
}

static void *change_global_locale(void *unused) {
    (void)unused;
    check(setlocale(LC_CTYPE, "ru_RU.CP1251") != NULL);
    const char *name = getlocalename_l(LC_ALL, LC_GLOBAL_LOCALE);
    check(name && strstr(name, "LC_CTYPE=ru_RU.CP1251;") == name);
    return NULL;
}

static void check_global_locale_names(void) {
    check(setlocale(LC_ALL, "C") != NULL);
    check(setlocale(LC_CTYPE, "C.UTF-8") != NULL);
    const char *before = getlocalename_l(LC_ALL, LC_GLOBAL_LOCALE);
    check(before && strstr(before, "LC_CTYPE=C.UTF-8;") == before);

    pthread_t thread;
    check(pthread_create(&thread, NULL, change_global_locale, NULL) == 0);
    check(pthread_join(thread, NULL) == 0);
    if (strstr(before, "LC_CTYPE=C.UTF-8;") != before) _Exit(2);
    check(pthread_getspecific(key) == &main_value);

    locale_t local = newlocale(LC_ALL_MASK, "C", NULL);
    check(local && strcmp(getlocalename_l(LC_ALL, local), "C") == 0);
    check(strstr(before, "LC_CTYPE=C.UTF-8;") == before);
    freelocale(local);

    const char *after = getlocalename_l(LC_ALL, LC_GLOBAL_LOCALE);
    check(after && strstr(after, "LC_CTYPE=ru_RU.CP1251;") == after);
    errno = 0;
    check(getlocalename_l(-1, LC_GLOBAL_LOCALE) == NULL && errno == EINVAL);
    check(setlocale(LC_ALL, "C") != NULL);
}

void _start(void) {
    check_thread_locales();
    pthread_key_t keys[PTHREAD_KEYS_MAX], extra;
    check(sysconf(_SC_THREAD_KEYS_MAX) == PTHREAD_KEYS_MAX);
    check(sysconf(_SC_THREAD_DESTRUCTOR_ITERATIONS) == PTHREAD_DESTRUCTOR_ITERATIONS);
    check(pthread_key_create(&key, destroy) == 0);
    check(pthread_setspecific(key, &main_value) == 0);
    check_global_locale_names();
    for (int i = 0; i < 2; ++i) {
        pthread_t thread;
        void *arg = i ? &main_value : 0, *result;
        cleaned = calls = 0;
        check(pthread_create(&thread, 0, worker, arg) == 0);
        check(pthread_join(thread, &result) == 0 && result == arg);
        check(calls == PTHREAD_DESTRUCTOR_ITERATIONS && pthread_getspecific(key) == &main_value);
    }
    pid_t child = fork();
    check(child >= 0);
    if (child == 0) {
        check(pthread_getspecific(key) == &main_value);
        check(pthread_setspecific(key, &worker_value) == 0);
        check(pthread_key_delete(key) == 0);
        _Exit(0);
    }
    int status;
    check(waitpid(child, &status, 0) == child && WIFEXITED(status) && WEXITSTATUS(status) == 0);
    check(pthread_getspecific(key) == &main_value);
    check(pthread_key_delete(key) == 0 && calls == PTHREAD_DESTRUCTOR_ITERATIONS);
    pthread_key_t replacement;
    check(pthread_key_create(&replacement, 0) == 0);
    if (replacement == key) {
        write(2, "deleted key was reused\n", sizeof("deleted key was reused\n") - 1);
        _Exit(1);
    }
    check(pthread_getspecific(replacement) == 0);
    check(pthread_setspecific(replacement, &worker_value) == 0);
    check(pthread_getspecific(key) == 0);
    check(pthread_setspecific(key, &main_value) == EINVAL);
    check(pthread_key_delete(key) == EINVAL);
    check(pthread_getspecific(replacement) == &worker_value);
    check(pthread_key_delete(replacement) == 0);
    for (int i = 0; i < PTHREAD_KEYS_MAX; ++i) {
        check(pthread_key_create(&keys[i], 0) == 0);
        check(pthread_getspecific(keys[i]) == 0);
    }
    check(pthread_key_create(&extra, 0) == EAGAIN);
    for (int i = 0; i < PTHREAD_KEYS_MAX; ++i) check(pthread_key_delete(keys[i]) == 0);
    write(1, "keys ok\n", 8);
    _Exit(0);
}

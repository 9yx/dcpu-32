#include <dirent.h>
#include <errno.h>
#include <fcntl.h>
#include <fnmatch.h>
#include <glob.h>
#include <limits.h>
#include <locale.h>
#include <regex.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <unistd.h>
#include <wchar.h>

#define CHECK(condition) do { \
    if (!(condition)) { \
        static const char message[] = "collation check failed: " #condition "\n"; \
        write(2, message, sizeof message - 1); \
        _Exit(__LINE__); \
    } \
} while (0)

static int select_collation_name(const struct dirent *entry) {
    return strncmp(entry->d_name, "collation-", sizeof "collation-" - 1) == 0;
}

static void check_directory_order(const char *first, const char *second) {
    struct dirent **entries;
    CHECK(scandir("/tmp", &entries, select_collation_name, alphasort) == 2);
    CHECK(strcmp(entries[0]->d_name, first) == 0);
    CHECK(strcmp(entries[1]->d_name, second) == 0);
    const struct dirent *left = entries[0], *right = entries[1];
    errno = ERANGE;
    CHECK(alphasort(&left, &right) < 0 && errno == ERANGE);
    free(entries[0]);
    free(entries[1]);
    free(entries);
}

static void check_glob(locale_t unicode) {
    const char *const z = "/tmp/collation-z";
    const char *const umlaut = "/tmp/collation-ä";
    const char *const pattern = "/tmp/collation-*";
    int file = open(z, O_WRONLY | O_CREAT | O_EXCL, 0600);
    CHECK(file >= 0 && close(file) == 0);
    file = open(umlaut, O_WRONLY | O_CREAT | O_EXCL, 0600);
    CHECK(file >= 0 && close(file) == 0);

    glob_t sorted, original, unsorted;
    CHECK(glob(pattern, 0, NULL, &sorted) == 0);
    CHECK(sorted.gl_pathc == 2 && strcmp(sorted.gl_pathv[0], z) == 0);
    CHECK(glob(pattern, GLOB_NOSORT, NULL, &original) == 0 && original.gl_pathc == 2);
    check_directory_order("collation-z", "collation-ä");

    CHECK(uselocale(unicode) == LC_GLOBAL_LOCALE);
    check_directory_order("collation-ä", "collation-z");
    CHECK(glob(pattern, GLOB_APPEND, NULL, &sorted) == 0);
    CHECK(sorted.gl_pathc == 4 && sorted.gl_pathv[4] == NULL);
    CHECK(strcmp(sorted.gl_pathv[0], z) == 0 && strcmp(sorted.gl_pathv[1], umlaut) == 0);
    CHECK(strcmp(sorted.gl_pathv[2], umlaut) == 0 && strcmp(sorted.gl_pathv[3], z) == 0);
    CHECK(glob(pattern, GLOB_NOSORT, NULL, &unsorted) == 0 && unsorted.gl_pathc == 2);
    CHECK(strcmp(unsorted.gl_pathv[0], original.gl_pathv[0]) == 0);
    CHECK(strcmp(unsorted.gl_pathv[1], original.gl_pathv[1]) == 0);
    glob_t equivalent;
    CHECK(glob("/tmp/collation-[[=a=]]", 0, NULL, &equivalent) == 0);
    CHECK(equivalent.gl_pathc == 1 && strcmp(equivalent.gl_pathv[0], umlaut) == 0);
    globfree(&equivalent);
    CHECK(mkdir("/tmp/glob-ä", 0700) == 0);
    const char *const escaped_slash = "/tmp/glob-[[=a=]]\\/";
    CHECK(glob(escaped_slash, 0, NULL, &equivalent) == 0);
    CHECK(equivalent.gl_pathc == 1 && strcmp(equivalent.gl_pathv[0], "/tmp/glob-ä/") == 0);
    globfree(&equivalent);
    CHECK(glob(escaped_slash, GLOB_NOESCAPE, NULL, &equivalent) == GLOB_NOMATCH);
    globfree(&equivalent);
    CHECK(rmdir("/tmp/glob-ä") == 0);
    CHECK(uselocale(LC_GLOBAL_LOCALE) == unicode);
    globfree(&sorted);
    globfree(&original);
    globfree(&unsorted);
    CHECK(unlink(z) == 0 && unlink(umlaut) == 0);
}

static char long_directory[PATH_MAX + 1];
static int glob_errors;
static int abort_glob;

static int check_glob_error(const char *path, int error) {
    CHECK(error == ENAMETOOLONG);
    CHECK(strcmp(path, long_directory) == 0);
    ++glob_errors;
    return abort_glob;
}

static void check_glob_directory_error(void) {
    char pattern[PATH_MAX + 4];
    memcpy(long_directory, "/tmp", 4);
    memset(long_directory + 4, '/', PATH_MAX - 4);
    memcpy(pattern, long_directory, PATH_MAX);
    pattern[PATH_MAX] = '*';
    pattern[PATH_MAX + 1] = '\0';

    glob_t paths;
    CHECK(glob(pattern, GLOB_ERR, NULL, &paths) == GLOB_ABORTED);
    CHECK(paths.gl_pathc == 0);
    globfree(&paths);
    CHECK(glob(pattern, GLOB_NOCHECK, check_glob_error, &paths) == 0);
    CHECK(glob_errors == 1 && paths.gl_pathc == 1 && strcmp(paths.gl_pathv[0], pattern) == 0);
    globfree(&paths);
    abort_glob = 1;
    CHECK(glob(pattern, 0, check_glob_error, &paths) == GLOB_ABORTED);
    CHECK(glob_errors == 2 && paths.gl_pathc == 0);
    globfree(&paths);

    long_directory[4] = '/';
    memset(long_directory + 5, 'a', PATH_MAX - 5);
    memcpy(pattern, long_directory, 5);
    pattern[5] = '\\';
    memcpy(pattern + 6, long_directory + 5, PATH_MAX - 5);
    memcpy(pattern + PATH_MAX + 1, "/*", 3);
    CHECK(glob(pattern, 0, check_glob_error, &paths) == GLOB_ABORTED);
    CHECK(glob_errors == 3 && paths.gl_pathc == 0);
    globfree(&paths);

    static const char name[] = "glob-length";
    CHECK(mkdir("/tmp/glob-length", 0700) == 0);
    const size_t parent_length = PATH_MAX - (sizeof name - 1);
    memset(long_directory + 4, '/', parent_length - 4);
    memcpy(long_directory + parent_length, name, sizeof name);
    memcpy(pattern, long_directory, parent_length);
    memcpy(pattern + parent_length, "glob-leng*/*", sizeof "glob-leng*/*");
    CHECK(glob(pattern, 0, check_glob_error, &paths) == GLOB_ABORTED);
    CHECK(glob_errors == 4 && paths.gl_pathc == 0);
    globfree(&paths);
    CHECK(rmdir("/tmp/glob-length") == 0);
}

void _start(void) {
    check_glob_directory_error();
    const wchar_t yo[] = {0x451, 0x436, 0}, zh[] = {0x436, 0};
    char a[64], b[64];
    wchar_t wa[64], wb[64];
    locale_t russian = newlocale(LC_COLLATE_MASK, "ru_RU.UTF-8", NULL);
    CHECK(russian != NULL);
    locale_t posix = newlocale(LC_COLLATE_MASK, "C", NULL);
    CHECK(posix != NULL);
    errno = ERANGE;
    CHECK(strcoll_l("\xff", "z", posix) > 0);
    CHECK(strxfrm_l(NULL, "aB", 0, posix) == 2);
    a[3] = '?';
    CHECK(strxfrm_l(a, "aB", 3, posix) == 2 && memcmp(a, "aB\0?", 4) == 0);
    CHECK(errno == ERANGE);
    freelocale(posix);
    CHECK(strcoll("ёж", "ж") > 0);
    CHECK(wcscoll(yo, zh) > 0);
    CHECK(strxfrm(a, "а", sizeof a) == sizeof("а") - 1 && strcmp(a, "а") == 0);
    CHECK(wcsxfrm(wa, yo, 64) == 2 && wcscmp(wa, yo) == 0);
    CHECK(strcoll_l("ёж", "ж", russian) < 0);
    CHECK(strcoll_l("ёж", "е\xcc\x88" "ж", russian) == 0);
    CHECK(wcscoll_l(yo, zh, russian) < 0);
    CHECK(uselocale(russian) == LC_GLOBAL_LOCALE);
    size_t n = strxfrm(NULL, "ёж", 0);
    CHECK(n > 0 && n < sizeof a);
    CHECK(strxfrm(a, "ёж", sizeof a) == n);
    CHECK(strxfrm_l(b, "ж", sizeof b, russian) < sizeof b && strcmp(a, b) < 0);
    CHECK(strxfrm(b, "е\xcc\x88" "ж", sizeof b) == n && strcmp(a, b) == 0);
    b[1] = '!';
    CHECK(strxfrm(b, "ёж", 1) == n && b[1] == '!');
    CHECK(wcsxfrm(wa, yo, 64) == n);
    CHECK(wcsxfrm_l(wb, zh, 64, russian) < 64 && wcscmp(wa, wb) < 0);
    CHECK(wcsxfrm(NULL, yo, 0) == n);
    CHECK(uselocale(LC_GLOBAL_LOCALE) == russian);
    freelocale(russian);
    CHECK(strcoll("ёж", "ж") > 0);
    CHECK(setlocale(LC_COLLATE, "ru_RU.UTF-8") != NULL);
    CHECK(strcoll("ёж", "ж") < 0);
    CHECK(setlocale(LC_COLLATE, "POSIX") != NULL);
    CHECK(strcoll("ёж", "ж") > 0);
    locale_t cp1251 = newlocale(LC_COLLATE_MASK, "ru_RU.CP1251", NULL);
    CHECK(cp1251 != NULL);
    CHECK(strcoll_l("\xe5", "\xb8", cp1251) < 0);
    CHECK(strcoll_l("\xb8", "\xe6", cp1251) < 0);
    CHECK(strxfrm_l(a, "\xb8", sizeof a, cp1251) < sizeof a);
    CHECK(strxfrm_l(b, "\xe6", sizeof b, cp1251) < sizeof b && strcmp(a, b) < 0);
    CHECK(wcscoll_l(yo, zh, cp1251) < 0);
    freelocale(cp1251);
    CHECK(setlocale(LC_COLLATE, "ru_RU.CP1251") != NULL);
    CHECK(strcoll("\xb8", "\xe6") < 0);
    CHECK(setlocale(LC_COLLATE, "C") != NULL);
    locale_t unicode = newlocale(LC_COLLATE_MASK | LC_CTYPE_MASK, "C.UTF-8@unicode", NULL);
    CHECK(unicode != NULL);
    CHECK(strcoll_l("ä", "z", unicode) < 0);
    CHECK(strxfrm_l(a, "ä", sizeof a, unicode) < sizeof a);
    CHECK(strxfrm_l(b, "z", sizeof b, unicode) < sizeof b && strcmp(a, b) < 0);
    const wchar_t umlaut[] = {0xe4, 0}, z[] = {'z', 0};
    CHECK(wcscoll_l(umlaut, z, unicode) < 0);
    check_glob(unicode);
    CHECK(fnmatch("[[=a=]]", "ä", 0) == FNM_NOMATCH);
    CHECK(uselocale(unicode) == LC_GLOBAL_LOCALE);
    CHECK(fnmatch("[[=a=]]", "ä", 0) == 0);
    CHECK(fnmatch("[a]", "ä", 0) == FNM_NOMATCH);
    regex_t pattern;
    regmatch_t match;
    CHECK(regcomp(&pattern, "^[[=a=]]$", REG_EXTENDED) == 0);
    CHECK(regexec(&pattern, "ä", 1, &match, 0) == 0 && match.rm_so == 0 && match.rm_eo == 2);
    CHECK(regexec(&pattern, "z", 1, &match, 0) == REG_NOMATCH);
    regfree(&pattern);
    CHECK(uselocale(LC_GLOBAL_LOCALE) == unicode);
    freelocale(unicode);
    CHECK(write(1, "collation ok\n", 13) == 13);
    _Exit(0);
}

#include <errno.h>
#include <locale.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>
#include <wchar.h>

#define CHECK(condition) do { if (!(condition)) _Exit(__LINE__); } while (0)

void _start(void) {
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
    locale_t unicode = newlocale(LC_COLLATE_MASK, "C.UTF-8@unicode", NULL);
    CHECK(unicode != NULL);
    CHECK(strcoll_l("ä", "z", unicode) < 0);
    CHECK(strxfrm_l(a, "ä", sizeof a, unicode) < sizeof a);
    CHECK(strxfrm_l(b, "z", sizeof b, unicode) < sizeof b && strcmp(a, b) < 0);
    const wchar_t umlaut[] = {0xe4, 0}, z[] = {'z', 0};
    CHECK(wcscoll_l(umlaut, z, unicode) < 0);
    freelocale(unicode);
    CHECK(write(1, "collation ok\n", 13) == 13);
    _Exit(0);
}

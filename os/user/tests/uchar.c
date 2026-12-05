#include <uchar.h>
#include <wchar.h>
#include <errno.h>
#include <langinfo.h>
#include <limits.h>
#include <locale.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

static void check_utf8(void) {
    const char euro[] = "\xe2\x82\xac";
    const char crab[] = "\xf0\x9f\xa6\x80";
    char buffer[MB_LEN_MAX + 1] = {0};
    mbstate_t state = {0};
    wchar_t wc = 0;
    if (MB_CUR_MAX != 1 || setlocale(LC_ALL, "C.UTF-8") == NULL ||
        strcmp(nl_langinfo(CODESET), "UTF-8") != 0 || MB_CUR_MAX != 4 ||
        strcmp(setlocale(LC_ALL, NULL), "C.UTF-8") != 0 ||
        btowc(0xe2) != WEOF || wctob(0x20ac) != EOF) _Exit(96);

    locale_t posix = newlocale(LC_ALL_MASK, "C", NULL);
    locale_t utf8 = duplocale(LC_GLOBAL_LOCALE);
    if (posix == NULL || utf8 == NULL || strcmp(nl_langinfo_l(CODESET, posix), "ISO-8859-1") != 0 ||
        strcmp(nl_langinfo_l(CODESET, utf8), "UTF-8") != 0 ||
        uselocale(posix) != LC_GLOBAL_LOCALE || MB_CUR_MAX != 1 ||
        mbrtowc(&wc, euro, 1, &state) != 1 || wc != 0xe2 ||
        uselocale(utf8) != posix || MB_CUR_MAX != 4) _Exit(97);

    for (size_t split = 1; split < 3; ++split) {
        wc = L'!';
        if (mbrtowc(&wc, euro, split, &state) != (size_t)-2 || wc != L'!' || mbsinit(&state) ||
            mbrtowc(&wc, euro + split, 3 - split, &state) != 3 - split ||
            wc != 0x20ac || !mbsinit(&state) || wcrtomb(buffer, wc, &state) != 3 ||
            memcmp(buffer, euro, 3) != 0) _Exit(98);
    }
    errno = 0;
    if (mbrtowc(&wc, "\xed\xa0\x80", 3, &state) != (size_t)-1 || errno != EILSEQ ||
        mbrtowc(&wc, "\xf4\x90\x80\x80", 4, &state) != (size_t)-1 ||
        mbrtowc(&wc, "\xc0\xaf", 2, &state) != (size_t)-1) _Exit(99);

    char16_t unit;
    if (mbrtoc16(&unit, crab, 4, &state) != 4 || unit != 0xd83e || mbsinit(&state) ||
        mbrtoc16(&unit, "", 0, &state) != (size_t)-3 || unit != 0xdd80 || !mbsinit(&state) ||
        c16rtomb(buffer, 0xd83e, &state) != 0 || mbsinit(&state) ||
        c16rtomb(buffer, 0xdd80, &state) != 4 || memcmp(buffer, crab, 4) != 0) _Exit(100);

    const char *input = euro;
    wchar_t wide[2] = {L'!', L'!'};
    if (mbsnrtowcs(wide, &input, 2, 2, &state) != 0 ||
        input != euro + 2 || mbsinit(&state) || wide[0] != L'!' ||
        mbsrtowcs(NULL, &input, 0, &state) != 1 || input != euro + 2 || mbsinit(&state) ||
        mbsrtowcs(wide, &input, 2, &state) != 1 || input != NULL ||
        wide[0] != 0x20ac || wide[1] != 0 || !mbsinit(&state)) _Exit(101);
    const wchar_t *source = wide;
    buffer[0] = '!';
    if (wcsrtombs(buffer, &source, 2, &state) != 0 || source != wide || buffer[0] != '!' ||
        wcsrtombs(buffer, &source, sizeof(buffer), &state) != 3 || source != NULL ||
        memcmp(buffer, euro, sizeof(euro)) != 0) _Exit(102);

    if (uselocale(LC_GLOBAL_LOCALE) != utf8 || setlocale(LC_NUMERIC, "C") == NULL) _Exit(103);
    char mixed[200];
    strcpy(mixed, setlocale(LC_ALL, NULL));
    if (strstr(mixed, "LC_CTYPE=C.UTF-8;LC_NUMERIC=C;") != mixed ||
        setlocale(LC_ALL, "C") == NULL || setlocale(LC_ALL, mixed) == NULL ||
        strcmp(setlocale(LC_ALL, NULL), mixed) != 0 || setlocale(LC_ALL, "C") == NULL ||
        MB_CUR_MAX != 1) _Exit(104);
    freelocale(posix);
    freelocale(utf8);
}

void _start(void) {
    mbstate_t state = {0}, other = {0};
    char16_t u16;
    char32_t u32;
    char out;
    errno = ERANGE;
    for (unsigned i = 0; i < 256; ++i) {
        char input = (char)i;
        wchar_t wide;
        if (mbrtowc(&wide, &input, 1, &state) != (i != 0) || wide != i ||
            !mbsinit(&state) || wcrtomb(&out, wide, &state) != 1 || out != input ||
            mbrtoc16(&u16, &input, 1, &state) != (i != 0) || u16 != i ||
            c16rtomb(&out, u16, &state) != 1 || out != input ||
            mbrtoc32(&u32, &input, 1, &state) != (i != 0) || u32 != i ||
            c32rtomb(&out, u32, &state) != 1 || out != input) _Exit(90);
    }
    if (mbrtoc16(&u16, "a", 0, &state) != (size_t)-2 || u16 != 255 ||
        mbrtoc32(&u32, "a", 0, &state) != (size_t)-2 || u32 != 255 ||
        mbrtoc16(&u16, NULL, 0, NULL) != 0 || u16 != 255 ||
        mbrtoc32(&u32, NULL, 0, NULL) != 0 || u32 != 255 ||
        mbrtoc16(NULL, "a", 1, NULL) != 1 || mbrtoc32(NULL, "a", 1, NULL) != 1 ||
        c32rtomb(NULL, 0xffffffffu, NULL) != 1 || errno != ERANGE) _Exit(91);

    out = '!';
    if (c16rtomb(&out, 0xd83d, &state) != 0 || out != '!' || mbsinit(&state) ||
        c16rtomb(&out, 'a', &other) != 1 || out != 'a' || !mbsinit(&other) ||
        c16rtomb(&out, 0xde00, &state) != (size_t)-1 || errno != EILSEQ || out != 'a')
        _Exit(92);
    errno = 0;
    if (c32rtomb(&out, 0x100, &other) != (size_t)-1 || errno != EILSEQ || out != 'a')
        _Exit(93);
    errno = 0;
    if (c16rtomb(NULL, 0xd800, NULL) != 1 || c16rtomb(&out, 0xd800, NULL) != 0 ||
        c16rtomb(&out, 'b', NULL) != (size_t)-1 || errno != EILSEQ || out != 'a')
        _Exit(94);
    errno = 0;
    if (c16rtomb(&out, 0xdc00, &(mbstate_t){0}) != (size_t)-1 || errno != EILSEQ || out != 'a')
        _Exit(95);
    check_utf8();
    write(1, "uchar ok\n", 9);
    _Exit(0);
}

#include <uchar.h>
#include <wchar.h>
#include <wctype.h>
#include <ctype.h>
#include <errno.h>
#include <fcntl.h>
#include <langinfo.h>
#include <limits.h>
#include <locale.h>
#include <stdlib.h>
#include <string.h>
#include <strings.h>
#include <time.h>
#include <unistd.h>

static void check_legacy_ctype(void) {
    static const struct {
        const char *locale, *codeset;
        unsigned char upper, lower;
    } cases[] = {
        {"ru_RU.CP1251", "WINDOWS-1251", 0xa8, 0xb8},
        {"ru_RU.KOI8-R", "KOI8-R", 0xb3, 0xa3},
        {"ru_RU.CP866", "CP866", 0xf0, 0xf1},
        {"ru_RU.ISO-8859-5", "ISO-8859-5", 0xa1, 0xf1},
    };
    for (size_t i = 0; i < sizeof(cases) / sizeof(*cases); ++i) {
        locale_t locale = newlocale(LC_CTYPE_MASK, cases[i].locale, NULL);
        const char input[] = {(char)cases[i].upper, 0};
        const char lower[] = {(char)cases[i].lower, 0};
        wchar_t wc = 0;
        char output[8] = {0};
        if (locale == NULL || strcmp(nl_langinfo_l(CODESET, locale), cases[i].codeset) != 0 ||
            strcasecmp_l(input, lower, locale) != 0 || !isalpha_l(cases[i].upper, locale) ||
            towlower_l(0x401, locale) != 0x451 || tolower_l(cases[i].upper, locale) != cases[i].lower ||
            uselocale(locale) != LC_GLOBAL_LOCALE || MB_CUR_MAX != 1) _Exit(158);
        if (btowc(cases[i].upper) != 0x401 || wctob(0x451) != cases[i].lower ||
            mbrtowc(&wc, input, 1, &(mbstate_t){0}) != 1 || wc != 0x401 ||
            wcrtomb(output, wc, &(mbstate_t){0}) != 1 || (unsigned char)output[0] != cases[i].upper ||
            !iswalpha(wc) || !isupper(cases[i].upper) || strcasecmp(input, lower) != 0)
            _Exit(159);
        wchar_t wide[4] = {0};
        if (snprintf(output, sizeof output, "%lc", wc) != 1 || strcmp(output, input) != 0 ||
            swprintf(wide, 4, L"%s", input) != 1 || wide[0] != wc ||
            sscanf(input, "%lc", wide) != 1 || wide[0] != wc ||
            swscanf(wide, L"%c", output) != 1 || output[0] != input[0]) _Exit(160);
        FILE *stream = fmemopen(output, sizeof output, "w+");
        if (stream == NULL || fwide(stream, 1) <= 0 ||
            uselocale(LC_GLOBAL_LOCALE) != locale || fputwc(wc, stream) != (wint_t)wc ||
            fflush(stream) != 0 || output[0] != input[0] ||
            fseek(stream, 0, SEEK_SET) != 0 || fgetwc(stream) != (wint_t)wc ||
            fclose(stream) != 0) _Exit(161);
        freelocale(locale);
    }

    if (setlocale(LC_CTYPE, "ru_RU.CP1251") == NULL ||
        strcmp(nl_langinfo(CODESET), "WINDOWS-1251") != 0 ||
        btowc(0x98) != WEOF) _Exit(162);
    errno = 0;
    if (mbrtowc(NULL, "\x98", 1, &(mbstate_t){0}) != (size_t)-1 || errno != EILSEQ ||
        setlocale(LC_CTYPE, "C") == NULL) _Exit(163);
}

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

static void check_utf8_streams(void) {
    FILE *stream = tmpfile();
    fpos_t position;
    wchar_t line[3];
    if (stream == NULL || setlocale(LC_CTYPE, "C.UTF-8") == NULL ||
        fwide(stream, 1) <= 0 || setlocale(LC_CTYPE, "C") == NULL ||
        fputwc(0x20ac, stream) != 0x20ac || fwprintf(stream, L"%d%lc\n", 42, (wint_t)0x1f980) != 4 ||
        fflush(stream) != 0 || ftell(stream) != 10) _Exit(105);
    rewind(stream);
    int number = 0;
    if (fgetwc(stream) != 0x20ac || fgetpos(stream, &position) != 0 ||
        fwscanf(stream, L"%d", &number) != 1 || number != 42 ||
        fgetwc(stream) != 0x1f980 || ungetwc(0x1f980, stream) != 0x1f980 ||
        ftell(stream) != 5 || fgetws(line, 3, stream) != line ||
        line[0] != 0x1f980 || line[1] != L'\n' || line[2] != 0 ||
        fsetpos(stream, &position) != 0 || fgetwc(stream) != L'4' || fclose(stream) != 0) _Exit(106);

    char latin[] = "\xe9";
    stream = fmemopen(latin, 1, "r");
    if (stream == NULL || fwide(stream, 1) <= 0 || setlocale(LC_CTYPE, "C.UTF-8") == NULL ||
        fgetwc(stream) != 0xe9 || fclose(stream) != 0) _Exit(107);

    char output[10];
    stream = fmemopen(output, sizeof(output), "w");
    if (stream == NULL || fputws(L"\x20ac\x1f980", stream) < 0 || fclose(stream) != 0 ||
        memcmp(output, "\xe2\x82\xac\xf0\x9f\xa6\x80", 8) != 0) _Exit(108);

    char truncated[] = "\xe2\x82";
    stream = fmemopen(truncated, 2, "r");
    errno = 0;
    if (stream == NULL || fgetwc(stream) != WEOF || errno != EILSEQ || !ferror(stream) ||
        fclose(stream) != 0 || setlocale(LC_CTYPE, "C") == NULL) _Exit(109);

    int channel[2];
    if (setlocale(LC_CTYPE, "C.UTF-8") == NULL || pipe(channel) != 0 ||
        fcntl(channel[0], F_SETFL, O_NONBLOCK) != 0) _Exit(110);
    stream = fdopen(channel[0], "r");
    if (stream == NULL || write(channel[1], "\xe2", 1) != 1) _Exit(111);
    errno = 0;
    if (fgetwc(stream) != WEOF || errno != EAGAIN) _Exit(112);
    clearerr(stream);
    if (write(channel[1], "\x82\xac", 2) != 2 || fgetwc(stream) != 0x20ac ||
        fclose(stream) != 0 || close(channel[1]) != 0 || setlocale(LC_CTYPE, "C") == NULL) _Exit(113);
}

static void check_utf8_classes(void) {
    locale_t utf8 = newlocale(LC_CTYPE_MASK, "C.UTF-8", NULL);
    locale_t posix = newlocale(LC_CTYPE_MASK, "C", NULL);
    if (utf8 == NULL || posix == NULL || iswalpha(0x410) ||
        !iswalpha_l(0x410, utf8) || iswalpha_l(0x410, posix) ||
        towlower_l(0x410, utf8) != 0x430 || towlower_l(0x410, posix) != 0x410 ||
        wcscasecmp_l(L"\x410", L"\x430", utf8) != 0 ||
        wcsncasecmp_l(L"\x410", L"\x430", 1, posix) == 0) _Exit(114);

    if (uselocale(utf8) != LC_GLOBAL_LOCALE || !iswupper(0x410) || !iswlower(0x430) ||
        towupper(0x430) != 0x410 || towlower(0x130) != L'i' ||
        towupper(0x00df) != 0x00df || towlower(WEOF) != WEOF ||
        towupper(0x10428) != 0x10400 || iswprint(0xd800) || iswprint(0x110000) ||
        iswprint(0x378) || iswprint(WEOF) || wcscasecmp(L"\x410", L"\x430") != 0)
        _Exit(115);

    wctype_t alpha = wctype("alpha");
    wctype_t explicit_alpha = wctype_l("alpha", posix);
    wctrans_t upper = wctrans("toupper");
    if (alpha == 0 || !iswctype(0x4e00, alpha) || explicit_alpha == 0 ||
        iswctype_l(0x4e00, explicit_alpha, posix) ||
        !iswctype_l(0x4e00, wctype_l("alpha", utf8), utf8) || upper == 0 ||
        towctrans(0x430, upper) != 0x410 ||
        towctrans_l(0x430, wctrans_l("toupper", posix), posix) != 0x430 ||
        !iswalnum(0x0661) || iswdigit(0x0661) || iswxdigit(0xff21) ||
        !iswblank(0x3000) || !iswspace(0x2028) || !iswcntrl(0x2028) ||
        iswspace(0xa0) || !iswgraph(0xa0) || !iswpunct(0x2014)) _Exit(116);

    if (wcwidth(0) != 0 || wcwidth(0x301) != 0 || wcwidth(0x200d) != 0 ||
        wcwidth(0x1161) != 0 || wcwidth(0x115f) != 2 || wcwidth(0x116d0) != 1 ||
        wcwidth(0x4e00) != 2 || wcwidth(0x1f980) != 2 || wcwidth(0xad) != 1 ||
        wcwidth(L'\n') != -1 || wcswidth(L"e\x301\x4e00!", 4) != 4 ||
        wcswidth(L"e\x301\x4e00!", 2) != 1 || wcswidth(L"e\n", 2) != -1)
        _Exit(117);
    if (uselocale(LC_GLOBAL_LOCALE) != utf8 || wcwidth(0x4e00) != -1 ||
        wcswidth(L"ASCII", 6) != 5) _Exit(118);
    freelocale(posix);
    freelocale(utf8);
}

static void check_utf8_printf(void) {
    char bytes[32];
    wchar_t wide[16];
    const wchar_t two[] = L"\x20ac\x1f980";
    const char euro[] = "\xe2\x82\xac";
    const char both[] = "\xe2\x82\xac\xf0\x9f\xa6\x80";
    int count = -1;
    if (setlocale(LC_CTYPE, "C.UTF-8") == NULL ||
        snprintf(bytes, sizeof(bytes), "%5lc|%8.6ls%n", (wint_t)0x20ac, two, &count) != 14 ||
        count != 14 || strcmp(bytes, "  \xe2\x82\xac|     \xe2\x82\xac") != 0 ||
        snprintf(NULL, 0, "%ls", two) != 7 ||
        snprintf(bytes, sizeof(bytes), "%.2ls|%.3ls|%.7ls", two, two, two) != 12 ||
        strcmp(bytes, "|\xe2\x82\xac|\xe2\x82\xac\xf0\x9f\xa6\x80") != 0)
        _Exit(119);

    const char unterminated[] = { '\xe2', '\x82', '\xac' };
    if (swprintf(wide, 16, L"%4.1s|%s%n", unterminated, both, &count) != 7 ||
        count != 7 || wcscmp(wide, L"   \x20ac|\x20ac\x1f980") != 0 ||
        swprintf(wide, 16, L"%lc/%c", (wint_t)0x1f980, 'x') != 3 ||
        wcscmp(wide, L"\x1f980/x") != 0) _Exit(120);

    errno = 0;
    if (snprintf(bytes, sizeof(bytes), "%lc", (wint_t)0xd800) >= 0 || errno != EILSEQ)
        _Exit(121);
    errno = 0;
    if (swprintf(wide, 16, L"%s", "\xe2\x82") >= 0 || errno != EILSEQ)
        _Exit(122);
    errno = 0;
    if (swprintf(wide, 16, L"%c", 0xe2) >= 0 || errno != EILSEQ)
        _Exit(123);

    wchar_t many[34];
    char encoded[133];
    for (size_t i = 0; i < 33; ++i) many[i] = 0x1f980;
    many[33] = 0;
    if (snprintf(encoded, sizeof(encoded), "%ls", many) != 132 ||
        swprintf(many, 34, L"%s", encoded) != 33 || many[32] != 0x1f980 ||
        many[33] != 0 || snprintf(bytes, sizeof(bytes), "%.0ls", L"\xd800") != 0 ||
        swprintf(wide, 16, L"%.0s", "\xff") != 0) _Exit(128);

    FILE *stream = tmpfile();
    if (stream == NULL || fprintf(stream, "%4.3ls", two) != 4 ||
        fflush(stream) != 0 || ftell(stream) != 4) _Exit(124);
    errno = 0;
    if (fprintf(stream, "%lc", (wint_t)0xd800) >= 0 || errno != EILSEQ ||
        !ferror(stream) || fclose(stream) != 0) _Exit(129);

    if (setlocale(LC_CTYPE, "C") == NULL) _Exit(125);
    stream = fmemopen(bytes, sizeof(bytes), "w");
    if (stream == NULL || fwide(stream, 1) <= 0 ||
        setlocale(LC_CTYPE, "C.UTF-8") == NULL ||
        fwprintf(stream, L"%s", "\xc3\xa9") != 1 || fclose(stream) != 0 ||
        (unsigned char)bytes[0] != 0xe9) _Exit(126);
    if (setlocale(LC_CTYPE, "C") == NULL ||
        snprintf(bytes, sizeof(bytes), "%lc", (wint_t)0xe9) != 1 ||
        (unsigned char)bytes[0] != 0xe9 || swprintf(wide, 16, L"%.1s", euro) != 1 ||
        wide[0] != 0xe2 || wide[1] != 0) _Exit(127);
}

static void check_utf8_scanf(void) {
    const char input[] = "\xe2\x82\xac\xf0\x9f\xa6\x80 X";
    wchar_t result[4] = {L'!', L'!', L'!', L'!'};
    int count = -1;
    char next = 0;
    if (setlocale(LC_CTYPE, "C.UTF-8") == NULL ||
        sscanf(input, "%1lc%n%1ls %c", result, &count, result + 1, &next) != 3 ||
        count != 3 || result[0] != 0x20ac || result[1] != 0x1f980 ||
        result[2] != 0 || next != 'X') _Exit(130);

    wchar_t *allocated_wide = NULL;
    if (sscanf(input, "%1ml[\xe2\x82\xac]%n", &allocated_wide, &count) != 1 ||
        count != 3 || allocated_wide == NULL || allocated_wide[0] != 0x20ac ||
        allocated_wide[1] != 0) _Exit(131);
    free(allocated_wide);

    char output[10];
    memset(output, '!', sizeof(output));
    if (swscanf(L"\x20ac\x1f980", L"%2c%n", output, &count) != 1 || count != 2 ||
        memcmp(output, input, 7) != 0 || output[7] != '!') _Exit(132);
    char *allocated = NULL;
    if (swscanf(L"\x3000\x20ac\x1f980\x3000!" , L"%ms%n %c", &allocated, &count, &next) != 2 ||
        count != 3 || next != '!' || allocated == NULL ||
        memcmp(allocated, input, 7) != 0 || allocated[7] != 0) _Exit(133);
    free(allocated);
    if (swscanf(L"\x20ac\x1f980!", L"%1[\x20ac]%n%c", output, &count, output + 4) != 2 ||
        count != 1 || memcmp(output, input, 3) != 0 || output[3] != 0 ||
        memcmp(output + 4, input + 3, 4) != 0 || output[8] != '!') _Exit(134);

    errno = 0;
    if (sscanf("\xe2\x82", "%lc", result) != EOF || errno != EILSEQ) _Exit(135);
    errno = 0;
    if (swscanf(L"\xd800", L"%c", output) != EOF || errno != EILSEQ) _Exit(136);

    FILE *stream = tmpfile();
    if (stream == NULL || fwrite(input, 1, sizeof(input) - 1, stream) != sizeof(input) - 1)
        _Exit(137);
    rewind(stream);
    if (fscanf(stream, "%l[\xe2\x82\xac]%n", result, &count) != 1 || count != 3 ||
        result[0] != 0x20ac || result[1] != 0 || ftell(stream) != 3 ||
        fgetc(stream) != 0xf0 || fclose(stream) != 0) _Exit(138);

    int channel[2];
    if (pipe(channel) != 0 || fcntl(channel[0], F_SETFL, O_NONBLOCK) != 0)
        _Exit(139);
    stream = fdopen(channel[0], "r");
    if (stream == NULL || write(channel[1], "\xf0\x9f\xa6", 3) != 3)
        _Exit(140);
    errno = 0;
    if (fscanf(stream, "%lc", result) != EOF || errno != EAGAIN || !ferror(stream))
        _Exit(141);
    clearerr(stream);
    int number;
    if (fscanf(stream, "%d", &number) != 0 || write(channel[1], "\x80", 1) != 1 ||
        fscanf(stream, "%lc%n", result, &count) != 1 || count != 4 ||
        result[0] != 0x1f980 || fclose(stream) != 0 || close(channel[1]) != 0)
        _Exit(142);

    if (setlocale(LC_CTYPE, "C") == NULL ||
        sscanf("\xe9", "%lc", result) != 1 || result[0] != 0xe9 ||
        swscanf(L"\xe9", L"%c", output) != 1 || (unsigned char)output[0] != 0xe9)
        _Exit(143);
}

static void check_russian_time(void) {
    struct tm time = {.tm_year = 124, .tm_mon = 0, .tm_mday = 2,
                      .tm_hour = 3, .tm_min = 4, .tm_sec = 5, .tm_wday = 2};
    locale_t russian = newlocale(LC_TIME_MASK, "ru_RU.UTF-8", NULL);
    char text[96];
    if (russian == NULL || strcmp(nl_langinfo_l(MON_1, russian), "января") != 0 ||
        strcmp(nl_langinfo_l(ALTMON_1, russian), "январь") != 0 ||
        strcmp(nl_langinfo_l(CODESET, russian), "ISO-8859-1") != 0 ||
        strcmp(nl_langinfo(MON_1), "January") != 0 ||
        strftime_l(text, sizeof(text), "%A %B %OB %x", &time, russian) == 0 ||
        strcmp(text, "вторник января январь 02.01.2024") != 0) _Exit(144);

    wchar_t wide[32];
    if (uselocale(russian) != LC_GLOBAL_LOCALE || wcsftime(wide, 32, L"%B %OB", &time) != 13 ||
        wcscmp(wide, L"января январь") != 0 ||
        strftime(text, sizeof(text), "%c / %D", &time) == 0 ||
        strcmp(text, "02.01.2024, 03:04:05 / 01/02/24") != 0) _Exit(145);

    struct tm parsed = {0};
    char *tail = strptime("02 ЯНВАРЯ 2024!", "%d %B %Y", &parsed);
    if (tail == NULL || *tail != '!' || parsed.tm_mday != 2 || parsed.tm_mon != 0 ||
        parsed.tm_year != 124) _Exit(146);

    const char *path = "/tmp/russian-time-mask";
    FILE *mask = fopen(path, "w");
    if (mask == NULL || fputs("%d %B %Y\n", mask) < 0 || fclose(mask) != 0 ||
        setenv("TZ", "UTC0", 1) != 0 || setenv("DATEMSK", path, 1) != 0) _Exit(147);
    const struct tm *date = getdate("2 ЯНВАРЬ 2024");
    if (date == NULL || date->tm_year != 124 || date->tm_mon != 0 || date->tm_mday != 2 ||
        unlink(path) != 0 || unsetenv("DATEMSK") != 0 || unsetenv("TZ") != 0) _Exit(148);

    if (uselocale(LC_GLOBAL_LOCALE) != russian || setlocale(LC_ALL, "ru_RU.UTF-8") == NULL ||
        MB_CUR_MAX != 4 || strcmp(nl_langinfo(MON_1), "января") != 0 ||
        strcmp(setlocale(LC_ALL, NULL), "ru_RU.UTF-8") != 0 ||
        setlocale(LC_ALL, "C") == NULL) _Exit(149);
    freelocale(russian);

    locale_t cp1251 = newlocale(LC_TIME_MASK | LC_CTYPE_MASK, "ru_RU.CP1251", NULL);
    const char *january = "\xff\xed\xe2\xe0\xf0\xff";
    if (cp1251 == NULL || strcmp(nl_langinfo_l(MON_1, cp1251), january) != 0 ||
        strcmp(nl_langinfo_l(CODESET, cp1251), "WINDOWS-1251") != 0 ||
        strftime_l(text, sizeof(text), "%B", &time, cp1251) != 6 ||
        strcmp(text, january) != 0) _Exit(164);
    if (uselocale(cp1251) != LC_GLOBAL_LOCALE || wcsftime(wide, 32, L"%B %OB", &time) != 13 ||
        wcscmp(wide, L"января январь") != 0) _Exit(165);

    parsed = (struct tm){0};
    tail = strptime("02 \xdf\xcd\xc2\xc0\xd0\xdf 2024!", "%d %B %Y", &parsed);
    if (tail == NULL || *tail != '!' || parsed.tm_mday != 2 || parsed.tm_mon != 0 ||
        parsed.tm_year != 124 || uselocale(LC_GLOBAL_LOCALE) != cp1251) _Exit(166);
    freelocale(cp1251);
}

static void check_russian_numeric(void) {
    locale_t russian = newlocale(LC_NUMERIC_MASK, "ru_RU.UTF-8", NULL);
    if (russian == NULL || strcmp(nl_langinfo_l(RADIXCHAR, russian), ",") != 0 ||
        strcmp(nl_langinfo_l(THOUSEP, russian), "\xc2\xa0") != 0 ||
        strcmp(nl_langinfo_l(CODESET, russian), "ISO-8859-1") != 0 ||
        strcmp(localeconv()->decimal_point, ".") != 0 ||
        uselocale(russian) != LC_GLOBAL_LOCALE ||
        strcmp(localeconv()->decimal_point, ",") != 0 ||
        strcmp(localeconv()->thousands_sep, "\xc2\xa0") != 0 ||
        (unsigned char)localeconv()->grouping[0] != 3 || localeconv()->grouping[1] != 0)
        _Exit(150);

    const char *decimal = "-12,5e1!";
    const char *hexadecimal = "0x1,8p+2!";
    char *end;
    wchar_t *wide_end;
    if (strtod(decimal, &end) != -125.0 || *end != '!' ||
        strtod(hexadecimal, &end) != 6.0 || *end != '!' ||
        strtod("1.5", &end) != 1.0 || *end != '.' ||
        strtod("1\xc2\xa0" "234,5", &end) != 1.0 || (unsigned char)*end != 0xc2 ||
        wcstod(L"0x1,8p+2!", &wide_end) != 6.0 || *wide_end != L'!') _Exit(151);

    double value = 0;
    int count = 0;
    if (sscanf(decimal, "%lf%n", &value, &count) != 1 || value != -125.0 || count != 7 ||
        swscanf(L"0x1,8p+2!", L"%la%n", &value, &count) != 1 ||
        value != 6.0 || count != 8) _Exit(152);

    char output[96];
    if (snprintf(output, sizeof(output), "%'.2f|%'+9d|%#.0f|%.1a%n",
                 12345.5, 1234, 1.0, 1.5, &count) <= 0 ||
        strcmp(output, "12\xc2\xa0" "345,50|  +1\xc2\xa0" "234|1,|0x1,8p+0") != 0 ||
        (size_t)count != strlen(output)) _Exit(153);

    wchar_t wide[48];
    if (swprintf(wide, 48, L"%'10.1f|%'.0f%n", 1234.5, 1234.0, &count) != 16 ||
        count != 16 || wcscmp(wide, L"   1\xa0" L"234,5|1\xa0" L"234") != 0)
        _Exit(154);

    FILE *stream = tmpfile();
    if (stream == NULL || fputs("3,25!", stream) < 0 || fflush(stream) != 0) _Exit(155);
    rewind(stream);
    if (fscanf(stream, "%lf%n", &value, &count) != 1 || value != 3.25 ||
        count != 4 || ftell(stream) != 4 || fgetc(stream) != '!' || fclose(stream) != 0)
        _Exit(156);

    if (uselocale(LC_GLOBAL_LOCALE) != russian ||
        strcmp(localeconv()->decimal_point, ".") != 0 ||
        snprintf(output, sizeof(output), "%'.1f", 1234.5) != 6 ||
        strcmp(output, "1234.5") != 0) _Exit(157);
    freelocale(russian);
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
    check_utf8_streams();
    check_utf8_classes();
    check_utf8_printf();
    check_utf8_scanf();
    check_russian_time();
    check_russian_numeric();
    check_legacy_ctype();
    write(1, "uchar ok\n", 9);
    _Exit(0);
}

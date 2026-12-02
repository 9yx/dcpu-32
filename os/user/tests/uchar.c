#include <uchar.h>
#include <wchar.h>
#include <errno.h>
#include <stdlib.h>
#include <unistd.h>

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
    write(1, "uchar ok\n", 9);
    _Exit(0);
}

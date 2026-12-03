#include <errno.h>
#include <locale.h>
#include <monetary.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

#define CHECK(condition) do { if (!(condition)) _Exit(__LINE__); } while (0)
#define EXPECT(expected, format, ...) do { \
    CHECK(strfmon(buffer, sizeof buffer, format, __VA_ARGS__) == sizeof(expected) - 1); \
    CHECK(strcmp(buffer, expected) == 0); \
} while (0)

void _start(void) {
    char buffer[96];
    EXPECT("% 12.50 -9.75", "%% %n %i", 12.5, -9.75);
    EXPECT(" ***12.5", "%=*#5.1n", 12.5);
    EXPECT("-***12.5", "%=*#5.1n", -12.5);
    EXPECT("   12.5 ", "%(#4.1n", 12.5);
    EXPECT("(  12.5)  ", "%(-10#4.1n", -12.5);
    EXPECT(" 010", "%=0#3.0n", 9.5);
    EXPECT("10", "%^!.0n", 9.5);
    EXPECT("8", "%.0n", 8.5);
    EXPECT("-0.00", "%n", -0.0);

    errno = EBUSY;
    CHECK(strfmon(buffer, 1, "") == 0 && buffer[0] == 0 && errno == EBUSY);
    CHECK(strfmon(buffer, sizeof buffer, "%+n", 1.0) == -1 && errno == EINVAL);
    CHECK(strfmon(buffer, sizeof buffer, "%#n", 1.0) == -1 && errno == EINVAL);
    char bounded[6] = {'x', 'x', 'x', 'x', 'x', 'z'};
    CHECK(strfmon(bounded, 4, "%n", 1.0) == -1 && errno == E2BIG);
    CHECK(bounded[4] == 'x' && bounded[5] == 'z');
    CHECK(strfmon(bounded, 5, "%n", 1.0) == 4 && strcmp(bounded, "1.00") == 0);
    CHECK(bounded[5] == 'z');
    CHECK(strfmon(NULL, 0, "") == -1 && errno == E2BIG);
    CHECK(strfmon(buffer, sizeof buffer, "%99999999999999999999999n", 1.0) == -1 && errno == E2BIG);

    char many[1083];
    CHECK(strfmon(many, sizeof many, "%.1080n", 1.0) == 1082);
    CHECK(many[0] == '1' && many[1] == '.' && many[1082] == 0);
    for (size_t i = 2; i < 1082; ++i) CHECK(many[i] == '0');

    locale_t locale = newlocale(LC_MONETARY_MASK, "C", NULL);
    CHECK(locale != NULL);
    CHECK(strfmon_l(buffer, sizeof buffer, locale, "%(i", -1.25) == 6);
    CHECK(strcmp(buffer, "(1.25)") == 0);
    freelocale(locale);
    CHECK(write(1, "monetary ok\n", 12) == 12);
    _Exit(0);
}

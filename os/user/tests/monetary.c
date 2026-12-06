#include <errno.h>
#include <langinfo.h>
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
    EXPECT("1.00", "%+n", 1.0);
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
    locale_t russian = newlocale(LC_MONETARY_MASK, "ru_RU.UTF-8", NULL);
    CHECK(russian != NULL);
    CHECK(strfmon_l(buffer, sizeof buffer, russian, "%i", -1234.5) == 14);
    CHECK(strcmp(buffer, "-1\xc2\xa0" "234,50 RUB") == 0);
    CHECK(strcmp(localeconv()->currency_symbol, "") == 0);
    CHECK(uselocale(russian) == LC_GLOBAL_LOCALE);
    struct lconv *conventions = localeconv();
    CHECK(strcmp(conventions->decimal_point, ".") == 0);
    CHECK(strcmp(conventions->mon_decimal_point, ",") == 0);
    CHECK(strcmp(conventions->mon_thousands_sep, "\xc2\xa0") == 0);
    CHECK(conventions->mon_grouping[0] == 3 && conventions->mon_grouping[1] == 0);
    CHECK(strcmp(conventions->currency_symbol, "₽") == 0);
    CHECK(strcmp(conventions->int_curr_symbol, "RUB ") == 0);
    CHECK(strcmp(conventions->positive_sign, "") == 0);
    CHECK(strcmp(conventions->negative_sign, "-") == 0);
    CHECK(conventions->frac_digits == 2 && conventions->int_frac_digits == 2);
    CHECK(conventions->p_cs_precedes == 0 && conventions->p_sep_by_space == 1);
    CHECK(conventions->n_sign_posn == 1 && conventions->int_n_sign_posn == 1);
    EXPECT("1\xc2\xa0" "234\xc2\xa0" "567,00 ₽", "%n", 1234567.0);
    EXPECT("1\xc2\xa0" "234,50 ₽", "%+n", 1234.5);
    EXPECT("(1\xc2\xa0" "234,50 ₽)", "%(n", -1234.5);
    EXPECT("(1\xc2\xa0" "234,50)", "%(!n", -1234.5);
    EXPECT("1234,50 ₽", "%^n", 1234.5);
    EXPECT(" ****1\xc2\xa0" "234,5 ₽", "%=*#7.1n", 1234.5);
    EXPECT("(   12,5 ₽) ", "%(-14#4.1n", -12.5);
    EXPECT("-0,00 RUB", "%i", -0.0);
    errno = 0;
    CHECK(strfmon(buffer, sizeof buffer, "%+(n", 1.0) == -1 && errno == EINVAL);
    CHECK(uselocale(LC_GLOBAL_LOCALE) == russian);
    freelocale(russian);
    CHECK(setlocale(LC_MONETARY, "ru_RU.UTF-8") != NULL);
    EXPECT("12,50 ₽", "%n", 12.5);
    CHECK(setlocale(LC_NUMERIC, "ru_RU.UTF-8") != NULL);
    CHECK(strcmp(localeconv()->decimal_point, ",") == 0);
    CHECK(strcmp(localeconv()->currency_symbol, "₽") == 0);
    CHECK(setlocale(LC_MONETARY, "C") != NULL);
    CHECK(strcmp(localeconv()->decimal_point, ",") == 0);
    CHECK(strcmp(localeconv()->currency_symbol, "") == 0);
    EXPECT("12.50", "%n", 12.5);

    CHECK(setlocale(LC_ALL, "ru_RU.CP1251") != NULL);
    CHECK(strcmp(setlocale(LC_ALL, NULL), "ru_RU.CP1251") == 0);
    CHECK(strcmp(localeconv()->currency_symbol, "\xf0\xf3\xe1.") == 0);
    CHECK(strcmp(nl_langinfo(CRNCYSTR), "+\xf0\xf3\xe1.") == 0);
    CHECK(strcmp(nl_langinfo(YESEXPR), "^[+1yY\xc4\xe4]") == 0);
    CHECK(strcmp(nl_langinfo(NOEXPR), "^[-0nN\xcd\xed]") == 0);
    EXPECT("1\xa0" "234,50 \xf0\xf3\xe1.", "%n", 1234.5);
    EXPECT("-1\xa0" "234,50 RUB", "%i", -1234.5);
    CHECK(setlocale(LC_ALL, "C") != NULL);
    CHECK(write(1, "monetary ok\n", 12) == 12);
    _Exit(0);
}

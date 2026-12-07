#include <errno.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>
#include <wordexp.h>

#define CHECK(condition) do { \
    if (!(condition)) { dprintf(2, "wordexp line %d errno %d\n", __LINE__, errno); _Exit(1); } \
} while (0)

static void error(const char *text, int flags, int expected)
{
    wordexp_t result;
    int code = wordexp(text, &result, flags);
    if (code != expected) {
        dprintf(2, "wordexp result %d expected %d for %s\n", code, expected, text);
        _Exit(2);
    }
}

static void check_stderr(int flags, int visible)
{
    wordexp_t result;
    int descriptors[2];
    int original = dup(2);
    CHECK(original >= 0 && pipe(descriptors) == 0);
    CHECK(dup2(descriptors[1], 2) == 2 && close(descriptors[1]) == 0);
    int status = wordexp("$(pwd >&2)", &result, flags);
    CHECK(dup2(original, 2) == 2 && close(original) == 0);
    CHECK(status == 0 && result.we_wordc == 0);
    wordfree(&result);
    char bytes[32];
    ssize_t count = read(descriptors[0], bytes, sizeof(bytes));
    CHECK(close(descriptors[0]) == 0);
    if (visible)
        CHECK(count == 9 && memcmp(bytes, "/wordexp\n", 9) == 0);
    else
        CHECK(count == 0);
}

void _start(void)
{
    CHECK(chdir("/wordexp") == 0);
    CHECK(setenv("HOME", "/home/guest", 1) == 0);
    CHECK(setenv("WE_VALUE", "a b", 1) == 0);
    CHECK(unsetenv("WE_UNSET") == 0);

    wordexp_t result = {.we_offs = 2};
    CHECK(wordexp("~ \"$WE_VALUE\" $WE_VALUE *.dat '' 'x;y' a\\|b ${WE_UNSET:-d} $((2+3))",
                  &result, WRDE_DOOFFS | WRDE_NOCMD | WRDE_UNDEF) == 0);
    const char *expected[] = {"/home/guest", "a b", "a", "b", "a.dat", "b.dat", "", "x;y", "a|b", "d", "5"};
    CHECK(result.we_wordc == sizeof(expected) / sizeof(expected[0]));
    CHECK(result.we_wordv[0] == NULL && result.we_wordv[1] == NULL);
    for (size_t i = 0; i < result.we_wordc; ++i)
        CHECK(strcmp(result.we_wordv[2 + i], expected[i]) == 0);
    CHECK(result.we_wordv[2 + result.we_wordc] == NULL);
    char *saved = result.we_wordv[2];
    CHECK(wordexp("$(pwd) `pwd`", &result, WRDE_APPEND | WRDE_DOOFFS) == 0);
    CHECK(result.we_wordc == 13 && result.we_wordv[2] == saved);
    CHECK(strcmp(result.we_wordv[13], "/wordexp") == 0 && strcmp(result.we_wordv[14], "/wordexp") == 0);
    char **vector = result.we_wordv;
    CHECK(wordexp("a | b", &result, WRDE_APPEND | WRDE_DOOFFS) == WRDE_BADCHAR);
    CHECK(result.we_wordv == vector && result.we_wordc == 13);
    CHECK(wordexp("one", &result, WRDE_REUSE | WRDE_DOOFFS) == 0);
    CHECK(result.we_wordc == 1 && result.we_wordv[0] == NULL && result.we_wordv[1] == NULL);
    CHECK(strcmp(result.we_wordv[2], "one") == 0 && result.we_wordv[3] == NULL);
    errno = EAGAIN;
    wordfree(&result);
    CHECK(errno == EAGAIN);

    CHECK(wordexp("~\\\n/leaf ~tilde\\\nprobe/cache ~\\\n", &result, WRDE_NOCMD) == 0);
    CHECK(result.we_wordc == 3);
    CHECK(strcmp(result.we_wordv[0], "/home/guest/leaf") == 0);
    CHECK(strcmp(result.we_wordv[1], "/account space/*/cache") == 0);
    CHECK(strcmp(result.we_wordv[2], "/home/guest") == 0);
    wordfree(&result);

    CHECK(wordexp("\"$WE_\\\nVALUE\" \"$\\\n{WE_VAL\\\nUE}\" \"${#WE_VAL\\\nUE}\" "
                  "${WE_UN\\\nSET:\\\n-fallback} \"${WE_\\\nVALUE#\\\n#a\\ }\" "
                  "\"${WE_VALUE\\\n:-$\\\n{WE_UNSET:-unused}}\" "
                  "\"${WE_UNSET:-tw\\\no}\" '$WE_\\\nVALUE'",
                  &result, WRDE_NOCMD | WRDE_UNDEF) == 0);
    CHECK(result.we_wordc == 8);
    CHECK(strcmp(result.we_wordv[0], "a b") == 0);
    CHECK(strcmp(result.we_wordv[1], "a b") == 0);
    CHECK(strcmp(result.we_wordv[2], "3") == 0);
    CHECK(strcmp(result.we_wordv[3], "fallback") == 0);
    CHECK(strcmp(result.we_wordv[4], "b") == 0);
    CHECK(strcmp(result.we_wordv[5], "a b") == 0);
    CHECK(strcmp(result.we_wordv[6], "two") == 0);
    CHECK(strcmp(result.we_wordv[7], "$WE_\\\nVALUE") == 0);
    wordfree(&result);

    CHECK(wordexp("$\\\n'one\\ttwo' \"$(\\\n(3+4)\\\n)\" $(\\\n(2+$(\\\n(3+4))))",
                  &result, WRDE_NOCMD) == 0);
    CHECK(result.we_wordc == 3);
    CHECK(strcmp(result.we_wordv[0], "one\ttwo") == 0);
    CHECK(strcmp(result.we_wordv[1], "7") == 0);
    CHECK(strcmp(result.we_wordv[2], "9") == 0);
    wordfree(&result);
    CHECK(wordexp("\"$\\\n(pwd)\"", &result, 0) == 0);
    CHECK(result.we_wordc == 1 && strcmp(result.we_wordv[0], "/wordexp") == 0);
    wordfree(&result);
    error("$\\\n(pwd)", WRDE_NOCMD, WRDE_CMDSUB);

    CHECK(wordexp("\"$( : &\\\n& echo and; (exit 1) |\\\n| echo or)\" "
                  "\"$(case x in x) echo first ;\\\n& y) echo second ;\\\n; esac)\" "
                  "\"$(echo alpha >/tmp/continued-shell; echo beta >\\\n>/tmp/continued-shell; "
                  "IFS= read -r line 3</tmp/continued-shell 0\\\n<\\\n&3; echo \"$line\")\" "
                  "\"$(IFS= read -r line <\\\n<\\\n-EOF\n\tone\n\tEOF\necho \"$line\")\"",
                  &result, 0) == 0);
    CHECK(result.we_wordc == 4);
    CHECK(strcmp(result.we_wordv[0], "and\nor") == 0);
    CHECK(strcmp(result.we_wordv[1], "first\nsecond") == 0);
    CHECK(strcmp(result.we_wordv[2], "alpha") == 0);
    CHECK(strcmp(result.we_wordv[3], "one") == 0);
    wordfree(&result);

    CHECK(wordexp("\"$(i\\\nf :; th\\\nen echo keyword; el\\\nse echo bad; f\\\ni)\" "
                  "\"$(FO\\\nO='a b'; echo \"$FOO\"; export BA\\\nR=~/tail; echo \"$BAR\")\" "
                  "\"$(fu\\\nn() i\\\nf :; then echo function; fi; fu\\\nn; "
                  "fo\\\nr v\\\nar i\\\nn item; d\\\no echo \"$var\"; do\\\nne)\" "
                  "\"$(ca\\\nse x i\\\nn x) echo case;; es\\\nac)\" "
                  "\"$(readonly FIX; FI\\\nX=wrong echo unexpected; echo bad)\"",
                  &result, 0) == 0);
    CHECK(result.we_wordc == 5);
    CHECK(strcmp(result.we_wordv[0], "keyword") == 0);
    CHECK(strcmp(result.we_wordv[1], "a b\n/home/guest/tail") == 0);
    CHECK(strcmp(result.we_wordv[2], "function\nitem") == 0);
    CHECK(strcmp(result.we_wordv[3], "case") == 0);
    CHECK(strcmp(result.we_wordv[4], "") == 0);
    wordfree(&result);

    error("$WE_UNSET", WRDE_UNDEF, WRDE_BADVAL);
    error("${#WE_UNSET}", WRDE_UNDEF, WRDE_BADVAL);
    error("${WE_UNSET:?bad}", WRDE_UNDEF, WRDE_BADVAL);
    error("$((WE_UNSET + 3))", WRDE_UNDEF, WRDE_BADVAL);
    error("'unclosed", 0, WRDE_SYNTAX);
    error("unquoted\nnewline", 0, WRDE_BADCHAR);
    error("unsafe { x }", 0, WRDE_BADCHAR);
    error("${WE_VALUE:-$(pwd)}", WRDE_NOCMD, WRDE_CMDSUB);
    error("$((2 + $(pwd)))", WRDE_NOCMD, WRDE_CMDSUB);
    error("$( : >/tmp/wordexp-effect ) ; x", 0, WRDE_BADCHAR);
    CHECK(access("/tmp/wordexp-effect", F_OK) == -1 && errno == ENOENT);

    CHECK(setenv("IFS", ":", 1) == 0 && setenv("WE_COLON", "a:b", 1) == 0);
    CHECK(wordexp("$WE_COLON", &result, 0) == 0 && result.we_wordc == 2);
    CHECK(strcmp(result.we_wordv[0], "a") == 0 && strcmp(result.we_wordv[1], "b") == 0);
    wordfree(&result);
    CHECK(unsetenv("IFS") == 0);

    check_stderr(0, 0);
    check_stderr(WRDE_SHOWERR, 1);

    result.we_offs = (size_t)-1;
    CHECK(wordexp("a", &result, WRDE_DOOFFS) == WRDE_NOSPACE);
    CHECK(result.we_wordc == 0 && result.we_wordv == NULL);
    wordfree(&result);
    CHECK(write(1, "wordexp ok\n", 11) == 11);
    _Exit(0);
}

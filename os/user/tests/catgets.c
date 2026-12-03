#include <errno.h>
#include <fcntl.h>
#include <locale.h>
#include <nl_types.h>
#include <stdlib.h>
#include <string.h>
#include <sys/wait.h>
#include <unistd.h>

#define CHECK(condition) do { if (!(condition)) _Exit(__LINE__); } while (0)
#define FAILED ((nl_catd)-1)

void _start(void) {
    const char *fallback = "missing";
    CHECK(NL_SETD == 1);
    CHECK(setenv("LANG", "ru_RU.UTF-8", 1) == 0);
    CHECK(setenv("NLSPATH", "/etc/catalog-invalid.cat:/etc/%l_%t.%c/%N", 1) == 0);
    nl_catd catalog = catopen("catalog.cat", 0);
    CHECK(catalog != FAILED);
    CHECK(strcmp(catgets(catalog, NL_SETD, 1, fallback), "First message") == 0);
    CHECK(strcmp(catgets(catalog, 2, 7, fallback), "Other set") == 0);
    CHECK(catgets(catalog, 1, 7, fallback) == fallback && errno == ENOMSG);
    int descriptor = open("/dev/null", O_RDONLY);
    CHECK(descriptor == 3 && close(descriptor) == 0);

    CHECK(setenv("NLSPATH", "/etc/%L/%N", 1) == 0);
    CHECK(setlocale(LC_MESSAGES, "C") != NULL);
    nl_catd other = catopen("catalog.cat", NL_CAT_LOCALE);
    CHECK(other != FAILED);
    CHECK(strcmp(catgets(other, 1, 1, fallback), "C locale message") == 0);
    CHECK(strcmp(catgets(catalog, 1, 1, fallback), "First message") == 0);

    pid_t child = fork();
    CHECK(child >= 0);
    if (child == 0) {
        CHECK(strcmp(catgets(catalog, 1, 1, fallback), "First message") == 0);
        CHECK(catclose(catalog) == 0);
        _Exit(0);
    }
    int status;
    CHECK(waitpid(child, &status, 0) == child && WIFEXITED(status) && WEXITSTATUS(status) == 0);
    CHECK(strcmp(catgets(catalog, 1, 1, fallback), "First message") == 0);
    CHECK(catclose(catalog) == 0);
    CHECK(catclose(catalog) == -1 && errno == EBADF);
    CHECK(catclose(other) == 0);

    CHECK(catopen("/etc/catalog-invalid.cat", 0) == FAILED && errno == ENOENT);
    CHECK(catopen("", 0) == FAILED && errno == ENOENT);
    other = catopen("/etc/C/catalog.cat", 0);
    CHECK(other != FAILED && catclose(other) == 0);
    CHECK(unsetenv("NLSPATH") == 0);
    other = catopen("catalog.cat", NL_CAT_LOCALE);
    CHECK(other != FAILED);
    CHECK(strcmp(catgets(other, 1, 1, fallback), "C locale message") == 0);
    CHECK(catclose(other) == 0);
    CHECK(write(1, "catgets ok\n", 11) == 11);
    _Exit(0);
}

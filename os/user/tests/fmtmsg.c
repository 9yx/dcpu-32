#include <errno.h>
#include <fcntl.h>
#include <fmtmsg.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

#define CHECK(condition) do { if (!(condition)) _Exit(__LINE__); } while (0)

static char long_text[5001];

void _start(void) {
    const char *path = "/tmp/fmtmsg-stderr";
    int saved = dup(2);
    int fd = open(path, O_CREAT | O_EXCL | O_RDWR, 0600);
    CHECK(saved >= 0 && fd >= 0 && dup2(fd, 2) == 2);
    CHECK(setenv("MSGVERB", "tag:text:severity", 1) == 0);
    CHECK(fmtmsg(MM_SOFT | MM_UTIL | MM_RECOVER | MM_PRINT | MM_CONSOLE,
                 "DCPU:probe", MM_ERROR, "disk read", "retry", "DCPU:probe:1") == MM_OK);
    CHECK(setenv("MSGVERB", "text:unknown", 1) == 0);
    CHECK(fmtmsg(MM_PRINT, "DCPU:probe", MM_WARNING, "fallback", MM_NULLACT, MM_NULLTAG) == MM_OK);
    CHECK(setenv("MSGVERB", "text", 1) == 0);
    memset(long_text, 'a', sizeof(long_text) - 1);
    CHECK(fmtmsg(MM_PRINT, MM_NULLLBL, MM_NULLSEV, long_text, MM_NULLACT, MM_NULLTAG) == MM_OK);

    static const char prefix[] = "ERROR: disk read\nDCPU:probe:1\nDCPU:probe: WARNING: fallback\n";
    char prefix_out[sizeof(prefix) - 1];
    CHECK(lseek(fd, 0, SEEK_SET) == 0);
    CHECK(read(fd, prefix_out, sizeof(prefix_out)) == sizeof(prefix_out));
    CHECK(memcmp(prefix, prefix_out, sizeof(prefix_out)) == 0);
    char block[256];
    size_t count = 0;
    ssize_t got;
    while ((got = read(fd, block, sizeof(block))) > 0) {
        for (ssize_t i = 0; i < got; ++i, ++count) {
            CHECK(block[i] == (count == sizeof(long_text) - 1 ? '\n' : 'a'));
        }
    }
    CHECK(got == 0 && count == sizeof(long_text));

    int filled[64];
    size_t used = 0;
    while (used < sizeof(filled) / sizeof(*filled)) {
        filled[used] = dup(1);
        if (filled[used] < 0) break;
        ++used;
    }
    CHECK(used < sizeof(filled) / sizeof(*filled) && errno == EMFILE);
    CHECK(fmtmsg(MM_CONSOLE, MM_NULLLBL, MM_INFO, "hidden", MM_NULLACT, MM_NULLTAG) == MM_NOTOK);
    CHECK(fmtmsg(MM_PRINT | MM_CONSOLE, MM_NULLLBL, MM_INFO, "stderr only", MM_NULLACT, MM_NULLTAG) == MM_NOCON);
    while (used > 0) CHECK(close(filled[--used]) == 0);
    CHECK(lseek(fd, sizeof(prefix) - 1 + sizeof(long_text), SEEK_SET) >= 0);
    CHECK(read(fd, block, sizeof(block)) == 12 && memcmp(block, "stderr only\n", 12) == 0);
    CHECK(close(fd) == 0 && close(2) == 0);
    CHECK(fmtmsg(MM_PRINT | MM_CONSOLE, MM_NULLLBL, MM_INFO, "console only", MM_NULLACT, MM_NULLTAG) == MM_NOMSG);
    CHECK(dup2(saved, 2) == 2 && close(saved) == 0 && unlink(path) == 0);
    CHECK(fmtmsg(MM_NULLMC, MM_NULLLBL, MM_NULLSEV, MM_NULLTXT, MM_NULLACT, MM_NULLTAG) == MM_OK);
    CHECK(write(1, "fmtmsg ok\n", 10) == 10);
    _Exit(0);
}

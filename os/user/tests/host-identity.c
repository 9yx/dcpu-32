#include <errno.h>
#include <net/if.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <sys/utsname.h>
#include <unistd.h>

#define CHECK(condition) do { if (!(condition)) _Exit(__LINE__); } while (0)

void _start(void)
{
    struct utsname identity;
    CHECK(uname(&identity) == 0);
    uint32_t expected = UINT32_C(2166136261);
    for (const unsigned char *p = (const unsigned char *)identity.nodename; *p; ++p)
        expected = (expected ^ *p) * UINT32_C(16777619);

    const char *report = "host-identity default ok\n";
    struct stat status;
    if (stat("/etc/hostid", &status) == 0) {
        CHECK(S_ISREG(status.st_mode) && status.st_size == 4);
        if (status.st_uid == 0 && (status.st_mode & 022) == 0) {
            expected = UINT32_C(0xfedcba98);
            report = "host-identity ok\n";
        } else {
            report = "host-identity untrusted ok\n";
        }
    } else {
        CHECK(errno == ENOENT);
    }

    errno = EAGAIN;
    CHECK((uint32_t)gethostid() == expected && errno == EAGAIN);
    CHECK((uint32_t)gethostid() == expected && errno == EAGAIN);

    struct if_nameindex *first = if_nameindex(), *second = if_nameindex();
    CHECK(first && second && first != second);
    CHECK(first[0].if_index == 0 && first[0].if_name == NULL);
    CHECK(second[0].if_index == 0 && second[0].if_name == NULL);
    if_freenameindex(first);
    CHECK(second[0].if_index == 0 && second[0].if_name == NULL);
    if_freenameindex(second);

    char name[IF_NAMESIZE] = "untouched";
    CHECK(if_nametoindex("lo") == 0 && errno == ENXIO);
    errno = 0;
    CHECK(if_indextoname(1, name) == NULL && errno == ENXIO);
    CHECK(strcmp(name, "untouched") == 0);
    CHECK(write(1, report, strlen(report)) == (ssize_t)strlen(report));
    _Exit(0);
}

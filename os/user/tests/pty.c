#include <dirent.h>
#include <errno.h>
#include <fcntl.h>
#include <limits.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <unistd.h>

#define CHECK(condition) do { if (!(condition)) _Exit(__LINE__); } while (0)

void _start(void) {
    CHECK(posix_openpt(O_RDONLY) == -1 && errno == EINVAL);
    int master = posix_openpt(O_RDWR | O_NOCTTY | O_CLOEXEC | O_CLOFORK);
    CHECK(master >= 0);
    CHECK(fcntl(master, F_GETFD) == (FD_CLOEXEC | FD_CLOFORK));
    CHECK(ptsname_r(-1, (char[TTY_NAME_MAX]){0}, TTY_NAME_MAX) == EBADF);
    CHECK(ptsname_r(master, NULL, 0) == EINVAL);
    char path[TTY_NAME_MAX];
    errno = EBUSY;
    CHECK(ptsname_r(master, path, 1) == ERANGE && errno == EBUSY);
    CHECK(ptsname_r(master, path, sizeof path) == 0);
    CHECK(strncmp(path, "/dev/pts/", 9) == 0 && strlen(path) > 9);
    char *shared_name = ptsname(master);
    CHECK(shared_name && strcmp(shared_name, path) == 0);

    DIR *dir = opendir("/dev/pts");
    CHECK(dir != NULL);
    struct dirent *entry;
    int seen = 0;
    while ((entry = readdir(dir)) != NULL) {
        if (strcmp(entry->d_name, path + 9) == 0)
            seen = 1;
    }
    CHECK(seen && closedir(dir) == 0);

    int other = open("/dev/null", O_RDWR);
    CHECK(other >= 0);
    CHECK(grantpt(other) == -1 && errno == EINVAL);
    CHECK(close(other) == 0);

    CHECK(open(path, O_RDWR | O_NOCTTY) == -1 && errno == EACCES);
    CHECK(setegid(23) == 0 && seteuid(17) == 0);
    CHECK(grantpt(master) == 0);
    CHECK(seteuid(getuid()) == 0 && setegid(getgid()) == 0);
    CHECK(open(path, O_RDWR | O_NOCTTY) == -1 && errno == EACCES);
    struct stat status;
    CHECK(stat(path, &status) == 0 && S_ISCHR(status.st_mode));
    CHECK(status.st_uid == getuid() && status.st_gid == getgid() && (status.st_mode & 0777) == 0600);
    int duplicate = dup(master);
    CHECK(duplicate >= 0 && close(master) == 0);
    CHECK(unlockpt(duplicate) == 0);
    CHECK(seteuid(17) == 0);
    CHECK(open(path, O_RDWR | O_NOCTTY) == -1 && errno == EACCES);
    CHECK(seteuid(getuid()) == 0);
    int slave = open(path, O_RDWR | O_NOCTTY | O_NONBLOCK);
    CHECK(slave >= 0);
    CHECK(unlockpt(slave) == -1 && errno == EINVAL);

    char bytes[8];
    CHECK(read(slave, bytes, sizeof bytes) == -1 && errno == EAGAIN);
    CHECK(write(duplicate, "in", 2) == 2);
    CHECK(read(slave, bytes, sizeof bytes) == 2 && memcmp(bytes, "in", 2) == 0);
    CHECK(write(slave, "out", 3) == 3);
    CHECK(read(duplicate, bytes, sizeof bytes) == 3 && memcmp(bytes, "out", 3) == 0);

    int others[7];
    for (unsigned i = 0; i < sizeof others / sizeof others[0]; i++) {
        others[i] = posix_openpt(O_RDWR);
        CHECK(others[i] >= 0);
    }
    CHECK(posix_openpt(O_RDWR) == -1 && errno == EAGAIN);
    for (unsigned i = 0; i < sizeof others / sizeof others[0]; i++)
        CHECK(close(others[i]) == 0);

    CHECK(write(duplicate, "end", 3) == 3 && close(duplicate) == 0);
    CHECK(open(path, O_RDWR | O_NOCTTY) == -1 && errno == ENOENT);
    CHECK(read(slave, bytes, sizeof bytes) == 3 && memcmp(bytes, "end", 3) == 0);
    CHECK(read(slave, bytes, sizeof bytes) == 0 && close(slave) == 0);

    CHECK(write(STDOUT_FILENO, "pty ok\n", 7) == 7);
    _Exit(0);
}

#include <dirent.h>
#include <errno.h>
#include <fcntl.h>
#include <limits.h>
#include <poll.h>
#include <stdlib.h>
#include <string.h>
#include <sys/select.h>
#include <sys/stat.h>
#include <sys/wait.h>
#include <time.h>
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

    struct pollfd ends[] = {{duplicate, POLLIN | POLLOUT, 0}, {slave, POLLIN | POLLOUT, 0}};
    CHECK(poll(ends, 2, 0) == 2 && ends[0].revents == POLLOUT && ends[1].revents == POLLOUT);
    fd_set input;
    FD_ZERO(&input);
    FD_SET(slave, &input);
    struct timeval immediate = {0, 0};
    CHECK(select(slave + 1, &input, NULL, NULL, &immediate) == 0 && !FD_ISSET(slave, &input));

    int sync[2];
    CHECK(pipe(sync) == 0);
    pid_t reader = fork();
    CHECK(reader >= 0);
    if (reader == 0) {
        char byte;
        CHECK(close(sync[0]) == 0 && write(sync[1], "r", 1) == 1 && close(sync[1]) == 0);
        struct pollfd waiting = {slave, POLLIN, 0};
        CHECK(poll(&waiting, 1, 2000) == 1 && waiting.revents == POLLIN);
        CHECK(read(slave, &byte, 1) == 1 && byte == 'w');
        _Exit(0);
    }
    char byte;
    CHECK(close(sync[1]) == 0 && read(sync[0], &byte, 1) == 1 && close(sync[0]) == 0);
    const struct timespec delay = {0, 20000000};
    CHECK(nanosleep(&delay, NULL) == 0);
    CHECK(write(duplicate, "w", 1) == 1);
    int status_code;
    CHECK(waitpid(reader, &status_code, 0) == reader && WIFEXITED(status_code) && WEXITSTATUS(status_code) == 0);

    char bytes[8];
    CHECK(read(slave, bytes, sizeof bytes) == -1 && errno == EAGAIN);
    CHECK(write(duplicate, "in", 2) == 2);
    CHECK(read(slave, bytes, sizeof bytes) == 2 && memcmp(bytes, "in", 2) == 0);
    CHECK(write(slave, "out", 3) == 3);
    CHECK(read(duplicate, bytes, sizeof bytes) == 3 && memcmp(bytes, "out", 3) == 0);

    char block[256] = {0};
    for (unsigned index = 0; index < 4096 / sizeof block; index++)
        CHECK(write(duplicate, block, sizeof block) == sizeof block);
    CHECK(poll(ends, 2, 0) == 1 && ends[0].revents == 0 && ends[1].revents == (POLLIN | POLLOUT));
    CHECK(read(slave, block, sizeof block) == sizeof block);
    CHECK(poll(ends, 2, 0) == 2 && ends[0].revents == POLLOUT);
    for (unsigned index = 1; index < 4096 / sizeof block; index++)
        CHECK(read(slave, block, sizeof block) == sizeof block);

    int others[7];
    for (unsigned i = 0; i < sizeof others / sizeof others[0]; i++) {
        others[i] = posix_openpt(O_RDWR);
        CHECK(others[i] >= 0);
    }
    CHECK(posix_openpt(O_RDWR) == -1 && errno == EAGAIN);
    for (unsigned i = 0; i < sizeof others / sizeof others[0]; i++)
        CHECK(close(others[i]) == 0);

    int read_only = open(path, O_RDONLY | O_NOCTTY | O_NONBLOCK);
    CHECK(read_only >= 0);
    CHECK(write(duplicate, "end", 3) == 3 && close(duplicate) == 0);
    CHECK(open(path, O_RDWR | O_NOCTTY) == -1 && errno == ENOENT);
    CHECK(poll(&ends[1], 1, 0) == 1 && ends[1].revents == (POLLIN | POLLHUP | POLLERR));
    CHECK(read(slave, bytes, sizeof bytes) == 3 && memcmp(bytes, "end", 3) == 0);
    CHECK(poll(&ends[1], 1, 0) == 1 && ends[1].revents == (POLLIN | POLLHUP | POLLERR));
    struct pollfd hangup = {read_only, POLLIN | POLLOUT, 0};
    CHECK(poll(&hangup, 1, 0) == 1 && hangup.revents == (POLLIN | POLLHUP));
    CHECK(write(slave, "x", 1) == -1 && errno == EIO);
    CHECK(close(read_only) == 0);
    FD_ZERO(&input);
    FD_SET(slave, &input);
    CHECK(select(slave + 1, &input, NULL, NULL, &immediate) == 1 && FD_ISSET(slave, &input));
    CHECK(read(slave, bytes, sizeof bytes) == 0 && close(slave) == 0);

    CHECK(write(STDOUT_FILENO, "pty ok\n", 7) == 7);
    _Exit(0);
}

#include <devctl.h>
#include <errno.h>
#include <fcntl.h>
#include <stdlib.h>
#include <string.h>
#include <termios.h>
#include <unistd.h>

#define CHECK(condition) do { if (!(condition)) _Exit(__LINE__); } while (0)

void _start(void) {
    const int tty = open("/dev/tty", O_RDWR);
    CHECK(tty >= 0);
    CHECK(_POSIX_DEVICE_CONTROL == 202405L);
    CHECK(sysconf(_SC_DEVICE_CONTROL) == _POSIX_DEVICE_CONTROL);
    struct termios original, attrs;
    struct winsize initial, updated, actual;
    int info = 123;
    errno = EBUSY;

    CHECK(posix_devctl(tty, DCPU32_DCMD_TCGETATTR, &original, sizeof original, &info) == 0);
    CHECK(tcgetattr(tty, &attrs) == 0);
    CHECK(attrs.c_lflag == original.c_lflag);
    CHECK(info == 123 && errno == EBUSY);
    attrs.c_lflag ^= ECHO;
    CHECK(posix_devctl(tty, DCPU32_DCMD_TCSETATTR, &attrs, sizeof attrs, NULL) == 0);
    CHECK(tcgetattr(tty, &attrs) == 0 && (attrs.c_lflag ^ original.c_lflag) == ECHO);
    CHECK(posix_devctl(tty, DCPU32_DCMD_TCSETATTR, &original, sizeof original, NULL) == 0);

    _Alignas(struct winsize) unsigned char storage[sizeof initial + 2];
    memset(storage, 0xA5, sizeof storage);
    CHECK(posix_devctl(tty, DCPU32_DCMD_TCGETWINSIZE, storage + 1, sizeof initial + 1, NULL) == 0);
    CHECK(storage[0] == 0xA5 && storage[sizeof storage - 1] == 0xA5);
    memcpy(&initial, storage + 1, sizeof initial);
    updated = (struct winsize){31, 97};
    memcpy(storage + 1, &updated, sizeof updated);
    CHECK(posix_devctl(tty, DCPU32_DCMD_TCSETWINSIZE, storage + 1, sizeof updated, NULL) == 0);
    CHECK(tcgetwinsize(tty, &actual) == 0);
    CHECK(actual.ws_row == updated.ws_row && actual.ws_col == updated.ws_col);
    CHECK(posix_devctl(tty, DCPU32_DCMD_TCSETWINSIZE, &initial, sizeof initial, NULL) == 0);

    errno = EBUSY;
    CHECK(posix_devctl(tty, DCPU32_DCMD_TCGETWINSIZE, &actual, sizeof actual - 1, NULL) == EINVAL);
    CHECK(posix_devctl(tty, DCPU32_DCMD_TCSETATTR, NULL, sizeof attrs, NULL) == EINVAL);
    CHECK(posix_devctl(tty, -1, NULL, 0, NULL) == EINVAL);
    CHECK(posix_devctl(-1, DCPU32_DCMD_TCGETATTR, &attrs, sizeof attrs, NULL) == EBADF);
    CHECK(posix_devctl(-1, -1, NULL, 0, NULL) == EBADF);
    CHECK(actual.ws_row == updated.ws_row && actual.ws_col == updated.ws_col);

    int pipefd[2];
    CHECK(pipe(pipefd) == 0);
    CHECK(posix_devctl(pipefd[0], DCPU32_DCMD_TCGETATTR, &attrs, sizeof attrs, NULL) == ENOTTY);
    CHECK(close(pipefd[0]) == 0 && close(pipefd[1]) == 0);
    CHECK(errno == EBUSY);
    CHECK(close(tty) == 0);
    CHECK(write(1, "devctl ok\n", 10) == 10);
    _Exit(0);
}

#include <errno.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/resource.h>
#include <sys/stat.h>
#include <sys/wait.h>
#include <unistd.h>
#include <utmpx.h>

#define CHECK(condition) do { \
    if (!(condition)) { dprintf(2, "utmpx line %d errno %d\n", __LINE__, errno); _Exit(1); } \
} while (0)

static const char directory[] = "/tmp/.dcpu32-accounting";
static const char file[] = "/tmp/.dcpu32-accounting/utmpx";

static void waited(pid_t child)
{
    int status;
    CHECK(child > 0 && waitpid(child, &status, 0) == child);
    CHECK(WIFEXITED(status) && WEXITSTATUS(status) == 0);
}

void _start(void)
{
    struct utmpx login = {
        .ut_user = "login", .ut_id = {'t', 't', 'y', '0'}, .ut_line = "tty0",
        .ut_pid = 31, .ut_type = LOGIN_PROCESS, .ut_tv = {123, 42}
    };
    struct utmpx boot;
    boot.ut_type = BOOT_TIME;
    boot.ut_tv = (struct timeval){.tv_sec = 1LL << 33, .tv_usec = 25};
    CHECK(geteuid() == 0);
    umask(022);
    CHECK(getutxent() == NULL);

    CHECK(symlink("/tmp", directory) == 0);
    CHECK(pututxline(&login) == NULL);
    CHECK(access("/tmp/utmpx", F_OK) == -1 && errno == ENOENT);
    CHECK(unlink(directory) == 0);

    CHECK(pututxline(&login) != NULL);
    CHECK(signal(SIGXFSZ, SIG_IGN) != SIG_ERR);
    struct stat status;
    struct rlimit original, limited;
    CHECK(stat(file, &status) == 0 && status.st_size > 0);
    CHECK(getrlimit(RLIMIT_FSIZE, &original) == 0);
    limited = original;
    limited.rlim_cur = status.st_size * 3 / 4;
    CHECK(setrlimit(RLIMIT_FSIZE, &limited) == 0);
    struct utmpx changed = login;
    changed.ut_type = USER_PROCESS;
    changed.ut_pid = 99;
    CHECK(pututxline(&changed) == NULL && errno == EFBIG);
    CHECK(setrlimit(RLIMIT_FSIZE, &original) == 0);
    setutxent();
    struct utmpx *record = getutxent();
    CHECK(record != NULL && record->ut_type == LOGIN_PROCESS && record->ut_pid == 31);
    CHECK(record->ut_tv.tv_sec == 123 && record->ut_tv.tv_usec == 42);

    /* A caller may edit the library's last result and pass it back. */
    record->ut_type = USER_PROCESS;
    memcpy(record->ut_user, "guest", 6);
    CHECK(pututxline(record) != NULL);
    CHECK(pututxline(&boot) != NULL);

    struct utmpx key;
    key.ut_type = INIT_PROCESS;
    memcpy(key.ut_id, "tty0", 4);
    setutxent();
    record = getutxid(&key);
    CHECK(record != NULL && record->ut_type == USER_PROCESS && !strcmp(record->ut_user, "guest"));
    CHECK(getutxid(&key) == NULL);
    endutxent();
    memcpy(key.ut_line, "tty0", 5);
    record = getutxline(&key);
    CHECK(record != NULL && record->ut_pid == 31);
    boot.ut_type = BOOT_TIME;
    record = getutxid(&boot);
    CHECK(record != NULL && record->ut_tv.tv_sec == (1LL << 33) && record->ut_tv.tv_usec == 25);
    CHECK(getutxent() == NULL);

    pid_t child = fork();
    CHECK(child >= 0);
    if (child == 0) {
        CHECK(setuid(1000) == 0);
        CHECK(pututxline(&login) == NULL && errno == EPERM);
        record = getutxent();
        CHECK(record != NULL && record->ut_type == USER_PROCESS);
        _Exit(0);
    }
    waited(child);

    struct utmpx dead;
    dead.ut_type = DEAD_PROCESS;
    dead.ut_pid = 31;
    dead.ut_tv = (struct timeval){.tv_sec = 125};
    memcpy(dead.ut_id, "tty0", 4);
    setutxent();
    CHECK(pututxline(&dead) != NULL);
    setutxent();
    CHECK(getutxline(&key) == NULL);
    setutxent();
    record = getutxid(&key);
    CHECK(record != NULL && record->ut_type == DEAD_PROCESS && record->ut_line[0] == 0);
    CHECK(getutxent() != NULL && getutxent() == NULL);
    endutxent();

    CHECK(unlink(file) == 0 && rmdir(directory) == 0);
    CHECK(write(1, "utmpx ok\n", 9) == 9);
    _Exit(0);
}

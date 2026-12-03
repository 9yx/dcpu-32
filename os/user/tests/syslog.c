#include <errno.h>
#include <fcntl.h>
#include <pthread.h>
#include <stdlib.h>
#include <syslog.h>
#include <unistd.h>

#define CHECK(condition) do { if (!(condition)) _Exit(__LINE__); } while (0)

static void *worker(void *unused) {
    (void)unused;
    syslog(LOG_LOCAL1 | LOG_WARNING, "worker\nesc\033");
    return NULL;
}

void _start(void) {
    CHECK(close(STDERR_FILENO) == 0);
    openlog("probe", LOG_PID | LOG_NDELAY | LOG_CONS | LOG_NOWAIT, LOG_LOCAL3);
    int descriptor = open("/dev/null", O_RDONLY);
    CHECK(descriptor == STDERR_FILENO && close(descriptor) == 0);
    CHECK(setlogmask(LOG_UPTO(LOG_WARNING)) == LOG_UPTO(LOG_DEBUG));
    CHECK(setlogmask(0) == LOG_UPTO(LOG_WARNING));

    errno = EACCES;
    syslog(LOG_ERR, "%2$d %1$s %m %%m", "details", 19);
    CHECK(errno == EACCES);
    syslog(LOG_DEBUG, "excluded");

    pthread_t thread;
    CHECK(pthread_create(&thread, NULL, worker, NULL) == 0);
    CHECK(pthread_join(thread, NULL) == 0);

    closelog();
    CHECK(setlogmask(0) == LOG_UPTO(LOG_WARNING));
    syslog(LOG_ERR, "default tag");
    CHECK(write(1, "syslog ok\n", 10) == 10);
    _Exit(0);
}

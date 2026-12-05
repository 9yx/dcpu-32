#include <errno.h>
#include <fcntl.h>
#include <pthread.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <sys/wait.h>
#include <unistd.h>
#include <wordexp.h>

#define check(condition) do { \
    if (!(condition)) { dprintf(2, "cancel-wordexp line %d errno %d\n", __LINE__, errno); _Exit(99); } \
} while (0)

static void *expand(void *arg) {
    check(sysconf(_SC_OPEN_MAX) > 0);
    wordexp("$(/bin/echo $$ >/tmp/wordexp-ready; read value </tmp/wordexp-release)", arg, WRDE_REUSE);
    check(0 && "wordexp returned before cancellation");
    return NULL;
}

void _start(void) {
    wordexp_t result;
    check(wordexp("kept", &result, WRDE_NOCMD) == 0);
    char **original = result.we_wordv;
    int test[2];
    check(pipe(test) == 0 && close(test[0]) == 0 && close(test[1]) == 0);
    check(mkfifo("/tmp/wordexp-ready", 0600) == 0 && mkfifo("/tmp/wordexp-release", 0600) == 0);

    pthread_t thread;
    check(pthread_create(&thread, NULL, expand, &result) == 0);
    int ready = open("/tmp/wordexp-ready", O_RDONLY);
    check(ready >= 0);
    char pid_text[32] = {0};
    check(read(ready, pid_text, sizeof(pid_text) - 1) > 0);
    check(close(ready) == 0);
    pid_t helper = (pid_t)strtol(pid_text, NULL, 10);
    check(helper > 0 && waitpid(helper, NULL, WNOHANG) == 0);
    // The substitution stays blocked until the test opens its release FIFO.
    check(pthread_cancel(thread) == 0);
    void *status;
    check(pthread_join(thread, &status) == 0 && status == PTHREAD_CANCELED);
    check(waitpid(helper, NULL, WNOHANG) == -1 && errno == ECHILD);
    int reused[2];
    check(pipe(reused) == 0 && reused[0] == test[0] && reused[1] == test[1]);
    check(close(reused[0]) == 0 && close(reused[1]) == 0);
    check(result.we_wordv == original && result.we_wordc == 1 && strcmp(original[0], "kept") == 0);
    wordfree(&result);

    int release = open("/tmp/wordexp-release", O_WRONLY);
    check(release >= 0 && write(release, "go\n", 3) == 3 && close(release) == 0);
    check(unlink("/tmp/wordexp-ready") == 0 && unlink("/tmp/wordexp-release") == 0);
    static const char ok[] = "cancel-wordexp ok\n";
    check(write(1, ok, sizeof(ok) - 1) == sizeof(ok) - 1);
    _Exit(0);
}

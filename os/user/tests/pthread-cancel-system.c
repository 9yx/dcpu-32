#include <errno.h>
#include <fcntl.h>
#include <pthread.h>
#include <signal.h>
#include <stdlib.h>
#include <sys/shm.h>
#include <sys/stat.h>
#include <sys/wait.h>
#include <unistd.h>

#define TEXT_(n) #n
#define TEXT(n) TEXT_(n)
#define check(condition) do { \
    if (!(condition)) { \
        static const char message[] = "cancel-system failed at line " TEXT(__LINE__) "\n"; \
        write(2, message, sizeof(message) - 1); \
        _Exit(99); \
    } \
} while (0)

static void handler(int signal) { (void)signal; }

static void check_mask(void *arg) {
    (void)arg;
    sigset_t mask;
    check(pthread_sigmask(SIG_SETMASK, NULL, &mask) == 0);
    check(sigismember(&mask, SIGCHLD) == 0);
}

static void *command(void *line) {
    pthread_cleanup_push(check_mask, NULL);
    system(line);
    pthread_cleanup_pop(0);
    check(0 && "system returned before cancellation");
    return NULL;
}

static void *pending_command(void *arg) {
    (void)arg;
    check(pthread_cancel(pthread_self()) == 0);
    return command("exit 42");
}

static pthread_t start(char *line, const char *fifo) {
    pthread_t thread;
    check(mkfifo(fifo, 0600) == 0);
    check(pthread_create(&thread, NULL, command, line) == 0);
    int ready = open(fifo, O_RDONLY);
    char byte;
    check(ready >= 0 && read(ready, &byte, 1) == 0);
    check(close(ready) == 0 && unlink(fifo) == 0);
    return thread;
}

static void cancel(pthread_t thread) {
    void *result;
    check(pthread_cancel(thread) == 0);
    check(pthread_join(thread, &result) == 0 && result == PTHREAD_CANCELED);
}

static void check_signals(void (*expected)(int)) {
    struct sigaction action;
    check(sigaction(SIGINT, NULL, &action) == 0 && action.sa_handler == expected);
    check(sigaction(SIGQUIT, NULL, &action) == 0 && action.sa_handler == expected);
}

struct fork_io { char *shared; int announce, wait; };

static void *fork_worker(void *arg) {
    struct fork_io io = *(struct fork_io *)arg;
    pid_t pid = _Fork();
    check(pid >= 0);
    if (pid == 0) {
        *io.shared = 'R';
        check(write(io.announce, "x", 1) == 1 && read(io.wait, io.shared, 1) == 1);
        _Exit(0);
    }
    int status;
    check(waitpid(pid, &status, 0) == pid && status == 0);
    return NULL;
}

static void check_worker_fork(void) {
    int id = shmget(IPC_PRIVATE, 4096, 0600);
    check(id >= 0);
    char *shared = shmat(id, NULL, 0);
    check(shared != (void *)-1);
    int ready[2], release[2];
    check(pipe(ready) == 0 && pipe(release) == 0);
    struct fork_io io = {shared, ready[1], release[0]};
    pthread_t worker;
    check(pthread_create(&worker, NULL, fork_worker, &io) == 0);
    char byte;
    struct shmid_ds info;
    check(read(ready[0], &byte, 1) == 1 && *shared == 'R');
    check(shmctl(id, IPC_STAT, &info) == 0 && info.shm_nattch == 2);
    check(write(release[1], "D", 1) == 1);
    check(pthread_join(worker, NULL) == 0 && *shared == 'D');
    check(shmctl(id, IPC_STAT, &info) == 0 && info.shm_nattch == 1);
    check(shmdt(shared) == 0 && shmctl(id, IPC_RMID, NULL) == 0);
    check(close(ready[0]) == 0 && close(ready[1]) == 0);
    check(close(release[0]) == 0 && close(release[1]) == 0);
}

void _start(void) {
    check(system("exit 37") == (37 << 8));
    int input[2];
    check(pipe(input) == 0 && dup2(input[0], STDIN_FILENO) == STDIN_FILENO);
    check(close(input[0]) == 0);
    struct sigaction action = { .sa_handler = handler };
    check(sigemptyset(&action.sa_mask) == 0);
    check(sigaction(SIGINT, &action, NULL) == 0 && sigaction(SIGQUIT, &action, NULL) == 0);

    pthread_t pending;
    void *result;
    check(pthread_create(&pending, NULL, pending_command, NULL) == 0);
    check(pthread_join(pending, &result) == 0 && result == PTHREAD_CANCELED);
    check_signals(handler);
    check(waitpid(-1, NULL, WNOHANG) == -1 && errno == ECHILD);

    // Both shell commands have started and cannot run to completion without input.
    pthread_t first = start("true >/tmp/system-1; read value", "/tmp/system-1");
    pthread_t second = start("true >/tmp/system-2; read value", "/tmp/system-2");
    check_signals(SIG_IGN);
    cancel(first);
    check_signals(SIG_IGN);
    check(waitpid(-1, NULL, WNOHANG) == 0);
    cancel(second);
    check_signals(handler);
    check(waitpid(-1, NULL, WNOHANG) == -1 && errno == ECHILD);

    check(close(input[1]) == 0 && close(STDIN_FILENO) == 0);
    check(system("exit 37") == (37 << 8));
    check_signals(handler);
    check_worker_fork();
    static const char ok[] = "cancel-system ok\n";
    check(write(1, ok, sizeof(ok) - 1) == sizeof(ok) - 1);
    _Exit(0);
}

#include <pthread.h>
#include <sched.h>
#include <stdlib.h>
#include <unistd.h>
#include <sys/wait.h>

static void check(int ok) { if (!ok) _Exit(1); }

static void *churn(void *argument) {
    unsigned char tag = *(unsigned char *)argument;
    for (unsigned i = 0; i < 80; ++i) {
        size_t n = 64 + i * 7;
        unsigned char *p = malloc(n);
        check(p != 0);
        for (size_t j = 0; j < n; ++j) p[j] = tag;
        sched_yield();
        p = realloc(p, n + 4096);
        check(p != 0);
        for (size_t j = 0; j < n; ++j) check(p[j] == tag);
        free(p);
    }
    unsigned char *result = malloc(1);
    check(result != 0);
    *result = tag;
    return result;
}

static void callback(void) {
    unsigned char *p = malloc(4096);
    check(p != 0);
    *(volatile unsigned char *)p = 1;
    free(p);
}

void _start(void) {
    pthread_t workers[3];
    unsigned char tags[] = {11, 22, 33};
    check(pthread_atfork(callback, callback, callback) == 0);
    for (int i = 0; i < 3; ++i)
        check(pthread_create(&workers[i], 0, churn, &tags[i]) == 0);
    pid_t child = fork();
    check(child >= 0);
    if (!child) { callback(); _Exit(0); }
    int status;
    check(waitpid(child, &status, 0) == child && WIFEXITED(status) && WEXITSTATUS(status) == 0);
    for (int i = 0; i < 3; ++i) {
        void *result;
        check(pthread_join(workers[i], &result) == 0 && *(unsigned char *)result == tags[i]);
        free(result);
    }
    write(1, "heap ok\n", 8);
    _Exit(0);
}

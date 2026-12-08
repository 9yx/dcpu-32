#include <assert.h>
#include <dlfcn.h>
#include <pthread.h>
#include <stdio.h>
#include <stdlib.h>
#include <unistd.h>

_Thread_local int shared_value = 18;

struct tls_functions {
    int *(*local)(void);
    int *(*shared)(void);
};

static void *run(void *argument) {
    const struct tls_functions *functions = argument;
    assert(*functions->local() == 47);
    assert(functions->shared() == &shared_value && shared_value == 18);
    *functions->local() = 63;
    *functions->shared() = 26;
    assert(*functions->local() == 63 && shared_value == 26);
    return NULL;
}

void _start(void) {
    shared_value = 91;
    for (int i = 0; i < 3; ++i) {
        void *handle = dlopen("/libemutls.so", RTLD_NOW | RTLD_LOCAL);
        if (!handle) dprintf(STDERR_FILENO, "%s\n", dlerror());
        assert(handle);
        struct tls_functions functions = {
            .local = (int *(*)(void))dlsym(handle, "module_local"),
            .shared = (int *(*)(void))dlsym(handle, "module_shared"),
        };
        assert(functions.local && functions.shared);
        assert(*functions.local() == 47);
        assert(functions.shared() == &shared_value && shared_value == 91);
        *functions.local() = 54;
        pthread_t thread;
        assert(pthread_create(&thread, NULL, run, &functions) == 0);
        assert(pthread_join(thread, NULL) == 0);
        assert(*functions.local() == 54 && shared_value == 91);
        assert(dlclose(handle) == 0);
    }

    static const char message[] = "pthread-emutls-dynamic: ok\n";
    assert(write(STDOUT_FILENO, message, sizeof(message) - 1) == sizeof(message) - 1);
    _Exit(0);
}

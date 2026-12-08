#include <assert.h>
#include <errno.h>
#include <iconv.h>
#include <pthread.h>
#include <sched.h>
#include <stdlib.h>
#include <sys/wait.h>
#include <unistd.h>

enum { WORKERS = 8, ROUNDS = 256 };
static pthread_barrier_t ready;

static void check_conversion(iconv_t converter, unsigned char latin1) {
    char source[] = { (char)latin1 };
    char destination[2];
    char *input = source;
    char *output = destination;
    size_t input_left = sizeof(source);
    size_t output_left = sizeof(destination);
    assert(iconv(converter, &input, &input_left, &output, &output_left) == 0);
    assert(input == source + sizeof(source) && input_left == 0);
    assert(output == destination + sizeof(destination) && output_left == 0);
    assert((unsigned char)destination[0] == 0xc3);
    assert((unsigned char)destination[1] == (latin1 & 0x3f) + 0x80);
}

static void *convert(void *argument) {
    unsigned char latin1 = *(unsigned char *)argument;
    iconv_t retained = iconv_open("UTF-8", "ISO-8859-1");
    assert(retained != (iconv_t)-1);
    int status = pthread_barrier_wait(&ready);
    assert(status == 0 || status == PTHREAD_BARRIER_SERIAL_THREAD);

    for (unsigned round = 0; round < ROUNDS; ++round) {
        iconv_t temporary = iconv_open("UTF-8", "ISO-8859-1");
        assert(temporary != (iconv_t)-1 && temporary != retained);
        assert(sched_yield() == 0);
        check_conversion(temporary, latin1);
        assert(iconv_close(temporary) == 0);
        check_conversion(retained, latin1);
    }

    assert(iconv_close(retained) == 0);
    return argument;
}

void _start(void) {
    iconv_t inherited = iconv_open("UTF-8", "ISO-8859-1");
    assert(inherited != (iconv_t)-1);
    pid_t child = fork();
    assert(child >= 0);
    if (child == 0) {
        check_conversion(inherited, 0xf1);
        assert(iconv_close(inherited) == 0);
        _Exit(0);
    }
    int status;
    assert(waitpid(child, &status, 0) == child && WIFEXITED(status) && WEXITSTATUS(status) == 0);
    check_conversion(inherited, 0xf2);
    assert(iconv_close(inherited) == 0);

    pthread_t workers[WORKERS];
    unsigned char inputs[WORKERS];
    assert(pthread_barrier_init(&ready, NULL, WORKERS) == 0);
    for (unsigned i = 0; i < WORKERS; ++i) {
        inputs[i] = 0xe0 + i;
        assert(pthread_create(&workers[i], NULL, convert, &inputs[i]) == 0);
    }
    for (unsigned i = 0; i < WORKERS; ++i) {
        void *result;
        assert(pthread_join(workers[i], &result) == 0 && result == &inputs[i]);
    }
    assert(pthread_barrier_destroy(&ready) == 0);
    assert(iconv_close((iconv_t)-1) == -1 && errno == EBADF);
    assert(write(1, "iconv ok\n", 9) == 9);
    _Exit(0);
}

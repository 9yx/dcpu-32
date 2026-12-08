#include <assert.h>
#include <pthread.h>
#include <sched.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>

enum { WORKERS = 8, ROUNDS = 32 };
static pthread_barrier_t ready;

struct sample {
    time_t instant;
    int hour;
    int daylight;
    long offset;
    const char *zone;
    const char *date;
    const char *text;
};

static const struct sample samples[] = {
    {1710053999, 1, 0, -18000, "EST", "2024-03-10 01:59:59 -0500 EST",
     "Sun Mar 10 01:59:59 2024\n"},
    {1710054000, 3, 1, -14400, "EDT", "2024-03-10 03:00:00 -0400 EDT",
     "Sun Mar 10 03:00:00 2024\n"},
};

static void check_local(const struct sample *sample, struct tm *result) {
    assert(localtime_r(&sample->instant, result) == result);
    assert(result->tm_year == 124 && result->tm_mon == 2 && result->tm_mday == 10);
    assert(result->tm_hour == sample->hour && result->tm_isdst == sample->daylight);
    assert(result->tm_gmtoff == sample->offset && strcmp(result->tm_zone, sample->zone) == 0);
}

static void *convert(void *argument) {
    unsigned index = *(unsigned *)argument;
    int status = pthread_barrier_wait(&ready);
    assert(status == 0 || status == PTHREAD_BARRIER_SERIAL_THREAD);

    for (unsigned round = 0; round < ROUNDS; ++round) {
        const struct sample *sample = &samples[(index + round) % 2];
        struct tm local, utc;
        char formatted[32], text[27];
        check_local(sample, &local);
        assert(sched_yield() == 0);
        assert(gmtime_r(&sample->instant, &utc) == &utc);
        assert(utc.tm_hour == 6 + sample->daylight && strcmp(utc.tm_zone, "UTC") == 0);
        assert(strftime(formatted, sizeof(formatted), "%F %T %z %Z", &local) == strlen(sample->date));
        assert(strcmp(formatted, sample->date) == 0);
        text[26] = '!';
        assert(ctime_r(&sample->instant, text) == text);
        assert(strcmp(text, sample->text) == 0 && text[26] == '!');
        assert(mktime(&local) == sample->instant);
    }
    return argument;
}

void _start(void) {
    assert(setenv("TZ", "UTC0", 1) == 0);
    tzset();
    assert(setenv("TZ", "EST5EDT,M3.2.0,M11.1.0", 1) == 0);
    struct tm result;
    check_local(&samples[0], &result);
    assert(strcmp(tzname[0], "UTC") == 0 && timezone == 0 && daylight == 0);

    pthread_t workers[WORKERS];
    unsigned indices[WORKERS];
    assert(pthread_barrier_init(&ready, NULL, WORKERS) == 0);
    for (unsigned i = 0; i < WORKERS; ++i) {
        indices[i] = i;
        assert(pthread_create(&workers[i], NULL, convert, &indices[i]) == 0);
    }
    for (unsigned i = 0; i < WORKERS; ++i) {
        void *returned;
        assert(pthread_join(workers[i], &returned) == 0 && returned == &indices[i]);
    }
    assert(pthread_barrier_destroy(&ready) == 0);
    assert(write(1, "calendar ok\n", 12) == 12);
    _Exit(0);
}

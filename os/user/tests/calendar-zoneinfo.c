#include <pthread.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>

static void check(int ok, const char *why)
{
    if (!ok) {
        write(1, why, strlen(why));
        _Exit(1);
    }
}

static void *read_historical_zone(void *unused)
{
    (void)unused;
    time_t epoch = 0;
    for (int i = 0; i < 32; ++i) {
        struct tm old;
        check(localtime_r(&epoch, &old) == &old, "worker conversion failed\n");
        sched_yield();
        check(!strcmp(old.tm_zone, "BST"), "worker abbreviation failed\n");
    }
    return 0;
}

void _start(void)
{
    time_t epoch = 0, winter = 1705276800, summer = 1721001600;
    struct tm old, modern, daylight_tm, fallback;
    char text[48];
    check(setenv("TZ", "UTC0", 1) == 0, "environment failed\n");
    tzset();
    check(setenv("TZ", "Europe/London", 1) == 0, "environment failed\n");
    check(localtime_r(&epoch, &old) == &old &&
          old.tm_hour == 1 && old.tm_gmtoff == 3600 && old.tm_isdst == 0,
          "historical offset failed\n");
    check(localtime_r(&winter, &modern) == &modern &&
          modern.tm_gmtoff == 0 && modern.tm_isdst == 0 &&
          !strcmp(modern.tm_zone, "GMT") && !strcmp(old.tm_zone, "BST"),
          "historical abbreviation failed\n");
    pthread_t worker;
    check(pthread_create(&worker, 0, read_historical_zone, 0) == 0,
          "worker start failed\n");
    for (int i = 0; i < 32; ++i) {
        check(localtime_r(&winter, &modern) == &modern && !strcmp(modern.tm_zone, "GMT"),
              "parallel conversion failed\n");
        sched_yield();
        check(!strcmp(old.tm_zone, "BST"), "parallel abbreviation failed\n");
    }
    check(pthread_join(worker, 0) == 0, "worker join failed\n");
    check(!strcmp(tzname[0], "UTC") && timezone == 0 && daylight == 0,
          "localtime_r published globals\n");
    check(localtime_r(&summer, &daylight_tm) == &daylight_tm &&
          daylight_tm.tm_gmtoff == 3600 && daylight_tm.tm_isdst == 1 &&
          !strcmp(daylight_tm.tm_zone, "BST"), "summer conversion failed\n");
    check(mktime(&old) == epoch && mktime(&modern) == winter &&
          mktime(&daylight_tm) == summer, "mktime failed\n");
    check(daylight == 1 && !strcmp(tzname[0], "GMT") && !strcmp(tzname[1], "BST"),
          "public timezone failed\n");
    check(strftime(text, sizeof(text), "%z %Z", &old) == 9 && !strcmp(text, "+0100 BST"),
          "historical formatting failed\n");
    check(strptime("BST", "%Z", &fallback) != 0 && fallback.tm_gmtoff == 3600 &&
          fallback.tm_isdst == 1, "abbreviation parsing failed\n");
    check(setenv("TZ", "Asia/Kathmandu", 1) == 0 &&
          localtime_r(&summer, &modern) == &modern &&
          modern.tm_gmtoff == 20700 && !strcmp(modern.tm_zone, "+0545"),
          "changed timezone failed\n");
    check(setenv("TZ", "GB", 1) == 0 && localtime_r(&epoch, &modern) == &modern &&
          modern.tm_gmtoff == 3600 && !strcmp(modern.tm_zone, "BST"),
          "timezone alias failed\n");
    check(setenv("TZ", "Europe/Missing", 1) == 0 &&
          localtime_r(&epoch, &fallback) == &fallback &&
          fallback.tm_gmtoff == 0 && !strcmp(fallback.tm_zone, "UTC"),
          "missing zone fallback failed\n");
    write(1, "libc zones ok\n", 14);
    _Exit(0);
}

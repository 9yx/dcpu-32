#include <fcntl.h>
#include <stdlib.h>
#include <sys/mman.h>
#include <time.h>
#include <unistd.h>

#if _POSIX_MONOTONIC_CLOCK != 202405L || _POSIX_SHARED_MEMORY_OBJECTS != 202405L || _POSIX_FSYNC != 202405L
#error Missing Issue 8 options in unistd.h
#endif
#if _POSIX_PRIORITY_SCHEDULING != 202405L || _POSIX_THREAD_PRIORITY_SCHEDULING != 202405L || _POSIX_THREAD_CPUTIME != 202405L
#error Missing scheduling or thread CPU-time options in unistd.h
#endif
#if _POSIX_JOB_CONTROL <= 0 || _POSIX_SAVED_IDS <= 0
#error Missing job control or saved IDs in unistd.h
#endif

void _start(void) {
    if (sysconf(_SC_MONOTONIC_CLOCK) != _POSIX_MONOTONIC_CLOCK ||
        sysconf(_SC_SHARED_MEMORY_OBJECTS) != _POSIX_SHARED_MEMORY_OBJECTS ||
        sysconf(_SC_FSYNC) != _POSIX_FSYNC ||
        sysconf(_SC_PRIORITY_SCHEDULING) != _POSIX_PRIORITY_SCHEDULING ||
        sysconf(_SC_THREAD_PRIORITY_SCHEDULING) != _POSIX_THREAD_PRIORITY_SCHEDULING ||
        sysconf(_SC_THREAD_CPUTIME) != _POSIX_THREAD_CPUTIME ||
        sysconf(_SC_JOB_CONTROL) != _POSIX_JOB_CONTROL ||
        sysconf(_SC_SAVED_IDS) != _POSIX_SAVED_IDS) _Exit(91);

    struct timespec now;
    uid_t r, e, s;
    if (clock_gettime(CLOCK_MONOTONIC, &now) || getpgrp() <= 0 || getpgid(0) != getpgrp() ||
        getresuid(&r, &e, &s) || r != getuid() || e != geteuid()) _Exit(92);
    int fd = shm_open("/feature-test", O_CREAT | O_EXCL | O_RDWR, 0600);
    if (fd < 0 || ftruncate(fd, 4096) || shm_unlink("/feature-test") || close(fd)) _Exit(93);
    fd = open("/tmp/feature-sync", O_CREAT | O_EXCL | O_RDWR, 0600);
    if (fd < 0 || write(fd, "x", 1) != 1 || fsync(fd) || close(fd) ||
        unlink("/tmp/feature-sync")) _Exit(94);
    if (s != 0 || seteuid(1000) || geteuid() != 1000 || seteuid(s) || geteuid() != s)
        _Exit(95);
    write(1, "sysconf-options ok\n", 19);
    _Exit(0);
}

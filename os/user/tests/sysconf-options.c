#include <errno.h>
#include <fcntl.h>
#include <limits.h>
#include <mqueue.h>
#include <pthread.h>
#include <regex.h>
#include <semaphore.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <sys/stat.h>
#include <sys/wait.h>
#include <time.h>
#include <unistd.h>

#if _POSIX_MONOTONIC_CLOCK != 202405L || _POSIX_SHARED_MEMORY_OBJECTS != 202405L || _POSIX_FSYNC != 202405L
#error Missing Issue 8 options in unistd.h
#endif
#if _POSIX_SYNCHRONIZED_IO != 202405L
#error Missing Synchronized Input and Output option in unistd.h
#endif
#if _POSIX_CLOCK_SELECTION != 202405L || _POSIX_TIMERS != 202405L
#error Missing Clock Selection or Timers option in unistd.h
#endif
#if _POSIX_TIMEOUTS != 202405L
#error Missing Timeouts option in unistd.h
#endif
#if _POSIX_MAPPED_FILES != 202405L || _POSIX_MEMORY_PROTECTION != 202405L
#error Missing Memory Mapped Files or Memory Protection option in unistd.h
#endif
#if _POSIX_REGEXP <= 0
#error Missing Regular Expression Handling option in unistd.h
#endif
#if _POSIX2_LOCALEDEF != 202405L
#error Missing Locale Creation Utilities option in unistd.h
#endif
#if _POSIX_PRIORITY_SCHEDULING != 202405L || _POSIX_THREAD_PRIORITY_SCHEDULING != 202405L || _POSIX_THREAD_CPUTIME != 202405L
#error Missing scheduling or thread CPU-time options in unistd.h
#endif
#if _POSIX_JOB_CONTROL <= 0 || _POSIX_SAVED_IDS <= 0
#error Missing job control or saved IDs in unistd.h
#endif
#if _POSIX_ADVISORY_INFO != 202405L
#error Missing Advisory Information option in unistd.h
#endif
#if _POSIX_THREAD_PROCESS_SHARED != 202405L
#error Missing Thread Process-Shared Synchronization option in unistd.h
#endif
#if _POSIX_SPAWN != 202405L || _POSIX_MESSAGE_PASSING != 202405L
#error Missing Spawn or Message Passing option in unistd.h
#endif
#if _POSIX_CHOWN_RESTRICTED != 1 || _POSIX_NO_TRUNC != 1
#error Missing pathname option constants in unistd.h
#endif

static struct timespec deadline_in_20ms(clockid_t clock, int failure) {
    struct timespec deadline;
    if (clock_gettime(clock, &deadline)) _Exit(failure);
    deadline.tv_nsec += 20000000;
    if (deadline.tv_nsec >= 1000000000) {
        deadline.tv_sec++;
        deadline.tv_nsec -= 1000000000;
    }
    return deadline;
}

static void check_clock_selection(void) {
    pthread_condattr_t attr;
    pthread_cond_t cond;
    pthread_mutex_t mutex = PTHREAD_MUTEX_INITIALIZER;
    clockid_t clock;
    if (pthread_condattr_init(&attr) ||
        pthread_condattr_getclock(&attr, &clock) || clock != CLOCK_REALTIME ||
        pthread_condattr_setclock(&attr, CLOCK_MONOTONIC) ||
        pthread_condattr_getclock(&attr, &clock) || clock != CLOCK_MONOTONIC ||
        pthread_cond_init(&cond, &attr) || pthread_condattr_destroy(&attr) ||
        pthread_mutex_lock(&mutex)) _Exit(126);

    struct timespec deadline = deadline_in_20ms(CLOCK_MONOTONIC, 127);
    struct timespec now;
    if (pthread_cond_timedwait(&cond, &mutex, &deadline) != ETIMEDOUT ||
        clock_gettime(CLOCK_MONOTONIC, &now) ||
        now.tv_sec < deadline.tv_sec ||
        (now.tv_sec == deadline.tv_sec && now.tv_nsec < deadline.tv_nsec)) _Exit(128);
    if (pthread_mutex_unlock(&mutex) || pthread_cond_destroy(&cond) ||
        pthread_mutex_destroy(&mutex)) _Exit(129);
}

static void check_timeouts(void) {
    sem_t sem;
    const struct timespec invalid = {0, 1000000000};
    const struct timespec expired = {0, 0};
    if (sem_init(&sem, 0, 0) ||
        sem_timedwait(&sem, &invalid) != -1 || errno != EINVAL) _Exit(130);

    struct timespec deadline = deadline_in_20ms(CLOCK_REALTIME, 131);
    struct timespec now;
    if (sem_timedwait(&sem, &deadline) != -1 || errno != ETIMEDOUT ||
        clock_gettime(CLOCK_REALTIME, &now) ||
        now.tv_sec < deadline.tv_sec ||
        (now.tv_sec == deadline.tv_sec && now.tv_nsec < deadline.tv_nsec)) _Exit(132);
    if (sem_post(&sem) || sem_timedwait(&sem, &expired) ||
        sem_trywait(&sem) != -1 || errno != EAGAIN || sem_destroy(&sem)) _Exit(133);
}

static void check_regexp(void) {
    const struct { const char *pattern; regoff_t end; } cases[] = {
        {"(.*)(c)", 3},
        {"(.*?)(c)", 7},
    };
    for (size_t i = 0; i < sizeof cases / sizeof *cases; i++) {
        regex_t regex;
        regmatch_t matches[4];
        if (regcomp(&regex, cases[i].pattern, REG_EXTENDED | REG_MINIMAL) ||
            regex.re_nsub != 2 ||
            regexec(&regex, "abc abc", 4, matches, 0) ||
            matches[0].rm_so != 0 || matches[0].rm_eo != cases[i].end ||
            matches[1].rm_so != 0 || matches[1].rm_eo != cases[i].end - 1 ||
            matches[2].rm_so != cases[i].end - 1 || matches[2].rm_eo != cases[i].end ||
            matches[3].rm_so != -1 || matches[3].rm_eo != -1) _Exit(134);
        regfree(&regex);
    }

    regex_t regex;
    regmatch_t match;
    if (regcomp(&regex, "[^x]", REG_NEWLINE) ||
        regexec(&regex, "\nxz", 1, &match, 0) ||
        match.rm_so != 2 || match.rm_eo != 3) _Exit(135);
    regfree(&regex);
}

static void check_path_options(void) {
    int parent = open("/", O_RDONLY | O_DIRECTORY);
    if (parent < 0 ||
        pathconf("/", _PC_NO_TRUNC) != _POSIX_NO_TRUNC ||
        fpathconf(parent, _PC_NO_TRUNC) != _POSIX_NO_TRUNC ||
        pathconf("/", _PC_CHOWN_RESTRICTED) != _POSIX_CHOWN_RESTRICTED ||
        fpathconf(parent, _PC_CHOWN_RESTRICTED) != _POSIX_CHOWN_RESTRICTED) _Exit(120);
    long limit = fpathconf(parent, _PC_NAME_MAX);
    char name[PATH_MAX];
    if (limit <= 0 || limit > (long)sizeof name - 2) _Exit(121);
    memset(name, 'x', (size_t)limit + 1);
    name[limit + 1] = '\0';
    if (openat(parent, name, O_RDONLY) != -1 || errno != ENAMETOOLONG || close(parent))
        _Exit(122);

    const char *path = "/tmp/feature-ownership";
    int file = open(path, O_CREAT | O_EXCL | O_RDWR, 0600);
    if (file < 0 || fpathconf(file, _PC_CHOWN_RESTRICTED) != _POSIX_CHOWN_RESTRICTED ||
        fchown(file, 1000, 1000) || seteuid(1000)) _Exit(123);
    if (fchown(file, 1001, (gid_t)-1) != -1 || errno != EPERM ||
        chown(path, (uid_t)-1, 1001) != -1 || errno != EPERM) _Exit(124);
    if (seteuid(0) || close(file) || unlink(path)) _Exit(125);
}

static void check_message_priority(void) {
    const char *name = "/feature-message-priority";
    long limit = sysconf(_SC_MQ_PRIO_MAX);
    if (limit < _POSIX_MQ_PRIO_MAX) _Exit(113);

    struct mq_attr attributes = {.mq_maxmsg = 2, .mq_msgsize = 1};
    mqd_t queue = mq_open(name, O_CREAT | O_EXCL | O_RDWR | O_NONBLOCK, 0600, &attributes);
    if (queue < 0) _Exit(114);
    if (mq_send(queue, "x", 1, (unsigned)limit) != -1 || errno != EINVAL ||
        mq_send(queue, "l", 1, 0) ||
        mq_send(queue, "h", 1, (unsigned)limit - 1)) _Exit(115);

    char message;
    unsigned priority;
    if (mq_receive(queue, &message, 1, &priority) != 1 ||
        message != 'h' || priority != (unsigned)limit - 1 ||
        mq_receive(queue, &message, 1, &priority) != 1 ||
        message != 'l' || priority != 0 ||
        mq_close(queue) || mq_unlink(name)) _Exit(116);
}

static void check_process_shared(void) {
    const char *name = "/feature-process-shared";
    const size_t page = sysconf(_SC_PAGESIZE);
    struct shared { pthread_mutex_t lock; pthread_cond_t ready; int value; };
    int fd = shm_open(name, O_CREAT | O_EXCL | O_RDWR, 0600);
    if (fd < 0 || ftruncate(fd, page)) _Exit(101);
    struct shared *s = mmap(NULL, page, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0);
    if (s == MAP_FAILED || close(fd)) _Exit(102);

    pthread_mutexattr_t mutex_attr;
    pthread_condattr_t cond_attr;
    if (pthread_mutexattr_init(&mutex_attr) ||
        pthread_mutexattr_setpshared(&mutex_attr, PTHREAD_PROCESS_SHARED) ||
        pthread_mutex_init(&s->lock, &mutex_attr) || pthread_mutexattr_destroy(&mutex_attr) ||
        pthread_condattr_init(&cond_attr) ||
        pthread_condattr_setpshared(&cond_attr, PTHREAD_PROCESS_SHARED) ||
        pthread_cond_init(&s->ready, &cond_attr) || pthread_condattr_destroy(&cond_attr) ||
        pthread_mutex_lock(&s->lock)) _Exit(103);

    pid_t pid = fork();
    if (pid < 0) _Exit(104);
    if (pid == 0) {
        int child_fd = shm_open(name, O_RDWR, 0);
        if (child_fd < 0) _Exit(105);
        struct shared *alias = mmap(NULL, page, PROT_READ | PROT_WRITE, MAP_SHARED, child_fd, 0);
        if (alias == MAP_FAILED || alias == s || close(child_fd) || munmap(s, page)) _Exit(106);
        if (pthread_mutex_lock(&alias->lock)) _Exit(107);
        alias->value = 42;
        if (pthread_cond_signal(&alias->ready) || pthread_mutex_unlock(&alias->lock) ||
            munmap(alias, page)) _Exit(108);
        _Exit(0);
    }

    struct timespec deadline;
    if (clock_gettime(CLOCK_MONOTONIC, &deadline)) _Exit(109);
    deadline.tv_sec += 1;
    while (s->value == 0) {
        if (pthread_cond_clockwait(&s->ready, &s->lock, CLOCK_MONOTONIC, &deadline)) _Exit(110);
    }
    int status;
    if (s->value != 42 || pthread_mutex_unlock(&s->lock) ||
        waitpid(pid, &status, 0) != pid || status != 0) _Exit(111);
    if (pthread_cond_destroy(&s->ready) || pthread_mutex_destroy(&s->lock) ||
        munmap(s, page) || shm_unlink(name)) _Exit(112);
}

static void check_advisory_info(void) {
    const char *path = "/tmp/feature-advisory";
    int fd = open(path, O_CREAT | O_EXCL | O_RDWR, 0600);
    if (fd < 0 || fpathconf(fd, _PC_FALLOC) != 1 ||
        fpathconf(fd, _PC_ALLOC_SIZE_MIN) <= 0) _Exit(96);
    long alignment = fpathconf(fd, _PC_REC_XFER_ALIGN);
    long minimum = fpathconf(fd, _PC_REC_MIN_XFER_SIZE);
    long maximum = fpathconf(fd, _PC_REC_MAX_XFER_SIZE);
    if (alignment <= 0 || minimum <= 0 || maximum < minimum ||
        fpathconf(fd, _PC_REC_INCR_XFER_SIZE) <= 0) _Exit(97);

    void *buffer;
    if (posix_memalign(&buffer, alignment, maximum) ||
        (uintptr_t)buffer % (unsigned long)alignment != 0) _Exit(98);
    free(buffer);
    if (posix_fallocate(fd, 0, maximum) ||
        posix_fadvise(fd, 0, maximum, POSIX_FADV_SEQUENTIAL)) _Exit(99);

    void *mapping = mmap(NULL, maximum, PROT_READ, MAP_PRIVATE, fd, 0);
    if (mapping == MAP_FAILED ||
        posix_madvise(mapping, maximum, POSIX_MADV_SEQUENTIAL) ||
        munmap(mapping, maximum) || close(fd) || unlink(path)) _Exit(100);
}

void _start(void) {
    if (sysconf(_SC_ADVISORY_INFO) != _POSIX_ADVISORY_INFO ||
        sysconf(_SC_MONOTONIC_CLOCK) != _POSIX_MONOTONIC_CLOCK ||
        sysconf(_SC_CLOCK_SELECTION) != _POSIX_CLOCK_SELECTION ||
        sysconf(_SC_TIMEOUTS) != _POSIX_TIMEOUTS ||
        sysconf(_SC_TIMERS) != _POSIX_TIMERS ||
        sysconf(_SC_MAPPED_FILES) != _POSIX_MAPPED_FILES ||
        sysconf(_SC_MEMORY_PROTECTION) != _POSIX_MEMORY_PROTECTION ||
        sysconf(_SC_REGEXP) != _POSIX_REGEXP ||
        sysconf(_SC_SHARED_MEMORY_OBJECTS) != _POSIX_SHARED_MEMORY_OBJECTS ||
        sysconf(_SC_FSYNC) != _POSIX_FSYNC ||
        sysconf(_SC_SYNCHRONIZED_IO) != _POSIX_SYNCHRONIZED_IO ||
        sysconf(_SC_2_LOCALEDEF) != _POSIX2_LOCALEDEF ||
        sysconf(_SC_PRIORITY_SCHEDULING) != _POSIX_PRIORITY_SCHEDULING ||
        sysconf(_SC_THREAD_PRIORITY_SCHEDULING) != _POSIX_THREAD_PRIORITY_SCHEDULING ||
        sysconf(_SC_THREAD_CPUTIME) != _POSIX_THREAD_CPUTIME ||
        sysconf(_SC_THREAD_PROCESS_SHARED) != _POSIX_THREAD_PROCESS_SHARED ||
        sysconf(_SC_JOB_CONTROL) != _POSIX_JOB_CONTROL ||
        sysconf(_SC_SAVED_IDS) != _POSIX_SAVED_IDS ||
        sysconf(_SC_SPAWN) != _POSIX_SPAWN ||
        sysconf(_SC_MESSAGE_PASSING) != _POSIX_MESSAGE_PASSING) _Exit(91);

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
    check_advisory_info();
    check_process_shared();
    check_message_priority();
    check_path_options();
    check_clock_selection();
    check_timeouts();
    check_regexp();
    write(1, "sysconf-options ok\n", 19);
    _Exit(0);
}

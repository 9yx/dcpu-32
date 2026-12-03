#include <errno.h>
#include <fcntl.h>
#include <ndbm.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <unistd.h>

#define CHECK(condition) do { if (!(condition)) _Exit(__LINE__); } while (0)

static unsigned char binary_key[] = {'k', 0, 'y'};
static unsigned char second_key[] = {'s'};
static unsigned char third_key[] = {'t'};
static unsigned char value[4095];
#define FIRST_VALUE_SIZE 1020

void _start(void)
{
    const char *path = "/tmp/ndbm-probe";
    const char *file = "/tmp/ndbm-probe.db";
    datum key = {binary_key, sizeof(binary_key)};
    datum second = {second_key, sizeof(second_key)};
    datum third = {third_key, sizeof(third_key)};
    datum empty = {NULL, 0};
    datum data = {value, FIRST_VALUE_SIZE};
    datum large = {value, sizeof(value)};
    DBM *db;
    datum found;
    struct stat status;
    int fd;

    CHECK(dbm_open(path, O_RDONLY, 0) == NULL && errno == ENOENT);
    db = dbm_open(path, O_RDWR | O_CREAT | O_EXCL | O_CLOEXEC, 0600);
    CHECK(db != NULL);
    CHECK(dbm_open(path, O_RDWR | O_CREAT | O_EXCL, 0600) == NULL && errno == EEXIST);
    for (size_t i = 0; i < sizeof(value); ++i)
        value[i] = (unsigned char)i;
    CHECK(dbm_store(db, second, empty, DBM_INSERT) == 0);
    CHECK(dbm_store(db, empty, empty, DBM_INSERT) == 0);
    CHECK(dbm_store(db, key, data, DBM_INSERT) == 0);
    CHECK(dbm_store(db, key, empty, DBM_INSERT) == 1);
    found = dbm_fetch(db, key);
    CHECK(found.dptr != NULL && found.dsize == FIRST_VALUE_SIZE);
    CHECK(memcmp(found.dptr, value, FIRST_VALUE_SIZE) == 0);
    CHECK(dbm_delete(db, second) == 0 && dbm_fetch(db, second).dptr == NULL);
    CHECK(dbm_fetch(db, empty).dptr != NULL);

    unsigned seen = 0;
    for (found = dbm_firstkey(db); found.dptr != NULL; found = dbm_nextkey(db)) {
        if (found.dsize == 0)
            seen |= 1;
        else if (found.dsize == sizeof(binary_key) && memcmp(found.dptr, binary_key, found.dsize) == 0)
            seen |= 2;
        else
            _Exit(__LINE__);
    }
    CHECK(seen == 3 && !dbm_error(db));
    dbm_close(db);

    /* A partial trailing record must preserve the previously committed keys. */
    CHECK(stat(file, &status) == 0);
    fd = open(file, O_WRONLY | O_APPEND);
    CHECK(fd >= 0);
    CHECK(write(fd, "DDB1\001\000\004\000x", 9) == 9 && close(fd) == 0);
    db = dbm_open(path, O_RDONLY, 0);
    CHECK(db != NULL && dbm_fetch(db, key).dsize == FIRST_VALUE_SIZE);
    CHECK(dbm_store(db, key, empty, DBM_REPLACE) < 0 && dbm_error(db));
    CHECK(dbm_clearerr(db) == 0 && !dbm_error(db));
    dbm_close(db);
    db = dbm_open(path, O_WRONLY, 0);
    CHECK(db != NULL && dbm_fetch(db, key).dptr == NULL && dbm_error(db));
    struct stat recovered;
    CHECK(stat(file, &recovered) == 0 && recovered.st_size == status.st_size);
    CHECK(dbm_store(db, key, empty, DBM_REPLACE) == 0);
    CHECK(dbm_store(db, key, large, DBM_REPLACE) < 0 && dbm_error(db));
    CHECK(dbm_clearerr(db) == 0);
    CHECK(dbm_store(db, third, large, DBM_REPLACE) == 0);
    dbm_close(db);

    db = dbm_open(path, O_RDONLY, 0);
    CHECK(db != NULL);
    found = dbm_fetch(db, key);
    CHECK(found.dptr != NULL && found.dsize == 0);
    found = dbm_fetch(db, third);
    CHECK(found.dptr != NULL && found.dsize == sizeof(value));
    CHECK(memcmp(found.dptr, value, sizeof(value)) == 0);
    dbm_close(db);

    db = dbm_open(path, O_RDWR | O_TRUNC, 0);
    CHECK(db != NULL && dbm_firstkey(db).dptr == NULL);
    dbm_close(db);
    CHECK(unlink(file) == 0);

    fd = open(file, O_WRONLY | O_CREAT | O_EXCL, 0600);
    CHECK(fd >= 0 && write(fd, "foreign format", 14) == 14 && close(fd) == 0);
    CHECK(dbm_open(path, O_RDWR, 0) == NULL);
    CHECK(stat(file, &status) == 0 && status.st_size == 14);
    CHECK(unlink(file) == 0);
    CHECK(write(1, "ndbm ok\n", 8) == 8);
    _Exit(0);
}

#ifndef _DCPU32_NDBM_H
#define _DCPU32_NDBM_H

#include <stddef.h>
#include <sys/types.h>

typedef struct dcpu32_dbm DBM;
typedef struct {
    void *dptr;
    size_t dsize;
} datum;

#define DBM_INSERT 0
#define DBM_REPLACE 1

int dbm_clearerr(DBM *db);
void dbm_close(DBM *db);
int dbm_delete(DBM *db, datum key);
int dbm_error(DBM *db);
datum dbm_fetch(DBM *db, datum key);
datum dbm_firstkey(DBM *db);
datum dbm_nextkey(DBM *db);
DBM *dbm_open(const char *file, int open_flags, mode_t file_mode);
int dbm_store(DBM *db, datum key, datum content, int store_mode);

#endif

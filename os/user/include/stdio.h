#ifndef _DCPU32_STDIO_H
#define _DCPU32_STDIO_H

#include <sys/types.h>
#include <stdarg.h>

#define EOF (-1)
#define BUFSIZ 1024
#define FOPEN_MAX 32
#define L_ctermid 9
#define L_tmpnam 21
#define TMP_MAX 10000
#define _IOFBF 0
#define _IOLBF 1
#define _IONBF 2

#ifndef SEEK_SET
#define SEEK_SET 0
#define SEEK_CUR 1
#define SEEK_END 2
#endif

typedef struct __dcpu_file FILE;
typedef off_t fpos_t;

#ifdef __cplusplus
extern "C" {
#endif
extern FILE *stdin;
extern FILE *stdout;
extern FILE *stderr;

char *ctermid(char *buffer);
FILE *fopen(const char *path, const char *mode);
FILE *tmpfile(void);
char *tmpnam(char *name);
FILE *fmemopen(void *buffer, size_t capacity, const char *mode);
FILE *open_memstream(char **buffer, size_t *length);
FILE *popen(const char *command, const char *mode);
int pclose(FILE *stream);
FILE *fdopen(int fd, const char *mode);
FILE *freopen(const char *path, const char *mode, FILE *stream);
int fclose(FILE *stream);
void flockfile(FILE *stream);
int ftrylockfile(FILE *stream);
void funlockfile(FILE *stream);
int fflush(FILE *stream);
void setbuf(FILE *stream, char *buffer);
int setvbuf(FILE *stream, char *buffer, int mode, size_t size);
size_t fread(void *buffer, size_t size, size_t count, FILE *stream);
size_t fwrite(const void *buffer, size_t size, size_t count, FILE *stream);
int fgetc(FILE *stream);
int getc(FILE *stream);
int getchar(void);
int getc_unlocked(FILE *stream);
int getchar_unlocked(void);
int ungetc(int ch, FILE *stream);
char *fgets(char *text, int size, FILE *stream);
ssize_t getline(char **text, size_t *capacity, FILE *stream);
ssize_t getdelim(char **text, size_t *capacity, int delimiter, FILE *stream);
int fputc(int ch, FILE *stream);
int putc(int ch, FILE *stream);
int putchar(int ch);
int putc_unlocked(int ch, FILE *stream);
int putchar_unlocked(int ch);
int fputs(const char *text, FILE *stream);
void perror(const char *prefix);
int puts(const char *text);
int fseek(FILE *stream, long offset, int whence);
int fseeko(FILE *stream, off_t offset, int whence);
long ftell(FILE *stream);
off_t ftello(FILE *stream);
int fgetpos(FILE *stream, fpos_t *position);
int fsetpos(FILE *stream, const fpos_t *position);
void rewind(FILE *stream);
void clearerr(FILE *stream);
int feof(FILE *stream);
int ferror(FILE *stream);
int fileno(FILE *stream);
int printf(const char *format, ...);
int vprintf(const char *format, va_list args);
int fprintf(FILE *stream, const char *format, ...);
int vfprintf(FILE *stream, const char *format, va_list args);
int dprintf(int fd, const char *format, ...);
int vdprintf(int fd, const char *format, va_list args);
int scanf(const char *format, ...);
int fscanf(FILE *stream, const char *format, ...);
int sscanf(const char *input, const char *format, ...);
int vscanf(const char *format, va_list args);
int vfscanf(FILE *stream, const char *format, va_list args);
int vsscanf(const char *input, const char *format, va_list args);
int snprintf(char *output, size_t size, const char *format, ...);
int vsnprintf(char *output, size_t size, const char *format, va_list args);
int sprintf(char *output, const char *format, ...);
int vsprintf(char *output, const char *format, va_list args);
int asprintf(char **output, const char *format, ...);
int vasprintf(char **output, const char *format, va_list args);
int remove(const char *path);
int rename(const char *old_path, const char *new_path);
int renameat(int oldfd, const char *old_path, int newfd, const char *new_path);
#ifdef __cplusplus
}
#endif
#endif

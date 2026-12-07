/* SPDX-License-Identifier: MIT */
#include "err.h"
#include <errno.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static void
diagnostic(const char *format, va_list arguments, const char *reason)
{
    fputs("m4: ", stderr);
    if (format != NULL)
        vfprintf(stderr, format, arguments);
    if (reason != NULL) {
        if (format != NULL)
            fputs(": ", stderr);
        fputs(reason, stderr);
    }
    fputc('\n', stderr);
}

void
vwarnx(const char *format, va_list arguments)
{
    diagnostic(format, arguments, NULL);
}

void
warnx(const char *format, ...)
{
    va_list arguments;
    va_start(arguments, format);
    vwarnx(format, arguments);
    va_end(arguments);
}

void
warn(const char *format, ...)
{
    int saved = errno;
    va_list arguments;
    va_start(arguments, format);
    diagnostic(format, arguments, strerror(saved));
    va_end(arguments);
    errno = saved;
}

_Noreturn void
verr(int status, const char *format, va_list arguments)
{
    int saved = errno;
    diagnostic(format, arguments, strerror(saved));
    exit(status);
}

_Noreturn void
err(int status, const char *format, ...)
{
    va_list arguments;
    va_start(arguments, format);
    verr(status, format, arguments);
}

_Noreturn void
errx(int status, const char *format, ...)
{
    va_list arguments;
    va_start(arguments, format);
    vwarnx(format, arguments);
    va_end(arguments);
    exit(status);
}

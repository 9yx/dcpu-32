/* SPDX-License-Identifier: MIT */

#include <stdio.h>

int
yyerror(const char *message)
{
    fputs(message, stderr);
    fputc('\n', stderr);
    return 0;
}

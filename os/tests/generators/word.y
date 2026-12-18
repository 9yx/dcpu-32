%{
#include <stdio.h>
int yylex(void);
int yyerror(const char *);
%}
%token WORD
%%
start : WORD { puts("accepted"); } ;
%%
int yylex(void)
{
    int c;
    do { c = getchar(); } while (c == '\n');
    return c == EOF ? 0 : (c == 'a' ? WORD : c);
}

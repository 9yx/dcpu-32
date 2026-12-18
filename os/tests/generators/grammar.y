%{
#include <stdio.h>
int yylex(void);
int yyerror(const char *);
%}
%token NUMBER
%%
input : NUMBER '+' NUMBER { printf("%d\n", $1 + $3); } ;
%%

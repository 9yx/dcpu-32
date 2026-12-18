%{
#include <stdio.h>
%}
%%
[0-9]+ printf("<%s>", yytext);
%%

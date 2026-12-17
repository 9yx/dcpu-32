# ARM64 console coverage

Of 126 distinct shell and desktop commands in the OS Makefile, 58 are linked into PID 1. This list excludes probes and demos. Each pending group describes the area to port and test.

## Linked (58)

ar asa basename cat cksum cmp comm csplit ctags cut df dirname echo expand expr false fold gencat getconf grep head join link ln locale localedef mesg mkdir mkfifo msgfmt nl nm od paste pathchk printf pwd readlink realpath rmdir sed sort split strings strip sync tabs test true tsort tty unexpand uniq unlink uudecode uuencode wc what

## Desktop and spooler (6)

gpi-spooler pmcpl pmexec pmfile pmshell pmspool

## Shell, processes, IPC and scheduling (15)

bpfprof env ipcrm ipcs kill make nice nohup ps renice sh sleep time timeout xargs

## Paths, permissions, file metadata and traversal (11)

chgrp chmod chown cp du find fuser ls mv rm touch

## Terminal, accounts and system information (12)

date id logger logname man more newgrp stty tput uname who write

## Text, archives, language and build tools (24)

awk bc cal compress dd diff ed file gettext iconv lex m4 ngettext patch pax pr sccs tail tee tr uncompress xgettext yacc zcat

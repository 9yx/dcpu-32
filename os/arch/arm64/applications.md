# ARM64 console coverage

Of 126 distinct shell and desktop commands in the OS Makefile, 18 are linked into PID 1. This list excludes probes and demos. Each pending group describes the area to port and test.

## Linked (18)

basename cat cksum cmp df dirname echo false head link mkdir readlink realpath rmdir sync true tty unlink

## Desktop and spooler (6)

gpi-spooler pmcpl pmexec pmfile pmshell pmspool

## Shell, processes, IPC and scheduling (15)

bpfprof env ipcrm ipcs kill make nice nohup ps renice sh sleep time timeout xargs

## Paths, permissions, file metadata and traversal (15)

chgrp chmod chown cp du find fuser ln ls mkfifo mv pathchk pwd rm touch

## Terminal, accounts and system information (15)

date getconf id logger logname man mesg more newgrp stty tabs tput uname who write

## Text, archives, language and build tools (57)

ar asa awk bc cal comm compress csplit ctags cut dd diff ed expand expr file fold gencat gettext grep iconv join lex locale localedef m4 msgfmt ngettext nl nm od paste patch pax pr printf sccs sed sort split strings strip tail tee test tr tsort uncompress unexpand uniq uudecode uuencode wc what xgettext yacc zcat

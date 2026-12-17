# ARM64 console coverage

Of 126 distinct shell and desktop commands in the OS Makefile, 58 build as individual AArch64 ELF files. This list excludes probes and demos. Each pending group describes the area to port and test.

## Install or replace one program

Run from `os/arch/arm64` after installing the USB monitor with ELF support.
Source the ARM64 toolchain environment before building.

```sh
make apps
python3 -B apps.py install
python3 -B usb_debug.py run 'app-id wc'
make install-apps COMMANDS=grep
python3 -B usb_debug.py run 'app-id grep'
python3 -B usb_debug.py run 'app-id wc'
```

The [build tool](apps.py) compiles the original Rust sources listed in
[commands.txt](commands.txt) to `target/arm64/bin`. Each ELF has an authenticated
trailer binding the command name and build timestamp to its contents.
Use the paired host and a clock newer than the installed build.
The USB receiver accepts ordered 2048-byte blocks only in a paired session.
[PID 1](../../user/arm64/loader.rs) checks the HMAC before writing a temporary
file, syncs it through POSIX, reads it back and verifies it again. The old
version moves to `/data/previous/NAME` before the new file takes its place in
`/data/bin/NAME`. A missing primary falls back to the previous copy. An
interrupted write can leave a `.new` file which blocks replacement until cleaned up.
The two renames are separate operations. This is a lab deployment mechanism
with a shared key, without crash consistency guarantees for the whole volume.

Each invocation reads the executable via POSIX and 9P. The [ELF reader](../../user/arm64/executable.rs)
accepts a fixed two-segment AArch64 layout. The [linker script](../../user/arm64/apps.ld)
places the entry at 0x42001000 and writable data at 0x42200000. The
[kernel](memory.rs) publishes code from a non-executable staging area at
0x42400000, synchronizes caches and enables read-only EL0 execution.
The console needs usable RAM through 0x42800000 for this feature.
Each executable starts with fresh data, BSS and heap. These trusted programs
run sequentially within PID 1 and share its file descriptors and privileges.
There is no process isolation or Linux binary compatibility.
The console, GPI panel, storage and USB recovery remain in the boot image.
Run `python3 -B check_apps.py` with an empty /tmp to check the installed list
and exercise locale handling. It restores LANG to C.UTF-8.

## Separate executables (58)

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

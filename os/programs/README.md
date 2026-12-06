English · [Русский](README.ru.md) · [简体中文](README.zh-Hans.md) · [日本語](README.ja.md)

<a id="пользовательские-программы"></a>

# User programs

From the project root, run `make -C os shell` with the same environment as for [building the microkernel](../README.md). At the shell prompt, run

```text
cd /bin
ls -F
pwd >/tmp/location
cat /tmp/location
unlink /tmp/location
cat sh | wc -c
exit
```

The first command `cat` prints the saved path `/bin`, and the pipeline prints the size of the shell ELF in bytes. `make -C os shell-image` builds the images `target/os/shell-9p.bin` and `target/os/shell.bin` with a shared disk `target/os/shell.ustar`. The standard command `shell` loads the first image, and `shell-direct` starts the second. The disk contains `sh`, `ls`, `find`, `df`, `du`, `cksum`, `cmp`, `realpath`, `readlink`, `cat`, `dd`, `gencat`, `expr`, `paste`, `comm`, `join`, `tr`, `od`, `strings`, `nl`, `split`, `fold`, `expand`, `unexpand`, `echo`, `pwd`, `true`, `false`, `sync`, `tee`, `head`, `tail`, `cut`, `sort`, `tsort`, `uniq`, `basename`, `dirname`, `printf`, `test`, `[`, `wc`, `link`, `unlink`, `touch`, `chmod`, `chown`, `chgrp`, `mkdir`, `rmdir`, `ln`, `rm`, `cp`, `mv`, `printf`, `mkfifo`, `date`, `time`, `timeout`, `sleep`, `kill`, `env`, `xargs`, `nice`, `renice`, `id`, `ps`, `getconf`, `pathchk`, `uname`, `tty`, and `stty` in `/bin`.

<a id="узлы-устройств"></a>

## Device nodes

`ls -l /dev/null /dev/urandom` shows the character or block device number in the format `major,minor` in place of the size. The output takes the type and number from `stat`. [ls code](src/bin/ls.rs) · [Guest check](../tests/ls.py)

<a id="место-на-томах"></a>

## Space on volumes

`df [-k] [-P|-t] [file...]` prints the free space and the number of available inodes. Without operands, the utility lists all available mount points. Each operand selects the volume that owns the specified path. By default, space is measured in blocks of 512 bytes, and `-k` selects 1024 bytes. `-P` prints a portable POSIX table, and `-t` adds total capacity to the regular table. The mount point also serves as the volume name in the first column. [Code](src/bin/df.rs) · [Guest check](../tests/df.py)

`du [-a|-s] [-kx] [-H|-L] [file...]` sums allocated blocks over a tree. Without operands, it starts from the current directory. It normally prints totals for directories and for each operand. `-a` adds files, `-s` leaves only per-operand totals. `-k` selects blocks of 1024 bytes instead of 512, `-x` limits traversal to a single volume. `-H` dereferences symlinks from the command line, `-L` also dereferences symlinks within the tree. Each object is counted once per run, including with repeated and overlapping operands. `du` distinguishes objects by the pair of volume number and inode. [Code](src/bin/du.rs) · [Guest check](../tests/du.py)

`cksum [file...]` prints the decimal CRC sum via POSIX, the size in bytes, and the name of each file. Without operands and for the operand `-`, it reads standard input and prints the sum and size. Files and pipes are read in fixed-size chunks. [Code](src/bin/cksum.rs) · [Guest check](../tests/cksum.py)

`make` builds targets declared with explicit rules. It loads `makefile` or `Makefile` by default, accepts multiple `-f` files, and checks dependency modification times through POSIX. Recipes run in the guest shell. Use `make -n target` to print recipes or `make -q target` to check whether a target needs updating. For a suffix rule such as `.c.o`, `.SUFFIXES` determines the order in which source files are checked. `include` reads paths relative to the working directory, expands macros in those paths, and can update the included file using rules already read. `-include` allows a missing file. An archive target such as `lib.a(member.o)` uses the timestamp from the member header, with one-second resolution. `$@` expands to the archive and `$%` to the member. In a suffix rule for an archive member, `$^` and `$?` refer to the inferred source. Use `make -t` to update the timestamp of an existing member. Builds default to one job. `make -j N` runs up to N independent recipes in parallel, capped at 17 jobs. Recursive recipes share the job pool through `$(MAKE)` or the `+` prefix. Use `.WAIT` to order groups of prerequisites and `.NOTPARALLEL` to run a makefile sequentially. On interruption, `make` removes changed incomplete files or individual archive members and preserves directories and targets protected by `.PRECIOUS` or `.PHONY`. Command-line macro assignments support `=`, `::=`, and `:::=`. Recursive builds receive the assignment values and their expansion behavior through `MAKEFLAGS`. A makefile assignment with `!=` runs a shell command during parsing and uses its normalized standard output as a delayed macro value. The default `CURDIR` is the physical working directory, and a relative `$(MAKE)` path containing a slash is made absolute for recursive builds. Macro names can be computed from other macros, and substitutions support suffixes and `%` patterns. `.DEFAULT` supplies recipes for missing targets without an explicit or inferred rule. Empty `.IGNORE` and `.SILENT` entries apply to the whole build. `MAKEFLAGS` carries the effective error policy and explicit macro overrides, including `CURDIR`. `-f` and `-p` apply only to the current invocation. After updating a prerequisite, `make` uses its resulting modification time to decide whether the dependent target needs rebuilding. Escaped newlines in recipes, including commands after a semicolon, reach the shell with the first continuation tab removed. Without an operand, the first ordinary target in makefile order is selected, including names such as `.stamp`. [Entry point](src/bin/make.rs) · [Rule parser](src/bin/make/description.rs) · [Guest check](../tests/make.py)

For XSI makefiles, `.SCCS_GET` can recover a missing or older source when `SCCS/s.source` exists beside it. Any write permission on the working copy protects it from recovery. The built-in recipe uses the guest `sccs` command. A makefile can supply its own recipe. With no `-f` and no plain makefile, `make` also tries `s.makefile`, `SCCS/s.makefile`, `s.Makefile`, and `SCCS/s.Makefile` in that order. It reads the selected revision from `sccs get -s -p`.

`sccs -d root -p directory command ...` selects a project root and the history directory inserted before the history basename. `PROJECTDIR` supplies the root when `-d` is omitted. For example, `sccs -d /work -p history edit src/file.c` checks out `/work/src/history/s.file.c` into `file.c` in the current directory. `print` is equivalent to `prs`, and `what` scans working files for identification strings.

`sccs get [-bekps] [-r sid] [-i list] [-x list] file...` extracts a text or binary revision from an SCCS v4 history. `-p` writes to stdout, `-s` omits revision IDs, and `-k` preserves identification keywords. Without `-p`, the working file is read-only by default and owner-writable with `-k` or `-e`. Retrieval honors the history’s include, exclude and ignore records. UU-encoded revisions preserve their original bytes. SCCS v6 is currently unsupported. Keyword expansion currently covers `I R L B S M Y Q Z W`. Use `-i list` or `-x list` to include or exclude deltas explicitly. Lists accept full SIDs and inclusive ancestor ranges separated by commas. [Command](src/bin/sccs.rs) · [History decoder](src/bin/sccs/history.rs) · [Guest check](../tests/make.py)

`sccs get -e` reserves the next SID in a p-file and writes an owner-writable copy with keywords preserved. A history supports simultaneous checkouts of different base revisions. Create it with `admin -fj` to allow multiple checkouts from the same base. An explicit `s.` path uses a working file in the current directory. Use `delta -r` or `unget -r` to select a pending SID when several reservations match.

`sccs create file...` stores existing working files in new SCCS v4 histories. It saves each original as `,file` and installs the initial revision as a read-only working copy with expanded keywords. It accepts the history initialization options from `admin`. Existing histories and backup files are protected from replacement. With a configured project layout, the backup remains beside the named input and the working copy is installed in the current directory.

`sccs admin -i[source] [-r SID] [-b] [-fb] [-fj] [-tdescription] [-ycomment] history` creates an SCCS v4 history with an initial revision. Omit the attached source name to read stdin. `sccs admin -n history...` creates empty initial revisions. Existing histories are protected from replacement.

An initial SID may specify a release alone (`-r3` means `3.1`) or a release and level (`-r3.2`). Explicit zero branch components are accepted and omitted from the resulting SID. `sccs admin -n -` reads new `s.` pathnames from standard input, one per line.

`sccs admin [-a login] [-e login] [-f flag] [-d flag] [-t[description]] history...` updates v4 metadata while preserving the revisions. Logins and numeric group IDs can be prefixed with `!` to deny edits. Bare `-t` removes the description. Supported flags are `b`, `c`, `d`, `f`, `i`, `j`, `l`, `m`, `n`, `q`, `t` and `v`. Use `-dl1,2` to unlock specific releases or `-dla` to clear the lock list.

`-fi` requires an SCCS identification keyword in imported source, new deltas and normal retrieval. An attached value such as `'-fibuild %I%'` requires that literal text with the keyword still unexpanded. `get -k` and `edit` can retrieve older revisions for repair. `-di` removes the requirement.

`-fn` creates a `.1` revision for each skipped release without a live trunk revision. The new revisions keep the checkout base content and can serve as branch points. A checkout that reserves one of the missing releases must be committed or cancelled before the jump. Use `-dn` to disable null deltas.

`sccs delta [-nps] [-g list] [-m list] [-r sid] [-ycomment] history...` commits a pending checkout. It writes the changed lines to the SCCS v4 weave, preserves earlier revisions, and removes the working file unless `-n` is set. `-p` prints the normal line-by-line diff. Use `-sp` to print the diff without the activity summary. `-g list` stores the SIDs to ignore when retrieving the new revision.

`delta` accepts a directory of histories or a single `-` operand to read paths from standard input. The list form requires `-y` and also `-m` for MR-enabled histories. `-r` accepts the new SID or a release or branch prefix that identifies one of the caller’s pending checkouts.

Interrupting `delta` with `SIGINT` before publication releases the lock and leaves the checkout available to retry. Once publication begins, the command finishes updating the archive and checkout before handling the interrupt.

`admin -fv[program] -m list` enables modification requests when creating a history. `delta -m list` records them on a new delta. A configured validator receives the working filename, module type from `admin -fttype`, and the request numbers before the history is published.

`sccs val [-s] [-m name] [-r SID] [-y type] file...` checks SCCS v4 histories and reports discrepancies using a POSIX status bitmask. `sccs val -` reads one argument list per line. `sccs admin -h` checks history structure and checksum. `sccs admin -z` repairs the checksum and publishes the change only if the resulting history passes validation.

`sccs delget` commits the pending edits and retrieves the resulting revision as a read-only working copy by default. `sccs deledit` commits the edits, keeps the working copy, and reserves another edit. If any commit fails, both commands skip the retrieval phase. `sccs get -c cutoff` applies a date limit, `-t` selects the top delta, and `-l` or `-L` reports which deltas were applied.

`sccs get` accepts a directory of histories or a single `-` operand to read history paths from standard input. It skips unrelated and unreadable files in either mode. The report names each file in a batch and shows the retrieved SID and line count. With `-p`, the report goes to standard error while the revision text goes to standard output.

With a release number alone, `sccs get -r3` reads release 3 or the nearest earlier release. A SID with a level or branch component requires a matching revision. `-t` selects the most recently created delta within the selected release and SID prefix.

`sccs get -m` prefixes each line with the SID of the delta that inserted it. `-n` prefixes each line with the module name. With both options, the module comes first and the fields are separated by tabs. `-k` keeps the original keywords in the line text.

Keyword expansion uses the archive basename and absolute path for `%F%` and `%P%`, and the one-based output line number for `%C%`. `%D%`, `%H%` and `%T%` use the guest clock and `TZ`. `%E%`, `%G%` and `%U%` refer to the newest applied delta. `%A%` expands to the SCCS identification string.

`sccs prs [-a] [-d dataspec] [-e|-l] [-r[SID] | -c cutoff] file...` reports SCCS v4 metadata, comments, modification requests, and revision contents. For example, `sccs prs -d':I:\t:P:\t:D:' history` prints the latest SID, author and date. Use `-a` to include removed deltas or `-e/-l` for inclusive selection by SID or date.

`sccs rmdel -r SID file...` removes an unchecked-out branch tip that no other live revision depends on. It preserves the other revisions and permits reuse of the removed SID. The delta author, history owner, or directory owner may remove the delta.

`sccs fix -r SID file...` removes an eligible terminal delta and puts its contents in a writable working copy with keywords left intact. It reserves an edit from the default revision that remains. If the archive has no live revisions left, the command only leaves the working copy.

`sccs info` lists checkout reservations, `sccs tell` prints each checked-out filename once, and `sccs check` returns 1 when a matching checkout exists. Use `-b` to select trunk revisions, `-u user` to select an editor, or `-U` for the current editor. An optional directory operand selects the subdirectory whose histories are checked.

`sccs diffs file...` compares a working copy with an SCCS v4 revision without expanding identification keywords. Use `-r SID`, `-c cutoff`, `-t`, `-i` and `-x` to select the comparison base. `-C` selects context output, `-b` compares whitespace as in `diff -b`, and `-l` paginates with `pr`. A successful comparison returns 0 even when it prints differences.

`sccs clean [-b] [directory]` removes a regular working file if its bytes match a revision stored in SCCS. It keeps local modifications and honours checkout reservations. With `-b`, a branch-only reservation does not protect a reproducible copy.

`sccs unedit file...` cancels the caller’s reservations for each file and restores the current revision as a read-only working copy with expanded keywords. The successful command discards local changes. If restoring the working copy fails, its checkout reservations are restored.

`sccs sact file...` lists pending checkouts. `sccs unget [-ns] [-r sid] file...` cancels a checkout belonging to the caller. Use `-n` to keep the edited file. Both commands accept directory operands or a list of history paths on stdin with `-`.

`cmp [-l|-s] file1 file2` compares two files, or a file and standard input if one of the operands is `-`. By default, it prints the position of the first difference, counting bytes and lines from one. `-l` lists the differing byte pairs in octal form. `-s` suppresses output. The return code is 0 on match, 1 on difference, 2 on error. [Code](src/bin/cmp.rs) · [Guest check](../tests/cmp.py)

`realpath [-E|-e] file` prints the absolute path after dereferencing symlinks. By default and with `-e`, the path must exist. `-E` allows a missing final component, including the target of a dangling symlink, if all intermediate directories exist. When specified together, the last flag takes effect. [Code](src/bin/realpath.rs) · [Guest check](../tests/realpath.py)

`readlink [-n] file` prints the bytes of a symlink's target. The target may be absent. By default, a newline is printed after it, and `-n` removes it. [Code](src/bin/readlink.rs) · [Guest check](../tests/readlink.py)

<a id="просмотр-каталогов"></a>

## Directory listing

`ls [-1ACFHLRSacdfgiklmnopqrstux] [file...]` by default prints one name per line. Without operands, it lists the current directory. Names are sorted using `LC_COLLATE`, with byte order used for names that collate equally. `-a` includes all hidden entries, `-A` skips `.` and `..`, `-d` shows the directory as an operand, `-R` traverses directories recursively with cycle detection. `-H` follows symlinks from the command line, `-L` also follows symlinks within directories. `-F` adds a type character, `-p` marks directories. `-f` preserves entry order, `-S` sorts by size, `-t` by time, `-c` and `-u` select another time field, `-r` reverses the order. `-i` prints the inode number, `-q` replaces non-printable characters in `LC_CTYPE` with `?`. Terminal output uses the same quoting by default. Column layouts and comma-separated output use display widths.

`-C` fills columns top to bottom, `-x` fills them left to right, `-m` separates names with commas and wraps them to the line width. For these modes, the width is set by `COLUMNS`, then the terminal width is used, and if it is unknown, 80 positions. `-1` leaves one name per line. `-l` adds permissions, link count, owner, group, size, and a date formatted using `LC_TIME` and `TZ`. `-n` shows numeric UIDs/GIDs, `-g` hides the owner field, `-o` hides the group field. `-s` adds the number of allocated blocks for each file and a `total` line for the directory. Blocks are counted in units of 512 bytes, with `-k` — in 1024 bytes rounded up. [Entry point](src/bin/ls.rs) · [Sorting and output rules](src/listing.rs) · [Guest check](../tests/ls.py) · [`ls` specification](https://man7.org/linux/man-pages/man1/ls.1p.html)

<a id="поиск-файлов"></a>

## File search

`-perm` accepts a numeric or symbolic mode. The symbolic pattern is built from the zero mode according to the rules of `chmod`. If the access class is omitted, `umask` excludes the corresponding bits. For example, `find /tmp -type f -perm '-a+r'` checks read access for owner, group, and others under any mask. [Change in POSIX.1-2024](https://www.austingroupbugs.net/view.php?id=1392)

`find /tmp -type f -name '*.txt'` traverses the tree and prints matching paths. Patterns in `-name`, `-iname`, and `-path` use `LC_CTYPE` and `LC_COLLATE`. Conditions are combined via `!`, `-a`, `-o`, and parentheses. `-prune` skips a subtree, including a starting directory without read permission, if its metadata is available. `-depth` changes the visit order and disables `-prune`, while `-mount` and `-xdev` restrict descent between devices. `-H` dereferences symlinks from the list of starting paths, `-L` also dereferences symlinks during traversal. When a cycle is detected, the command reports the path and terminates the search with a nonzero status.

`-print0` separates results with a null byte. `-exec utility {} ';'` runs a command for each match, the form `-exec utility {} +` collects groups of paths within `ARG_MAX`, and `-ok` reads a full line from stdin and checks the `yesexpr` expression from `LC_MESSAGES`. The operand is limited to the guest `PATH_MAX`. When traversing descendants, `find` stores the full path for output in a growing buffer and opens directories with long paths via `openat` component by component. Such a traversal may require a second descriptor. `find -L` resolves relative symlinks of descendants from the directory containing the symlink. Absolute symlinks start from the root of the namespace. The original operand undergoes normal path resolution. [Entry point](src/bin/find.rs) · [Expression parsing](src/bin/find/expression.rs) · [End-to-end check](../tests/find.py) · [POSIX find](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/find.html)

<a id="что-поддерживает-оболочка"></a>

## What the shell supports

Quotes `$'…'` decode escape sequences in the C locale. For example, `$'two\twords'` produces a single argument with a tab, and `$'\x2a'` produces a literal `*`. Octal and hexadecimal bytes, `\cX` and standard control sequences are supported. A null byte produced from an escape sequence is discarded along with the remainder up to the closing quote. Such a here-document delimiter disables content expansion. [POSIX.1-2024, §2.2.4](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/V3_chap02.html#tag_19_02_04)

In an interactive shell, `PS1` sets the primary prompt, and `PS2` sets the prompt for continuing an unfinished command. For example, `PS1='[$PWD:$?] '` shows the current directory and the status of the previous command. The shell expands the parameters before printing the prompt to stderr. On an expansion error, including an attempted command substitution, it shows the original prompt text.

On startup, `sh` clears the `O_NONBLOCK` flag on standard input if it is a FIFO pipe or a terminal. Blocking read mode is preserved for processes sharing the same open file description.

Invoking `sh - файл аргумент` reads commands from a file and passes it an argument as `$1`. For example, `sh - -local` runs a script named `-local` from the current directory. Standard input remains available to the `read` command inside the script. `sh -s` reads commands from standard input. Without positional arguments it starts interactively if stdin and stderr are connected to a terminal. `sh -s -i` enables interactive mode even with redirected input.

On interactive startup, the shell expands `ENV` and executes the specified absolute path before the first user command. For example, `ENV='${HOME}/.shrc' sh -i` reads a file without execute permission. Variables and functions set in the file remain in the current shell. `-i` can be combined with `-s` or `-c`. Empty and relative paths are skipped. If the real and effective UIDs or GIDs differ, the shell skips even the expansion of `ENV`. [Implementation](src/shell/run/source.rs) · [Guest check](../tests/command.py)

The interactive shell ignores `SIGQUIT` and `SIGTERM` by default. Launched programs receive the normal actions of these signals. If a signal was ignored when the shell started or was explicitly disabled via `trap ''`, that ignore is passed to the child program and preserved across `exec`.

An interactive launch without a prompt, for example `sh -ic 'команда'`, accepts `SIGINT` by default and continues execution. `trap - INT` restores this action. Child programs receive the normal action of `SIGINT` unless the shell explicitly disabled the signal via `trap '' INT`.

`sh -n сценарий` checks syntax without executing commands, substitutions, or redirections. For a string use `sh -n -c 'команды'`, for standard input use `sh -n -s`. The option name is `noexec`. The interactive shell continues executing commands.

- `sh` reads stdin, `sh file` reads a script from disk, `sh -c 'команда'` accepts command text as an argument.
- A line may contain several commands or pipelines. `|`, spaces and tabs, single and double quotes, backslash escaping, and comments are supported.
- Commands are searched via `PATH`, and a name containing `/` is used as a path. If `PATH` is absent, `/bin` is used. For an executable file of unknown format, the shell loads `/bin/sh` and passes it the script path. `$?` contains the status of the last command or pipeline. Built-in commands include `:`, `exit [статус]`, `cd`, `pwd`, `jobs`, `fg`, `bg`, `wait`, and `set`.
- `command utility [argument...]` runs a built-in or external command bypassing a shell function of the same name. `command -p` searches for an external utility along the standard path from `getconf PATH`. `command -v` prints the found name or absolute path, and `-V` adds the command type. [Code](src/shell/run/command.rs) · [Guest check](../tests/command.py)
- `type name...` shows how the current shell will resolve each name. For example, `type if pwd printf` shows the keyword, built-in command, and path to the executable. If a name is absent, `type` reports an error, checks the remaining names, and returns a nonzero status. [POSIX.1-2024 type](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/type.html)
- `hash utility...` remembers up to 16 paths to external commands of the current shell. `hash` prints the saved paths, and `hash -r` clears the table. Assigning `PATH` clears it even when the previous value is reassigned. If a launch via a saved path fails, the shell searches for the command again via `PATH`. [POSIX.1-2024 hash](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/hash.html) · [Guest check](../tests/command.py)
- `cd` uses `HOME` without an operand, searches for a relative directory via `CDPATH`, and returns to the previous one via `cd -`. By default and with `cd -L`, the shell keeps the logical directory name in `PWD`. After moving through a symbolic link, `cd ..` ascends to the parent of the link name. Mode `cd -P` performs a physical traversal and keeps the path from `getcwd`. Launched programs inherit the working directory and receive `PWD` and, if a previous directory exists, `OLDPWD`. A child `sh` keeps the inherited logical `PWD` if it points to the current directory. In a pipeline, `cd` changes the directory only for its own stage. [Command implementation](src/shell/directory.rs)
- The built-in command `pwd` and the executable `/bin/pwd` use mode `-L` by default. It prints the absolute `PWD` without the `.` and `..` components if the device number and inode match the current directory. With an invalid `PWD` and in mode `-P`, the command obtains the physical path via `getcwd`. The last of the options `-L` and `-P` determines the mode. [pwd implementation](src/pwd.rs)
- `umask 027` sets the file creation mask for the current shell and its future child processes. `umask` prints it in octal digits, and `umask -S` prints the allowed bits, for example `u=rwx,g=rx,o=`. When printing, the shell requests the mask from the POSIX service in a single IPC call and saves the effective file creation permissions. Both formats can be passed back to `umask`. A call in a subshell changes only its mask. [umask implementation](src/shell/umask.rs) · [POSIX.1-2024](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/umask.html)
- `ulimit -f 4` sets the soft and hard file size limits in 4 blocks of 512 bytes. Without a value, `ulimit` prints the soft file size limit. The flag `-S` or `-H` selects one limit, and `unlimited` denotes no limit. `-n` selects the number of descriptors, `-t` — CPU time in seconds, `-v` — address space in KiB. `-a` prints all available resources. Changes take effect in the current shell and are inherited by its child processes. [ulimit implementation](src/shell/ulimit.rs) · [POSIX.1-2024](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/ulimit.html)
- The profile is limited to six stages, 64 arguments, and 32 redirections per pipeline, 1024 bytes per assembled command. The terminal in canonical mode limits a line to 255 bytes of data. Substitutions `$?` and `$!` are supported.
- An interactive shell with a controlling terminal runs each external command or pipeline in a separate foreground group. `Ctrl+C` interrupts the entire pipeline. The shell reclaims the terminal and shows the next prompt. The exit code of a stage from `SIGINT` equals 130.
- Press `Ctrl+Z` to send `SIGTSTP` to the pipeline. When all live stages are stopped, `sh` reclaims the terminal, restores its modes, and shows the job number. `jobs` lists jobs, `jobs -l` adds the PGID, and `jobs -p` prints only the PGID. `fg %1` brings job #1 to the foreground. `fg` without an operand selects the current job. Before `SIGCONT`, the shell restores the job's saved modes. After stopping from `SIGTSTP`, the value of `$?` equals 147. After completion, `fg` returns the final status of the pipeline.

- After `|`, `&&`, `||`, and inside unclosed quotes, a command may continue on the next line. An active backslash at the end of a line is removed along with the newline, while a regular newline inside quotes is preserved in the argument. The default interactive continuation prompt is `> `. When `PS2` is set, the shell uses its text from the environment. Ctrl+C cancels the entire command being assembled.
- `;` separates sequential commands. In a `&&` chain, the next part executes on a zero code, and in a `||` chain — on a nonzero one. The operators have equal precedence and are evaluated left to right after pipelines are assembled. The shell checks the syntax of the entire line before launching and performs substitutions only in the executed parts. If the foreground is stopped, the shell keeps the current pipeline and discards the rest of the line.
- `&` runs the preceding pipeline or the entire `&&`/`||` chain asynchronously. The chain has its own shell process and one job number. In interactive mode, `sh` keeps the terminal, prints the job number and the associated PID. For a single pipeline this is the PID of the last stage, for a chain — the PID of the child shell. `$!` contains the associated PID of the last launch via `&` or continuation via `bg`. `bg %1` continues the job in the background, and `bg` without an argument selects the last stopped job. When reading from the controlling terminal, the background group is stopped again via `SIGTTIN`. The shell reports a stop or completion before the next prompt.
- In a script without job control, an asynchronous pipeline receives a separate EOF descriptor instead of stdin. A pipe with a closed write end is used for it. An explicit stdin redirection applies on top of this assignment. A built-in command with `&` runs in a child process and returns control to the shell immediately after launch.

- `trap 'echo done' EXIT` performs an action before exiting the shell. For a signal, you can set an action, reset it via `trap - USR1`, or ignore the signal via `trap '' USR1`. The output of `trap -p USR1` can be fed back into `eval`. The handler preserves `$?` after execution. The shell defers the handler until the end of the foreground command, and the built-in `wait` returns the interrupt status before executing it. [Code](src/shell/run/traps.rs) · [Guest check](../tests/trap.py) · [POSIX.1-2024](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/V3_chap02.html#trap)

- `wait "$!"` returns the status of a background launch by associated PID. With `pipefail` enabled, it waits for all stages of the pipeline. `wait %1` waits for all stages of job #1 and returns its final status. With multiple arguments, the result is determined by the last one. An unknown PID yields 127. `wait` without arguments waits for known jobs, returns 0, and frees their saved statuses. The shell stores up to 25 already collected statuses by PID, including after a `Done` notification. Ctrl+C interrupts the interactive wait with code 130 and allows it to be repeated. [wait implementation](src/shell/wait.rs)

`cat [-u] [file ...]` copies files to stdout. Without files or with the operand `-`, stdin is read. `wc [-c|-m] [-lw] [file ...]` counts bytes, characters, newlines, and words. Character decoding and whitespace follow `LC_CTYPE`. Each undecodable byte counts as one non-whitespace character. Without parameters, it prints the number of newlines, words, and bytes. An unfinished line without LF does not increase the line count. [POSIX wc](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/wc.html)

`iconv -f WINDOWS-1251 -t UTF-8 /data > /tmp/utf8` converts a file and writes the result to stdout. The operand `-` or the absence of files selects stdin. `iconv -l` lists the available names and aliases UTF-8, UTF-16, UTF-32, UTF-16LE, UTF-16BE, UTF-32LE, UTF-32BE, ISO-8859-1, ASCII, Windows-1251, KOI8-R, CP866, and ISO-8859-5. If only one encoding is specified, the other is taken from the locale. With `UTF-16` or `UTF-32`, input uses its initial byte-order mark and defaults to big-endian without one. Output is big-endian with one mark per non-empty converted file. Explicit LE and BE names preserve U+FEFF as data.

`localedef -i locale.src -f UTF-8 /tmp/example` accepts in a single source the sections `LC_CTYPE`, `LC_MESSAGES`, `LC_NUMERIC`, `LC_MONETARY`, `LC_TIME`, and `LC_COLLATE` in any order. Each category may appear once. On a parse or compile error in any section, installation does not begin. Each completed entry is replaced atomically, so a file system error during installation may leave some new entries. Without `-i`, the source is read from stdin. Quoted strings, Unicode names `<Uxxxx>` and `copy "C"` are supported. `-f` accepts the name of a built-in encoding, UTF-8 by default. [Entry point](src/bin/localedef.rs) · [Locale loading](../user/README.md#локали-и-кодировки)

`copy "name"` takes the current category from a named locale source and compiles it with the requested charmap. For each non-empty `I18NPATH` entry, `localedef` checks its `locales/` subdirectory followed by the entry itself. The final search directory is `/usr/share/i18n/locales`. A named source may itself use `copy`. Compiled locale records are loaded by libc via `LOCPATH`. If no source is found, `copy` also looks for an installed record through `LOCPATH`. Installed `LC_MESSAGES`, `LC_NUMERIC`, `LC_MONETARY`, and `LC_TIME` can be converted without loss to the requested codeset. Compiled `LC_CTYPE` can be copied to another charmap when every table character is representable. Supplied charmap widths replace the stored width table. Compiled `LC_COLLATE` can be copied to another charmap when the defined characters remain representable. Intervals, contractions, and weight expansions retain the original sorting order. A byte-order locale uses the bytes of its selected charmap. Older records with non-ASCII text and no embedded codeset use the `LC_CTYPE` record in the same locale directory. `localedef` records the selected codeset in new `LC_MESSAGES`, `LC_NUMERIC`, and `LC_MONETARY` records so installed copies can use these categories on their own. Older records remain readable.

`localedef -f ./charmap -i locale.src /tmp/example` reads a table of symbolic names from a file. In the header, `<code_set_name>` specifies the built-in encoding, and inside `CHARMAP` an entry of the form `<cyrillic-de> /xe4` associates a name with a single character. For this entry, set `<escape_char> /` and the CP1251 encoding, then use `<cyrillic-de>` in source strings. Bytes can be specified in hexadecimal, decimal, or octal form. The range `<upper009>...<upper011>` preserves the width of the decimal suffix. A two-dot form with hexadecimal suffixes is also supported, for example `<U202E>..<U202F>`. The initial encoded value is incremented by one for each subsequent name. If `WIDTH` or `WIDTH_DEFAULT` is present, the compiler also saves `LC_CTYPE` with widths. `WIDTH` accepts a name from the table or a pair of names specifying a range of encoded values from the table. The default width is one column. If the `LC_CTYPE` section is present, the width table is saved along with its classes. Without such a section, the built-in classes of the selected encoding are used. [charmap format](https://man7.org/linux/man-pages/man5/charmap.5.html)

In the `LC_CTYPE` section, you can define standard character classes. For example, `upper <U0410>;...;<U0412>` in the source for CP1251 adds А, Б, and В to the uppercase letter class. The classes are used in byte and wide libc functions. The compiler saves the mandatory POSIX groups and checks for incompatible memberships. `copy "C"` uses portable classes and C case rules. `toupper` and `tolower` accept pairs of the form `(<U0430>,<U0410>)`. If `toupper` is absent, ASCII pairs are used. If `tolower` is absent, a reverse table is built. If one uppercase letter has several lowercase correspondences, the reverse table selects the lowercase letter with the highest Unicode number. For a named class, declare `charclass "CyrTest"` and set the characters with the string `CyrTest <U0410>;...;<U0412>`. With a declaration without a list, the class remains empty. Names consist of 1–14 Latin letters and digits and begin with a letter. `grep`, `sh`, and `tr` select `LC_CTYPE` at startup and accept these classes for single-byte characters. User-defined encodings are not yet available.

`locale` shows the values of `LANG`, `LC_*`, and the effective settings for the categories selected by default. `locale -ck LC_NUMERIC` prints the numeric libc settings, `locale charmap` — the encoding of the current locale. `locale -m` lists the encodings of the built-in profiles `LC_CTYPE`, including ASCII, ISO‑8859‑1, and UTF‑8. Translation directory names can be selected via `LC_MESSAGES`. `LC_TIME=ru_RU.UTF-8 date +%B` shows the Russian name of the month. [Entry point](src/bin/locale.rs) · [Keywords](src/bin/locale/keywords.rs) · [Guest check](../tests/locale-command.py) · [POSIX.1-2024 locale](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/locale.html)

`locale -a` prints built-in names and names from `LOCPATH` and `/usr/lib/locale` with at least one usable category. It sorts names by byte value and prints each name once.

By default, invalid or unrepresentable characters are replaced with `?`, and `-c` skips them. `-s` disables character error messages. On such errors, all modes return status 1. Skipped `-f` or `-t` use the encoding selected by `LC_ALL`, `LC_CTYPE`, and `LANG` in that order. The utility reads data in blocks and preserves an incomplete character between reads of the same file. [Entry point](src/bin/iconv.rs) · [Common converter](../user/src/encoding/conversion.rs) · [Guest check](../tests/iconv.py) · [POSIX iconv](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/iconv.html)

`cut -d : -f 1,6 /etc/passwd` outputs user names and home directories. `-f` selects fields with the specified delimiter or a tab by default. Lines without a delimiter are preserved in full, and with `-s` they are skipped. `-b` selects bytes and `-c` selects characters from `LC_CTYPE`. With `-b list -n`, a character is emitted whole if its last byte was selected. `-d` accepts a single character, including a multibyte character. Positions start at one. Ranges can be specified in any order, and output follows input order without duplicates. Without files and with the operand `-`, the command reads stdin. [Entry point](src/bin/cut.rs) · [Range selection](src/cut.rs) · [Guest check](../tests/cut.py) · [cut specification](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/cut.html)

In the guest shell, `sort -t : -k 3,3n /etc/passwd` orders records by numeric UID. The `-t` separator can be any single character in `LC_CTYPE`, including a multibyte character. `sort -m` merges sorted inputs, `-c` checks the order, and `-C` performs the same check without reporting a violation. `-u` leaves one line with each key. `-o` can point to an input file or its hard link. For ordinary text comparison, `LC_COLLATE=ru_RU.UTF-8 sort words` uses Russian order. The locale is selected by `LC_ALL`, `LC_COLLATE`, and `LANG`. The compiled order can be selected with the `LOCPATH=/tmp LC_COLLATE=example sort words` command. `-k` positions count characters in `LC_CTYPE`. The default field separator, `-b`, and leading blanks for `-n` use that locale's blank class. The options `-d`, `-f`, and `-i` prepare keys using the classes and case mappings from `LC_CTYPE` and compare them using `LC_COLLATE`. Numeric comparison uses the radix and thousands separator from `LC_NUMERIC` and compares digit sequences exactly. Ordinary sorting keeps the input in process memory, streaming merge reads one line from each input and buffers the result when the output inode matches one of the inputs. [Entry point](src/bin/sort.rs) · [Key comparison](src/sort.rs) · [Guest check](../tests/sort.py) · [POSIX sort](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/sort.html)

`uniq -c input` outputs the first line of each group of adjacent matches and the number of lines in the group. `-d` leaves only duplicate groups, and `-u` leaves single lines. `-f` skips fields using the `LC_CTYPE` blank class, then `-s` skips characters in that locale. Remaining text must be identical to match. If no file names are given, stdin and stdout are used. The second operand specifies the output file. The command checks that it does not point to the same inode before changing its length. [Entry point](src/bin/uniq.rs) · [Block line reading](src/bin/common/lines.rs) · [Guest check](../tests/uniq.py) · [uniq specification](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/uniq.html)

`sync` requests that pending filesystem changes be written and returns status 0 on success. The command acts on all guest filesystems. `make -C os exfat-check` checks reading a written file after forcibly stopping the emulator with an open descriptor and rebooting with the same disk. [Guest command](src/bin/sync.rs) · [Request handling in the POSIX service](../user/src/server/file_mapping.rs)

`tee [-ai] [file ...]` copies stdin to stdout and to each specified file. For example, `cat /etc/passwd | tee /tmp/accounts | wc -l` saves a copy and counts lines. `-a` enables append mode, `-i` ignores SIGINT. The operand `-` opens the file named `-`. The utility sends each block read to all available recipients and returns a nonzero status on an open or write error. [Source](src/bin/tee.rs) · [POSIX.1-2024](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/tee.html)

`true` and `false` exit with statuses 0 and 1 respectively. Both commands ignore arguments and output nothing. The shell executes them as built-in commands, and for direct invocation via `exec`, the archive includes `/bin/true` and `/bin/false`.

`echo [аргумент ...]` separates arguments with a space and terminates the line with a newline. According to XSI rules, the command outputs `-n` and `--` as text. The sequences `\n` and `\0NNN` specify bytes, and `\c` terminates output immediately. [Source](src/bin/echo.rs)

`dirname [--] строка` outputs the directory containing the last component of the path. For example, `dirname /src/bin/sh` outputs `/src/bin`. For a simple name and an empty string, the result is `.`, and for the root, including `//`, `/` is returned. [Source](src/bin/dirname.rs)

`basename [--] строка [суффикс]` outputs the last component of the path and removes the specified suffix if it is shorter than the component. For example, `basename /src/main.rs .rs` outputs `main`. For an empty string, an empty string is output; for a path consisting only of slashes, `/`. [Source](src/bin/basename.rs)

`head [-c число|-n число] [файл ...]` copies the first bytes or lines of each file. By default, the first ten lines are output. Without files and with the operand `-`, the command reads stdin. With multiple files, each output begins with the header `==> имя <==`. In a regular file, after block reading, the position is restored to immediately after the output data. When reading a pipe, `head -n` stops at the required newline, so `(head -n 1; cat) < файл` and `cat файл | (head -n 1; cat)` preserve the remainder for `cat`. [Source](src/bin/head.rs) · [POSIX.1-2024](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/head.html)

`tail [-f] [-c число|-n число] [файл]` outputs the last bytes or lines. By default, the last ten lines are output. The `+` sign starts output from the specified position from the beginning, counting from one. Without a file and with the operand `-`, the command reads stdin. The `-f` flag waits for new data on an open descriptor of a regular file or a named FIFO. For a pipe or FIFO on stdin, this flag is ignored. [Code](src/bin/tail.rs) · [Guest check](../tests/tail.py)

`printf format [argument ...]` outputs strings, bytes, and 64-bit integers. With a leading quote, numeric operands use the character value in `LC_CTYPE` (for example, `233` for `é` in UTF-8). For example, `printf '%2$s %1$04d\n' 7 ready` outputs `ready 0007`. The format is repeated for the remaining arguments. `%b` parses escape sequences in the argument, and `\c` in it terminates output. Floating-point number formats and width via `*` are not yet supported. [Formatting code](src/printf.rs) · [POSIX.1-2024](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/printf.html)

`chmod [-R] mode file...` changes file permissions. The mask can be specified with octal digits, for example `0640`, or with actions, for example `u=rw,g=u,o-rwx`. In actions without `u`, `g`, `o`, or `a`, `umask` is taken into account. A mode with a leading minus can be passed as `chmod -x file` or in the portable form `chmod -- -x file`. With `-R`, directory permissions are changed after the permissions of its contents. The utility follows symlinks specified as operands and skips symlinks inside the tree. Recursive traversal holds no more than two directory descriptors and works with nested paths longer than `PATH_MAX`. [Entry point](src/bin/chmod.rs) · [Permission parsing](src/file_mode.rs) · [POSIX.1-2024](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/chmod.html) · [Guest check](../tests/chmod.py)

`chown owner[:group] file...` changes the owner and, if necessary, the group in a single operation. `chgrp group file...` changes only the group. Names from the account databases take priority over numeric interpretation. `-h` changes the symlink itself. With `-R`, `-P` applies by default, while `-H` dereferences symlinks among the operands and `-L` dereferences them throughout the tree. Traversal applies changes through descriptors, including for paths longer than `PATH_MAX`. [Code](src/ownership.rs) · [Guest check](../tests/ownership.py)

`mkdir [-p] [-m mode] dir...` creates directories. `-m` sets the permissions of the final directory with an octal or symbolic mode. `-p` accepts existing directories and creates missing parents taking into account `umask` and with write and search permissions for the owner. [mkdir code](src/bin/mkdir.rs) · [POSIX.1-2024](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/mkdir.html)

`rmdir [-p] dir...` removes empty directories. With `-p`, the utility ascends to parents until it exhausts the path components or encounters an error. For example, `mkdir -p /tmp/work/cache`, then `cd /tmp` and `rmdir -p work/cache` remove both created directories if they are empty. Parent extraction in `dirname` and `rmdir -p` uses a common function that preserves internal separators and `..` components for subsequent resolution by the filesystem. [Path parsing](src/path.rs) · [rmdir code](src/bin/rmdir.rs) · [POSIX.1-2024](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/rmdir.html)

`ln [-fs] [-L|-P] source... target` creates hard links, and with `-s` writes the source path into a symbolic link. If the destination points to a directory, the utility takes the last name of each source for the new directory entry. For hard links, `-P` applies by default, which references the symlink itself. `-L` follows it. Replacement with `-f` requires space for a temporary directory and a new link. The destination is replaced after the link is successfully created. [ln code](src/bin/ln.rs) · [POSIX.1-2024](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/ln.html)

`rm [-dfiRrv] file...` removes directory entries. `-d` allows removing an empty directory, `-r` and `-R` remove a tree, and `-v` outputs the removed paths. `-i` matches confirmation against `yesexpr` from `LC_MESSAGES`. `-f` disables prompts and ignores missing files. Recursive traversal removes symlinks as separate entries and holds no more than two directory file descriptors. Descendants are opened one component at a time, so their full path can be longer than `PATH_MAX`. `/`, `.`, and `..` are protected from removal. [rm code](src/bin/rm.rs) · [POSIX.1-2024](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/rm.html)

`cp [-Pfip] source... target` copies the contents of regular files, FIFOs, and readable devices. Into an existing FIFO or a writable device, for example `/dev/null`, the command transfers all bytes sequentially, including zeros in sparse regions. `cp -R [-H|-L|-P] [-fip] source... target` also copies directories and creates new nodes for encountered FIFOs. `-P` copies the symlinks themselves, `-H` follows symlinks among the operands, `-L` follows symlinks throughout the tree. By default, `-R` uses `-P`. `-p` preserves permissions and timestamps and attempts to preserve the owner and group. `-i` requests confirmation using `yesexpr` from `LC_MESSAGES`, `-f` allows replacing a file when opening it for writing is refused. When copying between regular files, `cp` transfers data ranges known via `SEEK_DATA` and `SEEK_HOLE`. On exFAT, this preserves the zero tail without transferring its contents via 9P. The same path is used for cross-volume `mv`. Traversal stores directory read positions and keeps the number of open descriptors independent of depth. It opens each component relative to the parent directory, so the full path of a descendant can exceed `PATH_MAX`. In `/tmp` and on writable exFAT, a copy of a UNIX socket receives its own filesystem node without a bound endpoint. In `/tmp` and on writable exFAT, the privileged call `cp -R` preserves the type and `st_rdev` of character and block devices. Copies of `/dev/null` and `/dev/urandom` in `/tmp` and on exFAT use the same driver and receive their own permissions and inode. When replacing the destination with a symlink via `cp -P` or a special file inside the tree via `cp -Rf`, the new node is created before publication via `renameat`. If the new node cannot be created due to lack of space, the previous destination name remains accessible. [cp code](src/bin/cp.rs) · [POSIX.1-2024](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/cp.html)

`mv [-if] source... target` renames a file or moves one or more objects into an existing directory. For example, `mv /tmp/draft /tmp/final` renames within a single filesystem atomically. `-i` requests confirmation of replacement using `yesexpr` from `LC_MESSAGES`, `-f` disables the prompt; the last of these options takes effect. When moving between volumes, the command copies the tree under a temporary name in the destination directory, attempts to preserve metadata, and removes the source after publishing the copy. Cross-volume moves support regular files, directories, symlinks, and FIFOs on volumes where such nodes can be created. [mv code](src/bin/mv.rs) · [Copying](src/file_copy.rs) · [Removal](src/file_remove.rs) · [POSIX.1-2024](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/mv.html)

`mkfifo [-m mode] file...` creates named pipes in `/tmp`. For example, `mkfifo -m 0640 /tmp/events` creates a pipe with mode `0640`, and `test -p /tmp/events` checks its type. Without `-m`, the mode is `0666` taking into account `umask`. To exchange data, run `cat /tmp/events &`, then `printf 'ready\\n' >/tmp/events`. [mkfifo code](src/bin/mkfifo.rs) · [POSIX.1-2024](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/mkfifo.html)

`touch [-acm] [-r ref_file|-t time|-d date_time] file...` changes file timestamps and creates missing files taking into account `umask`. `-c` skips missing files. `-a` and `-m` select timestamps, `-r` copies them from the specified file, `-t` accepts a compact date, and `-d` accepts a POSIX date with fractional seconds.

A time without the `Z` suffix is interpreted according to `TZ`. UTC is used by default. POSIX strings with an offset and daylight saving rules are supported. If no daylight saving rules are present, the transitions `M3.2.0` and `M11.1.0` are used. For ambiguous local time, the earlier moment is chosen, and an interval skipped during the clock change produces an error. Among geographic names, `Etc/UTC` is available. [Utility](src/bin/touch.rs) · [Calendar calculations](src/calendar.rs) · [File timestamps](../user/README.md#временные-метки-файлов)

`date [-u] [+format]` outputs the guest's calendar time. Formats `strftime` use the POSIX locale, including the ISO week number and current zone data. `-u` selects UTC. The operand `mmddhhmm[[cc]yy]` sets the guest clock via `clock_settime`, which requires an effective UID of 0. Both commands use a common calendar and `TZ` rules. [Utility](src/bin/date.rs) · [Formatting](src/calendar_format.rs) · [Guest clock](../user/README.md#часы-posix-и-ожидание)

`link source target` creates a hard link named `target`. Both names refer to the same file. If the destination exists, the command exits with an error. [Entry point](src/bin/link.rs)

`unlink file` removes a single file name on a writable volume. The command exits with a nonzero status on error. [Entry point](src/bin/unlink.rs) · [Behavior of open descriptors](../user/README.md#запись-в-tmp)

<a id="измерение-времени-команды"></a>

### Command timing

The built-in command `times` prints two lines. The first shows the accumulated user and system CPU time of the shell, the second shows that of its terminated children whose status was obtained while waiting.

`time [-p] utility [argument...]` runs a command with the current environment and searches for a name without a slash via `PATH`. For example, `time -p cat /sample` outputs the file to stdout, and prints the elapsed, user, and system time to stderr on lines `real`, `user`, and `sys`. By default, the same C locale format is used. The time includes the command and the descendants whose termination it collected.

`time` passes through the command's exit code. For termination by a signal, code `128 + номер сигнала` is used. While waiting, `time` blocks SIGINT and SIGQUIT in itself in order to print statistics after the command is interrupted. A search failure yields 127, and the inability to run the found command yields 126. [Entry point](src/bin/time.rs) · [CPU accounting](../user/README.md#процессорное-время) · [POSIX.1-2024](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/time.html)

`timeout -k .2s 5s программа` runs a program through the guest namespace and waits for it by the monotonic clock. When the time expires, SIGTERM is sent, and after the specified `-k` interval the live process receives SIGKILL. By default, the signal is received by processes in the group; with `-f`, only the launched program. `-s` selects the signal. With a zero first interval, the timer is disabled; signals delivered to the monitor are still forwarded. When the time expires, the code is 124, and `-p` preserves the program's wait result, including termination by a signal. [Entry point](src/bin/timeout.rs) · [Guest check](../tests/timeout.py) · [POSIX.1-2024](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/timeout.html)

`nohup программа [аргументы...]` runs the program ignoring `SIGHUP`. If stdout is connected to a terminal, the output is appended to `nohup.out` in the current directory or to `$HOME/nohup.out`. The new file gets permissions `0600`. The terminal stderr uses the same output descriptor, and pre-redirected streams are preserved. [Code](src/bin/nohup.rs) · [Guest check](../tests/nohup.py) · [POSIX.1-2024 nohup](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/nohup.html)

`logger -i -p local3.info -t deploy 'deploy complete'` sends a record to the guest system log. By default `user.notice` is used. Without string arguments, the utility reads non-empty lines from stdin or the file `-f`. The log outputs records to the system console via the POSIX service and in the 9P profile uses the console export. A record is limited to 1024 bytes, including the header and newline. Bytes outside printable ASCII are encoded as `\xNN`. [Code](src/bin/logger.rs) · [Rust interface](../user/src/logging.rs) · [Guest check](../tests/logger.py) · [POSIX.1-2024 logger](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/logger.html)

`sleep seconds` suspends the process for a non-negative number of seconds according to the microkernel's monotonic timer. A decimal fraction can be specified, for example `sleep 0.125`. The duration is rounded up to the timer resolution. Upon receiving `SIGALRM`, the command terminates early with code 0. [Code](src/bin/sleep.rs) · [Guest check](../tests/sleep.py)

`kill [-s signal|-signal] pid...` sends a signal to processes and groups, by default `TERM`. Signal `0` checks for the existence of a recipient and the right to send it a signal. A negative group PID can be passed after `--`. `kill -l [status]` lists signal names or converts a signal number or shell exit status into a name. The built-in command `sh` also accepts `%номер` and other shell job designations. [Code](src/kill_command.rs) · [Guest check](../tests/kill.py)

`env [-i] [name=value...] [utility [argument...]]` runs the program with the specified variables. `-i` starts with an empty environment. On repeated assignment, the last value applies, and the resulting `PATH` determines where to look for the program. Without a program name, `env` prints the environment one pair per line in byte order of names. [Code](src/bin/env.rs) · [Guest check](../tests/env.py)

`xargs` converts stdin into arguments for one or more commands. For file names, use `find путь -print0 | xargs -0 команда`. `-n` limits the number of arguments per invocation, `-L` passes each logical line as one argument, and `-I` substitutes a string in place of the specified template. `-s` limits the size of the argument string, `-x` forbids shrinking the batch when the limit is exceeded, `-E` sets the end-of-input marker, `-r` skips empty input, `-t` prints the command, and `-p` reads confirmation from the controlling terminal and matches it against `yesexpr` from `LC_MESSAGES`. In text mode, `LC_CTYPE` determines which characters count as blanks. [Code](src/bin/xargs.rs) · [Guest check](../tests/xargs.py)

`nice [-n increment] utility [argument...]` changes the nice value for the command being run. For example, `nice -n 5 wc -l /sample` adds 5 to the current nice value. By default 10 is added. If there are insufficient rights to decrease the value, the program runs with the original priority. `nice` passes arguments and the environment, looks up the command via `PATH`, and returns its exit code. Codes 126 and 127 mean, respectively, a launch error of the found command and the absence of the command. [Entry point](src/bin/nice.rs) · [Process priority](../user/README.md#приоритет-процессов) · [POSIX.1-2024](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/nice.html)

`renice [-g|-p|-u] -n increment ID...` adds the specified amount to the nice value of each selected process. For example, `renice -n 3 -g 12` changes all processes in group 12. By default, PIDs are selected. With `-u`, the name is looked up in `/etc/passwd`, and processes are selected by saved UID. If at least one process in the selected group is inaccessible to the caller, the entire operation for that group fails with an error. [Entry point](src/bin/renice.rs) · [POSIX.1-2024](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/renice.html)

`id` shows the UID and GID of the current process and its supplementary groups. Effective identifiers are printed separately if they differ from the real ones. `id -u` and `id -g` print a single effective identifier, `-r` selects the real one, and `-G` prints all distinct groups. With `-n`, names are printed where available. Names and data for `id login` are read from the guest `/etc/passwd` and `/etc/group` with the usual read permission checks. [Entry point](src/bin/id.rs) · [Reading account records](../user/src/accounts.rs) · [POSIX.1-2024](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/id.html)

`ps` by default shows processes with the same effective UID and controlling terminal. `ps -A -o pid,ppid,pgid,state,nice,comm` prints all available processes and the selected fields. The selectors `-a`, `-A`, `-d`, `-e`, `-g` (by SID), `-G` (by real GID), `-p`, `-t`, `-U` and `-u` are supported. Names are read from the guest `/etc/passwd` and `/etc/group`. A process is included in the output if at least one selector matched. In `-o comm=Команда` a header can be specified. For output without headers, use, for example, `ps -p "$$" -o pid= -o comm=`.

The current field coverage of `-o` includes `pid`, `ppid`, `pgid`, `sid`, `uid`, `euid`, `ruser`, `user`, `gid`, `egid`, `rgroup`, `group`, `nice`, `state`, `tty`, `etime`, `time`, `pcpu`, `vsz`, `comm` and `args`. `gid` and `egid` print numbers. `rgroup` and `group` print the names of the real and effective group or the corresponding GIDs if the name is unavailable. `pcpu` is computed over the process lifetime. `ps -A -o pid,vsz,comm` shows the size of mapped memory in KiB. `args` shows the prefix of the original argument list available to this user.

`ps -f` prints the full XSI table. `UID` shows the owner name or numeric UID, `C` — the integer CPU percentage over the process lifetime, `STIME` — the process creation date and time with second precision and the numeric time zone from `TZ` (UTC by default). `CMD` shows the original arguments, the name in square brackets if they are absent, or `<defunct>` for a terminated process before its status is collected. Explicit fields `-o` set the order and composition of the columns.

`ps -l` prints the long XSI table with a numeric effective UID. `F` sums the octal flags `1` after `exec`, `2` after a parent change when it terminates, and `4` when stopped by job control. `PRI` equals `NI + 20`. A smaller value corresponds to a larger CPU quantum. `SZ` is measured in pages of 4 KiB. `ADDR` contains a dash because the process has no single address in the virtual memory model. `WCHAN` shows the wait category and remains empty for runnable and terminated processes. `ps -lf` combines both tables and shows common columns once. [Entry point](src/bin/ps.rs) · [Kernel snapshot](../user/README.md#состояние-процессов) · [POSIX.1-2024](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/ps.html)

`ps -l -n /etc/ps-names` takes the labels `WCHAN` from a guest text file of up to 1024 bytes. The line `child waitchild` replaces the standard label `child` with `waitchild`. Valid categories are `ipc`, `deferred`, `uart`, `child`, `timer`, `signal`, `stop` and `word` for waiting for a word in memory. A label consists of Latin letters, digits, dots, underscores and hyphens. Empty lines and comments with `#` are skipped. Built-in names apply to the other categories. On a repeated category, an invalid line, or a read error, `ps` prints diagnostics and returns code 1. [Namelist parser](src/bin/ps/namelist.rs)

`getconf OPEN_MAX` shows the effective descriptor limit of the process, `getconf NAME_MAX /tmp` — the name limit on the volume, and `getconf PATH` — the standard program search path. Names from the current headers `<unistd.h>` and numeric constants from `<limits.h>` are supported. For a known value that is not yet available, the utility prints `undefined` and returns 0. A query error yields code 1 and a message on stderr. `-v DCPU32_ILP32_OFFBIG` selects the same values as the default profile. The names of the standard POSIX compilation profiles remain unavailable. [Entry point](src/bin/getconf.rs) · [Configuration interfaces](../user/README.md#ограничения-пути-и-дескриптора) · [POSIX.1-2024](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/getconf.html)

`pathchk /tmp/new/report.txt` checks the validity of a path via the guest POSIX service. It uses name limits and directory search permissions in the 9P space. Missing components are acceptable if their names are suitable for the containing volume. `pathchk -pP -- ./report.txt` checks portability against the minimum POSIX limits and rejects an empty path and components with a leading hyphen. On success, the utility prints nothing and returns 0. [Entry point](src/bin/pathchk.rs) · [Guest check](../tests/pathchk.py) · [POSIX pathchk](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/pathchk.html)

`uname` without parameters prints the OS name `DCPU-32`. The parameters `-s`, `-n`, `-r`, `-v` and `-m` select the OS name, node name, release, version and architecture. `uname -a` prints all fields in this order. The utility is installed in `/bin` of the standard guest disk. [Entry point](src/bin/uname.rs) · [Rust and C API](../user/README.md#идентификация-системы) · [POSIX.1-2024](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/uname.html)

`expr 2 + 3 '*' 4` prints `14`, and `expr root:0 : '\([a-z]*\)'` extracts `root` from the beginning of the string using BRE. Arithmetic uses signed 64-bit numbers. String comparisons and BRE collating elements and equivalence classes follow `LC_COLLATE`. BRE character classes and match lengths follow `LC_CTYPE`. `getconf EXPR_NEST_MAX` shows the allowed parenthesis depth (32). Return codes 0 and 1 distinguish a non-zero result from zero or an empty string. Code 2 means an expression error, code 3 means overflow or an execution error. [Entry point](src/bin/expr.rs) · [Evaluation](src/expr.rs) · [Guest check](../tests/expr.py) · [POSIX.1-2024](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/expr.html)

`expand -t '4,8,16' file` replaces tabs with spaces at the specified positions. By default the step is eight columns. `unexpand file` compresses indentation, and `-a` and `-t` enable conversion of suitable spaces within lines. Both commands read files or stdin and use the display widths from `LC_CTYPE`. `unexpand` also uses the locale blank class. [Code](src/tabs.rs) · [POSIX expand](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/expand.html) · [POSIX unexpand](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/unexpand.html)

`tabs` configures the hardware tab stops of VT510 and xterm on the stdout terminal. The command without arguments sets tabs every eight positions, and `tabs -0` clears them. `tabs '1,10 +10 +10'` sets absolute positions and increments. XSI templates and terminal selection via `-T` or `TERM` are supported. The list is validated in full taking into account the terminal width before control sequences are sent. [Code](src/bin/tabs.rs) · [Guest check](../tests/tabs-command.py) · [POSIX tabs](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/tabs.html)

`fold -sw 40 file` wraps long lines after the last eligible blank in `LC_CTYPE`. By default the width is 80 columns, using the display widths from the locale. The `-b` option measures bytes and still preserves whole characters. In column mode, a tab advances to the nearest eight-column position, Backspace moves the position left, and carriage return resets it. Without `-s`, the utility processes input in blocks and may pass a full output block further down the pipeline before the end of the line. [Entry point](src/bin/fold.rs) · [Guest check](../tests/shell-root.py) · [POSIX.1-2024](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/fold.html)

`split -b 1k input /tmp/part-` splits a file into parts of 1024 bytes, starting from `/tmp/part-aa`. `-l` sets the number of lines, and `-a` changes the length of the alphabetic suffix. The input `-` means stdin. Empty input yields zero files. When suffixes are exhausted, the utility keeps the written parts and returns an error. [Entry point](src/bin/split.rs) · [POSIX split](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/split.html)

`csplit -f part- input '/^chapter/' '{2}'` splits text before lines found by a POSIX basic regular expression. The operand `%шаблон%` skips a part, an integer sets the line number, and `{N}` repeats the previous operand. `-n` sets the width of the numeric suffix, `-s` disables printing sizes, `-k` keeps new parts on error. The utility accepts stdin via `-` and stores the input and line index in memory. Patterns use `LC_CTYPE` for character decoding and classes and `LC_COLLATE` for collating elements. [Entry point](src/bin/csplit.rs) · [Part boundaries](src/bin/csplit/sections.rs) · [Guest check](../tests/csplit.py) · [POSIX.1-2024 csplit](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/csplit.html)

`uuencode -m file file >file.uue` encodes binary data in Base64 with a name and access permissions. Without `-m`, the historical format is used. `uudecode -o restored file.uue` restores the bytes and access permissions, and `-o -` and `-o /dev/stdout` output the bytes to stdout. The decoder validates the entire block before opening the output file and keeps the validation result in memory. [Encoder](src/bin/uuencode.rs) · [Decoder](src/bin/uudecode.rs) · [Guest check](../tests/uuencode.py)

`sed -n -E 's/^([^:]+):.*$/\1/p' file` runs the stream editor. The script can be passed as an argument, assembled from the parameters `-e` and `-f`, or used with stdin. Address ranges, BRE/ERE substitutions with captures, branches, the hold buffer, and the commands `r` and `w` are supported. The input files form a single stream of lines. Regular expressions use `LC_CTYPE` for character decoding, classes and case, and `LC_COLLATE` for collating elements. Global substitutions advance by a whole character after an empty match. The `y` command transliterates whole characters. Address, substitution, and transliteration delimiters may be multibyte. The `l` command preserves printable characters in the selected encoding and folds long lines by display columns. [Entry point](src/bin/sed.rs) · [Parsing](src/bin/sed/script.rs) · [Execution](src/bin/sed/execute.rs) · [Guest check](../tests/sed.py) · [POSIX.1-2024 sed](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/sed.html)

`diff -u before after` compares two files and prints the changes with context. Normal output, the context formats `-c/-C` and `-u/-U`, editor command output `-e/-f`, locale-aware whitespace comparison `-b` and directory traversal `-r` are supported. The return code is 0 on a match, 1 on differences, and 2 on an error. The utility keeps the contents of the compared pair of files in memory. [Entry point](src/bin/diff.rs) · [Algorithm](src/bin/diff/changes.rs) · [Formats](src/bin/diff/render.rs) · [Guest check](../tests/diff.py) · [POSIX.1-2024 diff](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/diff.html)

`diff -u before after | patch target` applies changes to a guest file. `patch` reads the normal and context formats `diff`, including unified, as well as scripts created by `diff -e`. The utility searches for offset blocks by context, saves unapplied blocks to `.rej`, and with the parameter `-b` saves the original to `.orig`. The result is published via a temporary file in the same directory. The patch and intermediate versions of the processed text are kept in memory. [Entry point](src/bin/patch.rs) · [Formats](src/bin/patch/parse.rs) · [Application](src/bin/patch/apply.rs) · [Guest check](../tests/patch.py) · [POSIX.1-2024 patch](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/patch.html)

`ed -s file < commands` runs the line-editing script. To apply a script from `diff -e old new`, pass it to the editor and finish with the commands `w` and `q`. The editor supports ranges, marks, search and substitutions with BRE, undo, and multiline command lists `g` and `v`, and interactive traversal of `G` and `V`. Writing via the guest POSIX preserves the identity of an existing file, including its hard links. The command `w` overwrites the file in place. The buffer and the undo snapshot are kept in memory. The commands `!`, `e !`, `r !` and `w !` run the guest `/bin/sh`. The command's output can be inserted into the buffer, and buffer lines can be passed to the command via a pipe. An escaped newline in a replacement splits the buffer line. SIGINT interrupts the current operation and returns the editor to command mode. SIGQUIT is ignored. On SIGHUP, the editor saves the modified non-empty buffer to `ed.hup` with permissions `0600`. If writing in the current directory is unavailable, it tries `$HOME/ed.hup`. To continue working, open the resulting file. Search and substitution use `LC_CTYPE` and `LC_COLLATE`. Global commands and substitutions accept multibyte delimiters. The `l` command preserves printable characters in the selected encoding, escapes literal dollar signs, and wraps by display columns. [Input and output](src/bin/ed.rs) · [Buffer and commands](src/bin/ed/editor.rs) · [Shell adapter](src/bin/ed/shell.rs) · [Guest check](../tests/ed.py) · [POSIX.1-2024 ed](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/ed.html)

`pr -2 -h report file` paginates text with headers and two columns. `-a` fills the columns left to right, `-m` merges files by lines, `-n` numbers lines, and `-t` removes headers and page margins. The utility keeps one page in memory. The header date is taken from the file modification time; for stdin and merging, the guest's current time is used. Header dates use `LC_TIME` and `TZ`. Text width, tab stops, and single-character option arguments use `LC_CTYPE`. `-p` waits for Enter via `/dev/tty` before each page. [Entry point](src/bin/pr.rs) · [Page layout](src/bin/pr/layout.rs) · [Guest check](../tests/pr.py) · [POSIX.1-2024 pr](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/pr.html)

`cal 9 1752` shows September with a transition from 2 to 14 September. `cal 1752` outputs all twelve months, and `cal` without operands selects the current month by guest clock and `TZ`. The range is years from 1 to 9999. Month and weekday names come from `LC_TIME` and align by screen columns. [Entry point](src/bin/cal.rs) · [Calendar layout](src/bin/cal/layout.rs) · [Guest check](../tests/cal.py) · [POSIX.1-2024 cal](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/cal.html)

`nl -b 'p^root:' /etc/passwd` numbers lines matching the BRE. For the header, body, and footer of a logical page, the rules are set separately. Numbering continues between sections of one page and resets when moving to the next. `-p` preserves continuous numbering. Lines without a number have no prefix. The `-d` markers and the blank lines grouped by `-l` follow `LC_CTYPE`. BRE classes and collating elements follow `LC_CTYPE` and `LC_COLLATE`, respectively. [Entry point](src/bin/nl.rs) · [POSIX nl](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/nl.html)

`od -A x -t x1 -j 4 -N 16 file` outputs up to 16 bytes starting from the fourth offset. The utility merges input files into a single stream and supports numeric, character, and floating-point formats of DCPU‑32 ABI. Consecutive identical groups are collapsed to `*`; with `-v` all groups are output. The `-c` and `-t c` formats decode according to `LC_CTYPE` and mark continuation bytes of printable characters with `**`. Floating-point formats use the radix character from `LC_NUMERIC`. [Entry point](src/bin/od.rs) · [POSIX od](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/od.html)

`file /bin/sh /dev/tty file.txt` determines the object type and recognizes the contents of a regular file by its initial bytes. `-h` shows the target of a symbolic link, `-i` restricts the check to metadata, `-m rules` adds POSIX magic format rules, and `-M rules` uses only the specified rules unless `-d` is explicitly passed. The rules read numbers in DCPU‑32 byte order and support checks at arbitrary offsets. [Entry point](src/bin/file.rs) · [Magic rules](src/bin/file/magic.rs) · [Guest check](../tests/file.py) · [POSIX.1-2024 file](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/file.html)

`ar -rc libapp.a util.o` creates a GNU/SysV library with an ELF32 little-endian symbol index. `ar -t libapp.a` outputs a list of files, `ar -p libapp.a util.o` prints bytes, and `ar -xC libapp.a` extracts files without overwriting. Long names are preserved. Changes are published atomically via a temporary file. The current implementation keeps the source archive and the new version in the guest process's memory. [Entry point](src/bin/ar.rs) · [Archive format](src/bin/common/ar_encode.rs) · [Guest check](../tests/ar-command.py) · [POSIX.1-2024 ar](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/ar.html)

`nm -APg libapp.a` outputs external symbols with the archive and object name. The command reads ELF32 little-endian and regular `ar` archives, including those with long names. `-u` selects undefined symbols, `-v` sorts by value, and `-t d|o|x` sets the number base. An executable ELF without a symbol table produces a message and a successful exit code. [Entry point](src/bin/nm.rs) · [Reading ELF](src/bin/common/elf32.rs) · [Guest check](../tests/nm-command.py) · [POSIX.1-2024 nm](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/nm.html)

`strip app.elf libapp.a` removes debug sections and static symbols from an ELF32 little-endian executable. Load segments retain their offsets. Object files retain the symbols and relocations needed for linking. For modified archives, the GNU/SysV index is rebuilt. [Entry point](src/bin/strip.rs) · [ELF transformation](src/bin/strip/elf.rs) · [Guest check](../tests/strip-command.py) · [POSIX.1-2024 strip](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/strip.html)

`asa listing.txt` transforms the first byte of each line of a FORTRAN report. A space opens a regular line, `0` adds a line feed, `1` outputs a form feed character, and `+` replaces the previous line feed with a carriage return. The boundary between input files does not interrupt control character processing. [Entry point](src/bin/asa.rs) · [POSIX.1-2024 asa](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/asa.html)

`what -s app.elf` searches for an identifier after the SCCS marker `@(#)`. Without `-s`, the command outputs all identifiers from each file. With `-s`, it moves to the next file immediately after the first matching line found, including when reading from a FIFO. [Entry point](src/bin/what.rs) · [Guest check asa and what](../tests/asa-what.py) · [POSIX.1-2024 what](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/what.html)

`compress file` creates an LZW archive `.Z`, and `compress -g file` creates GZIP `.gz`. `-m lzw|gzip|deflate` selects the format, and `-b` sets the LZW code width or DEFLATE level. `uncompress` restores the file, and `zcat` decompresses both formats to stdout. The commands read and write in blocks. When processing in place, the source is deleted only after the finished file is published. For files with multiple hard links, use output to stdout via `-c`. [Entry point](src/bin/compress.rs) · [Common adapter](src/bin/common/compress/mod.rs) · [Guest check](../tests/compress-command.py) · [POSIX.1-2024](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/compress.html)

`ipcrm -q ID -S KEY -M KEY` removes System V message queues, semaphore sets, and shared memory segments. The lowercase options `-q`, `-s`, `-m` accept an ID, and the uppercase `-Q`, `-S`, `-M` accept a key. Permissions are checked by the POSIX service based on the credentials of the calling process. Shared memory that is already attached remains accessible until the last detach. [Entry point](src/bin/ipcrm.rs) · [Guest check](../tests/ipcrm-command.py) · [POSIX.1-2024 ipcrm](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/ipcrm.html)

`pax -w -f backup.tar project` creates a USTAR streaming archive. `pax -f backup.tar` shows the contents, `pax -r -f backup.tar` extracts it into the current directory, and `pax -rw project destination` copies a tree. To exchange via a pipe, use `pax -w project | (cd destination && pax -r)`. During extraction, paths are opened relative to directory descriptors via the guest POSIX and 9P. Absolute names, `..` components, and symbolic links in parent components are rejected. By default, writing uses USTAR. The `-x pax` option preserves long paths, link targets, names with arbitrary bytes, and nanosecond timestamps in extended headers. When adding entries, `-a` determines the format of a non-empty archive and rejects a mismatched `-x`. When appending to an archive with global pax headers, their fields are transferred to the headers of existing entries so that new entries retain their own metadata. `pax -w -x cpio -f backup.cpio project` writes portable ASCII CPIO (`odc`, signature `070707`). This format is also recognized when reading from a pipe. Hard links are preserved for regular files, symbolic links, FIFOs, and device nodes. When selectively extracting from CPIO, the contents are available under any selected name. [Entry point](src/bin/pax.rs) · [Extraction](src/bin/pax/extract.rs) · [CPIO codec](src/bin/pax/cpio.rs) · [Guest check](../tests/pax-command.py)

`pax -wu -f backup.tar project` adds new paths and appends versions of files with a later modification timestamp. The existing archive determines the format. As with `-a`, the utility publishes the updated archive after successful completion of writing.

In extraction mode, `-u` compares the time of each entry with the destination file. If the directory's own timestamp is newer at the destination, its descendants are still checked individually. In combination with `-n`, a match skipped due to time leaves the possibility of selecting the next suitable entry. A mismatch error means that the name did not occur in the archive at all.

`pax -r -f backup.tar -s '#^project#restored#' project` selects entries by their original names and extracts them with new ones. The `-s` rules use POSIX BRE and are applied until the first match. The `g` and `p` flags replace all matches and print the replacement, respectively. The `S` flag enables replacement in symbolic link targets. Hard link targets are transformed together with file names. [Path substitutions](src/bin/pax/rename.rs)

The `-X` option, when writing and copying, includes the directory at the volume boundary but does not traverse its contents. The boundary is determined by `st_dev` of each source operand. With `-L`, this rule also applies to directories opened via symbolic links. [Source traversal](src/bin/pax/create.rs)

`pax -rwl project destination` creates hard links to the source files where the file system permits it. If the files cannot be linked, for example across volumes, the utility copies the contents. Without `-H` and `-L`, the command links the symbolic link itself. With these options, it links the object it points to. [Copying via file descriptors](src/bin/pax/extract.rs)

`cat backup.tar | pax -ri` reads the archive from a pipe and prompts for names in `/dev/tty`. An empty string skips the entry, `.` accepts the proposed name, and EOF aborts the operation. In write and copy modes, `-i` works the same way. The `-s` substitutions are applied before prompting. [Interactive renaming](src/bin/pax/rename.rs)

When writing and extracting USTAR, PAX, and CPIO archives, `pax` transfers the type, permissions, number, and hard links of character and block nodes. For copying, `pax -rw`, the same rules apply. Nodes are restored via `mknodat` with the permissions of the calling process. In USTAR and PAX, the number is stored in the `devmajor` and `devminor` fields. CPIO stores the guest `st_rdev` in a six-digit octal field `c_rdev`. If the number does not fit, the archive entry fails with an error. [Guest check](../tests/pax-command.py) · [POSIX pax](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/pax.html)

In the verbose listing, `pax -v -f backup.tar` shows permissions, link count, owner, group, size or device number, date, and name. The date uses the `ls -l` format and the `TZ` time zone. For CPIO, the link count is taken from the header, and for USTAR and PAX without such a field, 1 is output. A repeated CPIO inode and USTAR/PAX hard link entries show the target after `==`. [Verbose listing](src/bin/pax/listopt.rs)

When extracting, writing, and copying, `-v` outputs the final entry name to stderr before processing its data. A newline appears when processing completes. On error, diagnostics begin on a separate line.

`pax -f backup.tar -o 'listopt=%(size)8u %F'` outputs the size and path of each selected entry. Fields of USTAR, PAX, and CPIO headers can be accessed. The formats `%T`, `%M`, `%D`, `%F`, and `%L` output the time, mode, device, path, and symbolic link target, respectively. Dates in verbose listings and `%T` use `LC_TIME` and `TZ`. Multiple `-o listopt=…` are combined into a single format in argument order. [List formatting](src/bin/pax/listopt.rs)

`pax -f backup.cpio -o 'listopt=%(c_filedata).32s %F'` outputs the first 32 bytes of data of each selected CPIO entry. The field includes the bytes of the symbolic link target in the archive. A single `%s` writes the data as a stream. Repeated and other transformations may keep the data of one entry in memory.

`pax -wt -x pax -f backup.tar project` restores the access time of read source files, directories, and objects saved as links. A failure to write the archive after reading a file does not cancel the attempt to restore its timestamp. The modification time of the source is preserved.

`pax -w -x pax -o times -f backup.tar project` writes `atime` and `mtime` into PAX extended headers. These fields are also preserved by default. When copying, `pax -rw -x pax -o times project destination` transfers both timestamps according to the rules of `-p`. When reading, a timestamp with precision higher than nanoseconds is rounded to the nearest nanosecond that falls at the same or an earlier moment.

`pax -r -pp -f backup.tar` preserves the permissions and sticky bit of directories regardless of `umask`. To restore setuid and setgid, specify `-pe` or `-ppo`. These bits are applied only after both owner identifiers have been successfully restored. [Metadata restoration](src/bin/pax/extract.rs)

`pax -w -x pax -o linkdata -f backup.tar project` writes the contents under each hard link name. This increases the archive size, but the selected name can be extracted separately. When extracting multiple names, `pax` restores the shared inode. [Writing archive data](src/bin/pax/tar.rs)

`pax -f backup.tar -o 'delete=security.*,delete=atime,listopt=%F %(atime)s'` ignores the selected fields of extended headers. When reading, priority returns to the base header, and entry boundaries are determined by the data size in the archive. When writing, `-x pax` skips matched fields. If the required value cannot be represented in USTAR without such a field, the entry fails with an error. [Header processing](src/bin/pax/tar.rs)

`pax -w -x pax -o 'exthdr.name=%d/meta.%p/%f' -f backup.tar project` sets the names of PAX service entries. The substitutions `%d`, `%f`, `%p`, and `%%` yield the directory, file name, PID, and percent sign. The template uses the path after renaming. If the service entry name does not fit in the USTAR header, the entry with the user template fails with an error. [PAX codec](src/bin/pax/tar.rs)

`pax -w -x pax -o 'comment=release,mtime:=123.25' -f backup.tar project` writes a comment into the global header and sets the time of each entry. When reading, `key=value` yields to the local archive field, and `key:=value` takes priority. `globexthdr.name` configures the global header name with the substitutions `%p`, `%n`, and `%%`. When appending, new global fields apply only to new entries. In owner-preservation mode, the names `uname` and `gname` are resolved via the guest user and group databases. [PAX parameter processing](src/bin/pax/tar.rs)

When extracting, `pax -o invalid=bypass` skips entries with invalid names. `invalid=binary` preserves the name bytes if the file system can accept them. `invalid=rename` requests replacement in the terminal, and `invalid=write` replaces invalid UTF‑8 sequences and NUL with the character `�`. Too-long names require interactive replacement. `invalid=UTF-8` allows preserving the original encoding where the conversion is unknown to the guest. [Name checking](src/bin/pax/invalid.rs)

`ipcs -a` outputs the state of System V message queues, shared memory, and semaphores. `-qms` selects the object types, and `-bcopt` adds columns. The POSIX service returns a consistent snapshot of objects. A user sees their own objects, objects they created, and records for which they have read permission. The command looks up owner and group names in the guest file system. [Entry point](src/bin/ipcs.rs) · [IPC snapshot](../user/src/ipc_status.rs) · [Guest check](../tests/ipcs-command.py) · [POSIX.1-2024 ipcs](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/ipcs.html)

`strings -a -t x -n 6 /bin/sh` outputs printable sequences of at least six characters with hexadecimal byte offsets. By default, the minimum is four, and offsets are hidden. `-t d` and `-t o` select decimal and octal notation. The utility always scans the entire file, including ELF, and reads stdin without operands. `LC_CTYPE` determines character decoding and printability. The minimum length counts characters, while `-t` reports byte offsets. Any non-printable character, invalid byte, or end of file terminates a run. [Entry point](src/bin/strings.rs) · [Streaming scanner](src/bin/strings/scan.rs) · [Guest check](../tests/strings-command.py) · [POSIX.1-2024 strings](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/strings.html)

`dd if=/archive.bin of=/tmp/part bs=4k skip=2 count=1` copies one block after the first two via the guest file service. `ibs` and `obs` set the sizes independently, and `iflags=fullblock` assembles short reads from a pipe. `seek` preserves the prefix of the output file, `conv=notrunc` also preserves the tail. `count=0` performs opens and seeks without reading input blocks. Case conversion, `swab`, fixed records `block` and `unblock`, and ASCII/EBCDIC tables are available. A block report is sent to stderr on completion and on SIGINT. [Entry point](src/bin/dd.rs) · [Record transformation](src/bin/dd/records.rs) · [Guest check](../tests/dd.py) · [POSIX.1-2024 dd](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/dd.html)

`gencat /tmp/app.cat /app.msg` merges message text with an existing catalog. A set is defined by the `$set` directive, a set is deleted by `$delset`, and a message number without a space and text deletes an individual message. For example, `printf '1 hello\n' | gencat /tmp/app.cat -` creates message 1 in the default set. The operand `-` in place of the catalog selects stdout. The finished catalog is available to the guest libc via `catopen()` and `catgets()`. When writing to a file, the utility prepares a new catalog in the same file system directory and replaces the name via `rename()`. [Entry point](src/bin/gencat.rs) · [Source parsing](src/bin/gencat/source.rs) · [Guest check](../tests/gencat.py) · [POSIX.1-2024 gencat](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/gencat.html)

`xgettext -n -d app source.c` extracts translation keys from C and creates `app.po`. Arguments of the `gettext()` family from all domains end up in a single catalog. `-K TR:1` adds its own marker, `-a -x exclude.po` extracts all string literals with the specified exceptions, and `-j` appends keys to an existing catalog. The command reads C without the preprocessor. The new catalog contains a rule for two plural forms, which the translator can replace with a rule of the target locale. The filled PO is compiled by the `msgfmt` command. [Entry point](src/bin/xgettext.rs) · [C parsing](src/bin/xgettext/source.rs) · [Guest check](../tests/xgettext.py) · [POSIX.1-2024 xgettext](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/xgettext.html)

`msgfmt -cv -o app.mo app.po` compiles a PO catalog into GNU MO. Multiline strings, plural forms, `domain` sections, and lookup of entries via `-D` are supported. The `-f` option enables `fuzzy` entries, and `-cv` checks boundary line translations and argument types `printf` of `c-format` entries. The finished file is published via a temporary file in the same directory. The guest libc reads such catalogs via `gettext()` and `ngettext()`. [Locale and domain setup](../user/README.md#переводы-gettext) [Entry point](src/bin/msgfmt.rs) · [PO parsing](src/bin/msgfmt/po.rs) · [MO writing](src/bin/msgfmt/mo.rs) · [Guest check](../tests/msgfmt.py) · [POSIX.1-2024 msgfmt](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/msgfmt.html)

`TEXTDOMAINDIR=/usr/share/locale LC_MESSAGES=fr gettext app 'hello'` reads the translation from domain `app`. The domain is selected from the operand, the `-d` option, or `TEXTDOMAIN` in that order. `ngettext app 'one file' '%d files' 2` selects the plural form by catalog. By default, both commands preserve backslashes and write the string without an added newline. `-e` handles C escaping, and `gettext -s` joins messages with spaces and adds a newline, which can be disabled via `-n`. [Commands](src/bin/common/gettext_command.rs) · [Guest check](../tests/libintl.py) · [POSIX.1-2024 gettext](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/gettext.html)

`tr '[:lower:]' '[:upper:]'` converts characters to uppercase using the case pairs of the current single-byte locale. The utility understands ranges, classes, octal codes, and repeats in the replacement string. `-d` deletes the selected bytes, `-c` selects the byte complement in binary order, and `-C` uses characters from `LC_CTYPE` ordered by `LC_COLLATE`, and `-s` squeezes repeats after conversion. For a short replacement string, its last byte is repeated. In UTF-8 locales, ordinary translation, deletion, and squeezing operate on complete characters, including classes and consecutive octal escapes that encode one character. [Entry point](src/bin/tr.rs) · [POSIX tr](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/tr.html)

`join -t : -1 3 -2 3 -o 0,1.1,2.1 /etc/passwd /etc/group` matches already sorted records by the third field and outputs the key and names. A repeating key yields all record pairs in input order. `-a` includes unmatched lines of the specified file, `-v` keeps only them, and `-e` fills empty fields selected via `-o`. Keys use the same `LC_COLLATE` order as `sort`. Keys with equal collation weights match, including different byte strings. By default, runs of blank characters from `LC_CTYPE` delimit input fields and one space separates output fields. The `-o` list accepts commas or locale blanks. `-t` uses one character from `LC_CTYPE` for both input and output and preserves empty fields between adjacent separators. [Entry point](src/bin/join.rs) · [POSIX join](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/join.html)

`tsort [-w] [file]` reads name pairs from a file or standard input. For example, `printf 'headers objects\nobjects program\n' | tsort` will output `headers`, `objects`, and `program` on separate lines. On a cycle, the command lists its nodes in stderr and continues output. The `-w` option returns the number of detected cycles with a maximum of 124. Status 125 is reserved for input, output, and argument errors. [Utility](src/bin/tsort.rs) · [Algorithm](src/bin/tsort/graph.rs) · [POSIX.1-2024](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/tsort.html)

`sort file1 | comm -12 - file2` outputs common lines if `file2` was sorted using the same `LC_COLLATE`. Collation ties are ordered byte by byte, and only identical lines match. Without filters, `comm` outputs three columns for lines of the first file, the second file, and matches. The `-1`, `-2`, and `-3` options hide the corresponding columns. Repeats are matched pairwise. [Entry point](src/bin/comm.rs) · [Guest check](../tests/shell-root.py) · [POSIX.1-2024](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/comm.html)

`paste -d ',' /etc/passwd /etc/group` joins corresponding lines with a comma. `-s` joins all lines of each file into one. Each `-` operand reads from a single stdin, so `paste - -` splits the input into pairs of lines. The delimiter list cycles over whole characters in `LC_CTYPE`. `\0` denotes an empty delimiter. [Entry point](src/bin/paste.rs) · [Guest check](../tests/shell-root.py) · [POSIX.1-2024](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/paste.html)

`grep` reads files via the guest file service and supports stdin and pipelines. For example, `grep -n '^root:' /etc/passwd` searches in the archive root, and `grep -Fix root` compares whole lines case-insensitively. Supported are BRE by default, ERE with `-E`, lines with `-F`, repeated `-e`, and pattern files `-f`, output `-c`, `-l`, `-n`, quiet mode `-q`, and inversion `-v`. BRE search supports backreferences, for example `grep -x '\(..\)\1'` selects lines from two identical pairs of characters. Case-insensitive BRE, ERE, and fixed-string search use the selected `LC_CTYPE`. For example, `LC_ALL=C.UTF-8 grep -Fix k` accepts a line containing `K`. Fixed-string search compares complete characters in this mode and writes the original bytes. [Entry point](src/bin/grep.rs) · [Pattern selection](src/bin/grep/patterns.rs) · [Guest check](../tests/shell-root.py) · [POSIX.1-2024](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/grep.html)

`logname` prints the login name of the current console session. In a shell started via `make -C os shell`, the command will output `root` from `/etc/console-login`. Redirecting stdin and the `LOGNAME` variable do not affect the output. [Entry point](src/bin/logname.rs) · [Reading the session record](../user/src/login.rs) · [POSIX.1-2024](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/logname.html)

`who` lists registered sessions from the guest utmpx database. In the boot profile, `shell-image` the first shell records the boot time and user login from `/etc/console-login`. Re-running the shell via `exec` preserves the original records. `who am i` and `who -m` select the record of the controlling terminal of the current session, even when stdin is redirected. `who -q` outputs the names and number of sessions, and `who -T` shows permission to write to the terminal. Specify a file in the custom utmpx DCPU-32 format to read a saved copy. The `-b`, `-l`, `-p`, and `-d` options show published events. `who -t` obtains timestamps before and after the last time change from the microkernel. When a file is explicitly specified, the command reads time events from that file. Timestamps use `LC_TIME` and `TZ`. For `who -u`, idle time is calculated from the calendar timestamp of the last input on the device. After the system clock is changed, the calculation reflects the difference according to the new clock. If the account does not contain an exit status or the device has not yet recorded input, the command outputs `?` in the corresponding field. The system has no runlevels, so `-r` outputs no records. [Entry point](src/bin/who.rs) · [Reading the database](../user/src/utmpx/database.rs) · [Guest check](../tests/who.py) · [POSIX.1-2024](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/who.html)

`tty` shows the name of the device opened on stdin. In the guest console, the command prints `/dev/tty` and returns 0. The `tty </dev/null` command prints `not a tty` and returns 1. On an argument or I/O error, it returns 2 and outputs diagnostics to stderr. The utility leaves the input bytes in the descriptor for the next command. [Entry point](src/bin/tty.rs) · [Terminal name query](../user/src/client.rs) · [POSIX.1-2024](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/tty.html)

`stty -a` shows the window size, speeds, flags, and control characters of the guest terminal on stdin. Without arguments, the command outputs the window size, speeds, and differences from the boot settings. `stty size` outputs the number of rows and columns, `stty rows 30 cols 100` changes the size. `stty speed` shows the output speed in baud, `stty 115200` changes both speeds, and `stty ispeed 9600 ospeed 115200` sets them separately. Supported are input, output, and local mode flags from `termios.h`, the operands `min`, `time`, `sane`, `ek`, `nl`, `-nl`, and control characters, for example `stty intr '^C'` or `stty quit undef`. [Entry point](src/bin/stty.rs) · [Terminal API](../user/README.md) · [POSIX.1-2024](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/stty.html)

In the guest shell, `saved=$(stty -g)` saves the attributes, and `stty "$saved"` restores them. Save the window size separately via `stty size`. Format `dcpu32-v5` includes both speeds and `echoctl`. When reading formats `dcpu32-v1`–`dcpu32-v4`, settings that are not in the string retain their current values. The utility applies the attributes via `tcsetattr` after parsing all operands. The end-to-end test runs this scenario in two text boot profiles. [POSIX service client](../user/src/client.rs) · [Guest test](../tests/programs.py)

`mesg` shows or changes permission for other users to write to the terminal. The utility checks stdin, stdout, and stderr in order. `mesg y` enables group write and write for others, `mesg n` disables them. The 9P server applies the mode on the slave PTY or on `/dev/console` for the boot console. New opens check the current mode. It can be changed by the owner or root. [Entry point](src/bin/mesg.rs) · [Guest check](../tests/who.py) · [POSIX.1-2024](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/mesg.html)

`write user [terminal]` finds the recipient's session in utmpx and opens its terminal for writing via the file service. If the terminal is not specified, the command selects the first terminal available for writing. The right to a new open is determined by the device mode, which `mesg` changes. The text can be passed from standard input, from a file, or via a pipe. The sender needs a registered session with a terminal. The command sends printable and space characters from `LC_CTYPE` in their original encoding. The recipient uses a terminal with the same encoding. Unrecognized and other non-printable bytes are shown as octal escapes. [Entry point](src/bin/write.rs) · [Guest check](../tests/who.py) · [POSIX.1-2024](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/write.html)

<a id="десятичные-вычисления"></a>

## Decimal calculations

Run `make -C os shell` and execute `printf 'scale=20; 1/7\n' | bc` in the guest. The utility processes files in argument order, then reads stdin. Supported are decimal calculations with multiword integers, scalar variables, `sqrt`, `length`, `scale`, and registers `ibase` and `obase`. The maximum for register `scale` is 4096 decimal places. Blocks, `if`, loops `while` and `for`, the `break` command, and the `++` and `--` operations work.

Arrays accept indices from 0 to 2047 after truncating the fractional part. Unwritten elements are zero. User functions support `define`, `auto`, `return`, and up to 32 nested calls. Parameters and local variables are visible to called functions and are restored on return. The `f(a[])` syntax passes a copy of the array. [Function parsing and call stack](src/bc/function.rs)

`bc -l` sets the initial `scale=20` and adds sine `s`, cosine `c`, arctangent `a`, natural logarithm `l`, exponential `e`, and the Bessel function of the first kind `j`. The functions return the result with the current `scale` and preserve its value. For example, `printf 'scale=32; 4*a(1)\n' | bc -l`. The guest implementation limits the intermediate scale to 12288 digits and the absolute order of the Bessel function to 4096. [Math library](src/bc/number/math.rs)

The entry point reads files via guest descriptors. The parser passes typed expressions to the evaluator, and the numeric module implements scaling and truncation according to the rules of `bc`. [Command](src/bin/bc.rs) · [Numeric module](src/bc/number.rs) · [Guest check](../tests/bc.py) · [POSIX `bc`](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/bc.html)

<a id="управление-терминалом"></a>

## Terminal control

`more -n 8 /etc/passwd` outputs seven lines at a time, leaving the eighth line for the prompt. Space and `b` page through, `j` and `k` move by a line, `/выражение` and `?выражение` search with a basic regular expression, and `:n` and `:p` switch files. `q` ends viewing. `more -s <input >output` squeezes sequences of empty lines. When stdout is redirected, ordinary copying preserves even the last line without an LF.

Files are opened via the guest POSIX service. The `:e имя` command expands the name according to shell rules and opens the file from the first page. An empty argument reopens the current file, and `:e #` returns to the previous one. An open error preserves the current screen. `R` re-reads an open regular file, and on a pipe it re-outputs the current screen from the buffer.

The `v` command launches the editor from `EDITOR` or searches for `vi` by `PATH`. For `vi` and `ex`, it passes `-c` with the number of the first visible line of the source file. After the editor exits, viewing continues from the same page. [Launching the editor](src/bin/more/editor.rs)

`=` or Ctrl+G shows the current file in the list. For a regular file, the program also outputs the source line number, the byte offset from the start of the file, the size, and the percentage of bytes before the current position. The position points to the start of the next screen line. For stdin and a file shorter than a page, only the name and position in the list are output.

When viewing a pipe, reading the next page begins on the user's command. The width can be fixed via `COLUMNS`, the height via `LINES` or `-n`. With `SIGWINCH`, the utility updates the dimensions received from the terminal, recalculates line wrapping, and preserves the current position in the file. `SIGCONT` redraws the page even with the same dimensions. When redrawing a pipe, the utility uses the lines already read.

`more -t имя` starts viewing from a tag in the file `tags` in the working directory. Inside the utility, `:t имя` jumps to a tag. Supported are line numbers and literal patterns `/…/` and `?…?` with anchors `^` and `$`. When used together, `-t` determines the starting position, then `-p` is executed. [Reading tags](src/bin/more/tags.rs) · [POSIX `ctags` format](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/ctags.html)

`ctags example.c example.h` creates a sorted file `tags`. It includes function definitions, `typedef` names, and macros with arguments. `-f путь` selects another file, `-a` merges records with existing ones, and `-x` outputs a list with line numbers and line text to stdout. After `ctags example.c`, the `more -t Mexample` command opens the definition of `main`. Parsing supports definitions with separate parameter declarations and joins lines continued with a backslash before tokenizing. Tags preserve the address of the source line. Macros and conditional directives are not evaluated in this case. [Command](src/bin/ctags.rs) · [C parsing](src/bin/ctags/c.rs) · [Guest check](../tests/ctags.py)

A single `-p` parameter accepts one initial command. The current version stores the lines read in memory for backward movement and searching. [Entry point](src/bin/more.rs) · [Terminal dimensions and signals](src/bin/more/resize.rs) · [Screen lines and navigation](src/bin/more/page.rs) · [Guest check](../tests/more.py) · [POSIX `more`](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/more.html)

Run `make -C os shell` and execute `tput -T vt510 clear` in the guest. The `-T` parameter takes precedence over `TERM`. When `TERM` is empty or absent, the utility selects VT510. The loader shared with Curses looks for the compiled profile by `TERMINFO`, in `$HOME/.terminfo`, by `TERMINFO_DIRS`, then in system directories. If the file is absent, the built-in profiles `vt510`, `xterm`, `xterm-256color`, and `dumb` are available.

The `clear` command outputs the screen clear string. The `init` command uses the strings `is1`–`is3`, and `reset` prefers the corresponding strings `rs1`–`rs3`. Missing strings are skipped. Output goes through stdout taking into account delays from the profile. `make -C os shell-check` checks the built-in profiles and loading a record from the archive with the direct file service and via 9P. [Entry point](src/bin/tput.rs) · [terminfo loader](../user/src/curses/terminfo/ffi.rs) · [Guest check](../tests/tput.py) · [POSIX `tput`](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/tput.html)

<a id="поиск-процессов-по-файлу"></a>

## Finding processes by file

In the guest shell with effective UID 0, run `fuser -u /dev/tty` to see the PIDs and owner names of processes using the terminal. `fuser -c /tmp` searches processes across the whole volume, and `fuser -f /tmp/file` restricts the search to the specified file. Identifiers go to stdout. File names, usage reasons, and user names go to stderr. The letters `o`, `c`, and `r` denote an open descriptor, the working directory, and the process root.

The POSIX service resolves the path in the caller's namespace and matches files by device and inode. The snapshot covers processes registered with the POSIX service. The boot disk is represented by the service's internal block port, so to search the mounted volume, specify its directory. [Utility](src/bin/fuser.rs) · [Snapshot in the POSIX service](../user/src/server/file_usage.rs) · [Guest tests](../tests/fuser.py) · [POSIX `fuser`](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/fuser.html)

<a id="выполнение-файла-в-текущей-оболочке"></a>

## Executing a file in the current shell

`. file` executes the file's commands in the current shell. Changes to variables, the working directory and positional parameters persist after return. A name without `/` is searched for in `PATH`. Read permission is sufficient. For example, `. ./settings.sh` loads settings from a file in the current directory.

`return [код]` terminates the nearest function call or `.`. Without an argument it returns the current `$?`. An empty file yields 0. `exit` inside a file terminates the shell. Up to four nested `.` calls are supported. When combined with compound commands and substitutions, a common limit of five execution levels applies.

The `. ./settings.sh < /tmp/input` redirection passes `/tmp/input` to the commands from the file. The shell itself reads the commands through a separate descriptor. If the file cannot be opened or parsed, the interactive shell reports an error, and the non-interactive shell exits. [Loading a file](src/shell/run/source.rs) · [POSIX.1-2024, dot](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/V3_chap02.html#dot) · [POSIX.1-2024, return](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/V3_chap02.html#return)

<a id="функции-оболочки"></a>

## Shell functions

```sh
show() { cat "$1"; }
show /sample
```

After the name and `()`, specify a compound command. For example, a group `{ ...; }`, a subshell `( ... )` or a condition `if ... fi`. Redirections, here-documents and substitutions are evaluated on each call. During the call, the arguments become `$1`, `$2` and so on. `$0` is preserved, and the positional parameters of the calling command are restored on return.

The function table is separate from variables. `unset -f имя` removes a function. Assignments before a call to a user function are preserved in the current shell environment. In a subshell, substitution or separate pipeline stage, the changes remain in the child process. Up to 32 definitions share 8192 bytes of storage. Up to four active function calls are supported, with a common nesting limit for compound commands, `.` and substitutions. [Function execution](src/shell/run/functions.rs) · [POSIX.1-2024, §2.9.5](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/V3_chap02.html#tag_19_09_05)

<a id="замена-процесса-и-постоянные-перенаправления"></a>

## Process replacement and persistent redirections

`exec программа аргументы` replaces the image of the current process while preserving the PID and working descriptors. The shell searches for the program in `PATH` and passes it the exported variables and the assignments before `exec`. For example, `MODE=service exec /bin/server` starts a service instead of the shell. If the found file cannot be started, the non-interactive shell exits with code 126; if the file is absent, with code 127.

Without a program name, `exec` changes the shell's own descriptors. For example, `exec 3</sample` opens a file, `cat <&3` reads from that descriptor, and `exec 3<&-` closes it. An open descriptor is inherited when the next program is started. If an interactive `exec` fails, the redirections already performed remain in effect. The terminal control descriptor is kept separate from stdin. [Image replacement](src/shell/run/exec.rs) · [POSIX.1-2024, exec](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/V3_chap02.html#exec)

<a id="вычисление-команд-из-аргументов"></a>

## Evaluating commands from arguments

`eval` joins the arguments with single spaces, checks the syntax of the entire resulting text, and executes it in the current shell. Parameters are expanded according to the usual rules when `eval` is called and when the generated text is executed. For example, after `name=VALUE`, the command `eval "$name=ready"` assigns the value `ready` to the variable `VALUE`.

Empty input returns 0. If there is a syntax error in the generated text, its commands are not executed. `return`, `break` and `exit` act in the current call context. The generated text is subject to a limit of 1024 bytes, and nested calls share a common limit of five execution levels with compound commands, functions, `.` and substitutions. [eval implementation](src/shell/run/evaluate.rs) · [POSIX.1-2024, eval](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/V3_chap02.html#eval)

<a id="переменные-только-для-чтения"></a>

## Read-only variables

`readonly NAME=value` assigns a value and protects the variable from subsequent writes. If only a name is given, the protection preserves the variable's current state, including the absence of a value. `export NAME` can add the export attribute without changing the value. `readonly -p` outputs declarations with quoting for re-reading in a new shell.

The attribute applies to ordinary and temporary assignments, `unset`, `read`, arithmetic and `${NAME:=word}` substitution. It is inherited by the subshell. If `PWD` or `OLDPWD` are protected, `cd` reports an error before changing the directory. [Variable table](src/shell/variables.rs) · [POSIX.1-2024, readonly](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/V3_chap02.html#readonly)

<a id="разбор-параметров-сценария"></a>

## Parsing script parameters

`getopts optstring name [argument ...]` parses short options. By default it reads the script's positional parameters. A colon after a letter means a required argument. For example, `getopts ab: option` parses `-a`, `-b value` and `-bvalue`. Options can be combined, and `--` ends their parsing.

```sh
OPTIND=1
while getopts ab: option; do
    case "$option" in
        a) enabled=yes ;;
        b) value=$OPTARG ;;
        '?') exit 2 ;;
    esac
done
shift "$((OPTIND - 1))"
```

After parsing, `OPTIND` points to the first operand. An explicit `OPTIND=1` restarts parsing, including in the middle of an option group. A colon at the start of the option string disables diagnostics for an unknown option or a missing argument and places the problematic letter in `OPTARG`. A protected result variable causes error 2. [Implementation](src/shell/getopts.rs) · [POSIX.1-2024, getopts](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/getopts.html)

<a id="позиционные-параметры"></a>

## Positional parameters

```sh
sh -c 'test "$#" -eq 2 && cat "$@"' example /sample /other
```

`$0` contains the script path or the name passed after the `sh -c` line. The remaining arguments are available as `$1` and so on. For two or more digits, braces are needed, for example `${10}`. `$#` contains the number of parameters. `"$@"` preserves each argument, including an empty one, while `"$*"` joins the values with the first character of `IFS`. If `IFS` is unset, it joins with a space. If `IFS` is empty, the values are concatenated.

The `set` command without arguments outputs the defined shell variables in name order for the C locale. Values are quoted for re-reading by the shell. The output includes local and exported variables, including variables with an empty value.

The short flags `a`, `C`, `e`, `f`, `n`, `u`, `v` and `x` can be combined. For example, `sh -Cf сценарий` enables both modes, and `set +Cf` disables them in the current shell.

The commands `set -o` and `set +o` without an option name show the state of `noclobber`, `noglob`, `noexec`, `pipefail`, `errexit`, `nounset`, `allexport`, `verbose` and `xtrace`. To restore the settings later in the same shell, save them with the `set +o >/tmp/options` command, then run `. /tmp/options`.

`sh -e сценарий`, `set -e` and `set -o errexit` terminate the shell on a nonzero command status. In the conditions `if`, `elif`, `while`, `until`, before `&&` or `||`, and in a pipeline with `!`, the shell uses the status to control flow. For an ordinary pipeline, its final status is taken into account, including the `pipefail` mode. Subshells and command substitutions apply this mode in their own environment. On exit, the `EXIT` trap is executed. `set +e` disables the mode. [Executor](src/shell/run.rs) · [Guest check](../tests/errexit.py) · [POSIX.1-2024 set](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/V3_chap02.html#set)

`sh -u сценарий`, `set -u` and `set -o nounset` treat a reference to a missing parameter as an expansion error, including in arithmetic. An empty value is allowed. For example, `${CACHE:-/tmp}` still substitutes the default value, and `"$@"` without positional arguments yields an empty list. The error terminates a non-interactive shell; in an interactive one it returns control to the prompt. `set +u` disables the mode. [Parameter expansion](src/shell/parameters.rs) · [Guest check](../tests/nounset.py) · [POSIX.1-2024 set](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/V3_chap02.html#set)

`sh -a сценарий`, `set -a` and `set -o allexport` add a variable to the environment of child programs upon assignment. This applies to `NAME=value`, assignments in substitutions and arithmetic, `for` loop variables and values set by `read`, `getopts` and `cd`. `set +a` disables automatic export of subsequent assignments. An already set export attribute is preserved until `unset`. [Variable table](src/shell/variables.rs) · [Guest check via exec](../tests/allexport.py) · [POSIX.1-2024 set](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/V3_chap02.html#set)

`sh -v сценарий` and `set -o verbose` print the source input as it is read, including comments, line continuations and here-documents. `sh -x сценарий` and `set -o xtrace` print the expanded commands, assignments and arguments before execution. The trace prefix is set by `PS4`, for example `PS4='[$?] '`. Both modes write to the shell's stderr. `set +v` and `set +x` disable them. [Trace output](src/shell/run/trace.rs) · [Guest check](../tests/shell-trace.py) · [POSIX.1-2024 set](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/V3_chap02.html#set)

In a running script, `set -n` or `set -o noexec` stops execution and switches the remaining input to check mode. [Reading the script](src/shell/run.rs) · [Guest check](../tests/noexec.py) · [POSIX.1-2024 set](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/V3_chap02.html#set)

`set -- [аргументы]` replaces the parameters, and `shift [n]` removes the first `n` values. Without a number, `shift` removes one value. An invalid shift leaves the parameters in place and returns 1. `$$` contains the PID of the original shell, including in a child compound command. [Parameter storage](src/shell/parameters.rs) · [Word parsing](src/shell/syntax.rs)

<a id="переменные-и-окружение"></a>

## Variables and environment

```sh
SOURCE='/sample'
export SOURCE
cat "$SOURCE"
HOME=/tools cd
```

`NAME=value` changes the value in the current shell. Before an ordinary command, an assignment affects that command's environment. Before a special built-in command, it is preserved in the shell. `$NAME` and `${NAME}` substitute the value, and `IFS` sets the delimiters for unquoted substitutions. The current `LC_CTYPE` determines character boundaries in `IFS` and in expanded text. When `IFS` is unset, space, tab and newline are the delimiters. Assignments are expanded without field splitting.

`export NAME` marks a variable for passing to child processes; `export NAME=value` also sets the value. `export -p` prints commands that can restore the exported variables. `unset [-v] NAME` removes the value and the export flag. `PATH` participates in program search; `HOME`, `CDPATH`, `PWD` and `OLDPWD` participate in the operation of `cd`. The change storage is limited to 48 entries and 4096 bytes. [Variable storage](src/shell/variables.rs) · [Command execution](src/shell/run.rs)

<a id="значения-по-умолчанию-и-проверка-параметров"></a>

## Default values and parameter checking

`${NAME-word}` substitutes `word` if the variable is absent. `${NAME:-word}` also substitutes it when the value is empty. `${NAME+word}` selects `word` when the variable is set, while `${NAME:+word}` also requires a non-empty value. For example, `"${LOG_DIR:-/tmp}"` uses `/tmp` if the directory is unset or empty.

The shell evaluates only the selected word. Nested parameters and quotes work inside it. Up to 16 levels of operators with a nested word are allowed. In the forms with `-` and `+` without outer double quotes, the result is split according to `IFS`, taking into account quotes inside the word. [Implementation](src/shell/syntax/defaults.rs) · [POSIX.1-2024, §2.6.2](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/V3_chap02.html#tag_19_06_02)

`${NAME=word}` writes the expanded `word` if the variable is absent. `${NAME:=word}` also replaces an empty value. The value stored is the one after quote removal and before field splitting or pathname expansion. Subsequent substitutions immediately see the written value. Child commands of a pipeline, parenthesized groups and background jobs change their own environment. In the prefix of an ordinary command, such an assignment acts in its temporary environment.

`${NAME?word}` requires the variable to be set, and `${NAME:?word}` also requires a non-empty value. On error, the shell expands `word` and prints it to stderr without field splitting or pathname expansion. Without `word`, it prints a standard message. The script exits with code 2; the interactive shell accepts the next command. An error in a child command of a pipeline or in a background job terminates its shell, while the parent continues.

## Here-document

`command <<END` feeds the following lines up to `END` to standard input. A number before the operator selects the descriptor. For example, `cat 3<<END <&3` reads the body through a copy of descriptor 3. On a line with several operators, the bodies are read in the order written.

`<<'END'` preserves the body literally. An unquoted delimiter allows parameter, command and arithmetic substitutions. `<<-` strips leading tabs from the body and the delimiter line. The shell expands the body when the redirection is applied. The bodies of skipped branches are only read.

The command together with its bodies is placed in the current 1024-byte logical command buffer. The expanded body is passed through a POSIX channel. [Parsing](src/shell/syntax/here.rs) · [Redirections](src/shell/redirection.rs) · [POSIX.1-2024, §2.7.4](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/V3_chap02.html#tag_19_07_04)

<a id="подстановка-команд"></a>

## Command substitution

`$(commands)` and the backtick form run commands in a child shell. It inherits variables, positional parameters and the working directory. For example, `here=$(pwd)` preserves the current directory, and `"$(cd /tools; pwd)"` substitutes `/tools`. Changes to the child shell's directory and variables remain local.

The shell captures stdout through a channel and removes trailing newlines. Internal newlines are preserved. Outside double quotes, the result participates in splitting according to `IFS` and pathname expansion. Null bytes are discarded. For a command without a name, such as `value=$(test '')`, its exit code is determined by the last substitution performed.

The result, after removing trailing newlines, must fit in the shell's word buffer. On overflow, the shell drains the channel, waits for the child process and reports an error. For nesting, the common parsing limit and the number of free microkernel tasks apply. [Parsing](src/shell/syntax/substitution.rs) · [Capturing stdout](src/shell/run/substitution.rs) · [POSIX.1-2024, §2.6.3](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/V3_chap02.html#tag_19_06_03)

<a id="арифметическая-подстановка"></a>

## Arithmetic substitution

`$((expression))` evaluates the expression and substitutes a decimal number. A 32-bit signed `long` DCPU-32 is used. Constants can be decimal, octal (`010`) and hexadecimal (`0x10`). A missing or empty variable yields zero. The value of a set variable must be an integer constant with an optional sign.

Precedence and assignments follow C rules. For example, `$((size += 2 * step))` updates `size`. The arithmetic branches `&&`, `||` and `?:` are evaluated only when necessary. Substitutions inside the expression are expanded before evaluation. Assignments are preserved in the executing shell, including separate areas for pipelines and background jobs.

An invalid expression, division by zero and an invalid shift produce a diagnostic on stderr and code 2. Addition, subtraction and multiplication work with overflow modulo 2³². The operators `++`, `--`, `sizeof` and the comma are not supported. [Evaluator](src/shell/arithmetic.rs) · [POSIX.1-2024, §2.6.4](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/V3_chap02.html#tag_19_06_04)

<a id="подстановка-тильды"></a>

## Tilde substitution

`~` at the beginning of a word expands to `HOME`, and `~login` reads the home directory of the specified user from the guest `/etc/passwd` via the POSIX service. In assignments, including `export NAME=value`, the tilde also expands after an unquoted colon. For example, `PATH=~/bin:~builder/bin:/bin`. Spaces and patterns in the substituted directory are preserved literally, and the unquoted suffix `~/*.txt` participates in file matching.

An empty `HOME` yields an empty argument for a separate `~`. If `HOME` is missing, the name is unknown, or the database file is unavailable, the shell preserves the prefix. The shell reads the database in blocks. [Parsing](src/shell/syntax/tilde.rs) · [Database access](../user/src/accounts.rs) · [POSIX.1-2024, §2.6.1](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/V3_chap02.html#tag_19_06_01)

<a id="длина-и-обрезка-параметров"></a>

## Parameter length and trimming

`${#NAME}` counts characters using the shell’s current `LC_CTYPE`. The C locale counts one character per byte. In UTF-8, a valid encoded character counts once and each invalid byte counts separately. `${NAME#pattern}` removes the shortest matching prefix, and `${NAME##pattern}` the longest. `${NAME%pattern}` and `${NAME%%pattern}` apply the same rules to the suffix. For example, `${path##*/}` leaves the last part of the path, and `${archive%.tar.gz}` removes the specified extension. If there is no match, the value is preserved.

In `"${path##*/}"`, double quotes keep the result as a single argument, while inside the pattern `*` continues to match any string. In `"${path#"$prefix"}"`, quotes inside the pattern make the value `prefix` literal. The pattern allows nested substitutions with a depth of up to 16 trimming operators. [Implementation](src/shell/syntax/substring.rs) · [POSIX.1-2024, §2.6.2](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/V3_chap02.html#tag_19_06_02)

<a id="подстановка-имён-файлов"></a>

## Filename substitution

```sh
cat /tools/*.txt
for file in /tools/*/report?.txt; do cat "$file"; done
```

After substitutions and word splitting, `sh` expands `*`, `?` and bracket patterns in command arguments and `for` lists. Matches are sorted using `LC_COLLATE`. In `ru_RU.UTF-8`, the shell uses `/bin/sort` once for each list of two or more matches and keeps the original filename bytes. An installed locale uses its `localedef` collation, and the C locale orders names by bytes. A leading dot in a name requires an explicit dot in the pattern. If there are no matches, the shell preserves the argument. Quotes and escaping preserve literal characters.

The shell and `glob()` use a shared traversal via the POSIX file client. It keeps one directory open at a time, so multi-level substitution works with a single free descriptor. [Path traversal](../user/src/glob.rs)

`set -f`, `set -o noglob` and `sh -f` disable filename substitution. `set +f` and `set +o noglob` enable it again. Names in redirections remain literal after quote removal and variable substitution. The result of substitution fits within the shell's existing limits on size and number of arguments. [Matching rules](src/shell/syntax/pattern.rs) · [Reading directories](src/shell/pathname.rs) · [POSIX.1‑2024](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/V3_chap02.html#tag_19_14_03)

<a id="чтение-строк"></a>

## Reading lines

```sh
while IFS= read -r line; do
    test "$line" = stop && break
done </sample
```

When continuing a line from the terminal, `read` expands the parameters `PS2` taking into account temporary assignments before the command.

The built-in command `read [-r] [-d delim] var...` processes one logical line from stdin. `-r` preserves backslashes. `-d` sets a single byte delimiter. An empty argument `-d ''` sets NUL. In an interactive shell, continuing an escaped line from the terminal is accompanied by the prompt `PS2`.

`IFS` splits the line at whole characters in the current `LC_CTYPE`. A backslash protects the following delimiter character unless `read -r` is used. The last variable receives the remainder of the line with whitespace delimiters trimmed at the edges. With an empty `IFS`, the entire line goes into the first variable. `read` returns 0 if it encountered a delimiter, and 1 at EOF, assigning among other things the remainder without a delimiter. The line after backslash processing is limited to 2048 bytes. The next command can continue reading from the same descriptor. [stdio adapter](src/shell/run/read.rs) · [Field parsing](src/shell/read_fields.rs) · [POSIX.1‑2024](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/read.html)

<a id="проверка-условий"></a>

## Condition testing

`test выражение` and `[ выражение ]` return 0 for true, 1 for false, and 2 on error. Both commands are built into `sh`. Invoking them by the name `/bin/test` or `/bin/[` runs a separate program with the same rules.

```sh
[ -r /sample ] && cat /sample
test /sample -ef /sample-link && pwd
[ 10 -gt 2 ] || exit 1
```

The forms with 0–4 operands from POSIX.1‑2024 are implemented. String comparison uses byte order of the C locale, and integers are compared without being limited by the machine word size. The checks `-r`, `-w` and `-x` use the effective UID and GID. `-h` and `-L` check the link itself, while the other file operations resolve it. `-t` checks whether the descriptor is associated with a terminal. [Expression rules](src/test_expression.rs) · [POSIX adapter](src/test_command.rs) · [End-to-end checks](../tests/programs.py)

<a id="группировка-команд"></a>

## Command grouping

```sh
{ pwd; cat /sample; } >/tmp/report
(cd /tmp; cat report)
```

The block `{ ...; }` is executed in the current shell. Before `}` one usually puts `;` or a newline. The braces `( ... )` create a child environment even for a single block. In it one can change the directory, variables and positional parameters, or call `exit`, while preserving the parent's state.

Redirections after the closing symbol apply to the entire block. Both forms can be used in a pipeline and in a background job. The status of the block equals the status of its command list. [Parsing rules](src/shell/syntax/conditional.rs) · [Verification on the emulator](../tests/programs.py)

<a id="условная-команда-if"></a>

## The if conditional command

```sh
if [ -r /sample ]; then
    cat /sample
elif [ -d /sample ]; then
    pwd
else
    exit 1
fi
```

`if` executes the condition list, then selects the first branch with a successful condition or `else`. The command's status equals the status of the selected branch, or 0 if no branch was executed. The shell first checks the syntax of all branches. After an unfinished `if`, interactive mode shows a continuation prompt.

A single `if` is executed in the current shell, so `cd` inside the selected branch changes its directory. When run in a pipeline or in the background, the branch is executed in a child process. Redirections after `fi` apply to the condition and the selected branch. The profile allows up to four levels of nesting of compound commands within 1024 bytes of a single command. [Grammar](src/shell/syntax/conditional.rs) · [Execution](src/shell/run.rs) · [End-to-end checks](../tests/programs.py)

<a id="циклы-while-и-until"></a>

## while and until loops

`while условие; do тело; done` repeats the body when the condition's status is zero. `until` repeats it when the status is nonzero. The loop's status equals the status of the last executed body, or 0 if the body never ran.

`break [n]` terminates the current loop or the `n`-th outer loop. `continue [n]` re-checks the condition of the selected loop. Both commands act in the condition and the body. If the depth is exceeded, the outermost loop in the current execution environment is selected. In this profile, outside a loop both commands with a valid number return 0, while an invalid operand gives status 2.

In interactive mode, Ctrl+C interrupts a running loop and returns status 130. Compound commands share the limit of four nesting levels. [Grammar](src/shell/syntax/conditional.rs) · [Execution](src/shell/run.rs) · [Terminal checks](../tests/shell-jobs.py)

<a id="цикл-for"></a>

## The for loop

```sh
for file do
    cat "$file"
done
```

Without `in`, the loop iterates over the positional parameters as `"$@"`, preserving empty values and spaces. The form `for name in word ...; do ...; done` first expands all the words of the list and only then assigns them to the variable one by one. Changes to variables and positional parameters in the body take effect in the shell, but the already-expanded list remains the same. An empty list returns 0. In other cases the result is determined by the last executed body.

`break [n]`, `continue [n]`, redirections after `done`, pipelines and background jobs work. The expanded list is limited to 128 values and 4096 bytes. The nesting depth of compound commands is limited to four levels. [Grammar and temporary storage of the list](src/shell/syntax/for_loop.rs)

<a id="сопоставление-шаблонов-в-case"></a>

## Pattern matching in case

```sh
case "$?" in
    0) pwd ;;
    1|2) exit 1 ;;
    *) exit 2 ;;
esac
```

`case` selects the first branch with a matching pattern. A single block can contain several patterns separated by `|`. The operator `;;` ends the selection, while `;&` executes the next branch without checking its patterns. With no matches, the command returns 0. After `esac` one can specify redirections for the entire block.

`case`, pathname expansion, and prefix and suffix removal use the shell’s installed `LC_COLLATE` for collating symbols such as `[[.ch.]]` and primary equivalence classes such as `[[=a=]]`. Set `LOCPATH` and `LC_COLLATE` in the shell after compiling the locale with `localedef`. Quotes and backslash keep special characters literal. The shell selects `LC_CTYPE` from the first nonempty value of `LC_ALL`, `LC_CTYPE`, and `LANG` at each pattern expansion. A change to these variables or to `LOCPATH` takes effect in the running shell. In UTF-8, `?` consumes one character, bracket expressions recognize multibyte characters and character classes, and parameter trimming keeps byte boundaries between characters. [case syntax](src/shell/syntax/case.rs) · [Matching](src/shell/syntax/pattern.rs)

<a id="перенаправления"></a>

## Redirections

`<` opens input, `>` creates or truncates a file, `>>` appends to the end, and `<>` opens a file for reading and writing. By default, operators with `<` refer to stdin, and those with `>` to stdout. A number from 0 to 9 can be written directly adjacent to the operator. For example, `2>/tmp/errors` redirects stderr, `2>&1` duplicates stdout, and `2>&-` closes stderr. Writable files are created on the [/tmp volume](../user/README.md#запись-в-tmp).

The pipeline assigns descriptors first, then the shell applies redirections from left to right. For a built-in command they take effect until it completes, including in the case of an error. A line consisting only of redirections is executed in a child process.

`set -C` or `set -o noclobber` prevents `>` from overwriting an existing regular file, including through a symbolic link. Output to devices and named pipes is allowed. `>|` explicitly allows overwriting. `set +C` or `set +o noclobber` disables the prohibition. For the protection to apply from the first command of the script, run `sh -C сценарий` or `sh -o noclobber сценарий`. [Redirection code](src/shell/redirection.rs)

<a id="как-проследить-конвейер"></a>

## How to trace a pipeline

By default, a pipeline returns the status of the last stage. `set -o pipefail` or `sh -o pipefail` selects the status of the rightmost unsuccessful stage. If all stages succeed, the result is zero. `set +o pipefail` restores the original rule. The setting is fixed when the pipeline starts. An unquoted `!` at the beginning of the pipeline inverts the result, turning zero into one and any nonzero code into zero. A successful background launch immediately gives status 0, and its result is available via `wait`. [POSIX.1-2024, §2.9.2](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/V3_chap02.html#tag_19_09_02)

1. The [sh entry point](src/bin/sh.rs) receives arguments through the [launch adapter](src/startup.rs), and the [parser](src/shell/syntax.rs) extracts commands and arguments.
2. The [executor](src/shell/run.rs) creates pipes, launches all stages via `fork` and closes its copies of the descriptors. In interactive mode, child processes wait until [the parent assigns the group and hands over the terminal](src/shell/foreground.rs). Then they reassign stdin and stdout via `dup2`, apply redirections and call `execvp` from the guest library.
3. [cat](src/bin/cat.rs) reads the file via the POSIX server and writes to the pipe. [wc](src/bin/wc.rs) reads the other end and updates the [counters](src/count.rs). The kernel returns statuses to the shell via `waitpid`.
4. The [job table](src/shell/jobs.rs) associates each status with a specific stage. The [foreground adapter](src/shell/foreground.rs) returns the terminal to the shell after a stop and hands it back on `fg`. The [check with a live terminal](../tests/shell-jobs.py) runs the same pipeline on direct and 9P images.

`make -C os check` checks the scripts from [programs.py](../tests/programs.py) on native ELF. `make -C os bench-wc` runs a single ELF `wc -l` on a single file 8 MiB from the [ABI criterion](../../docs/abi.md) in the direct profile and with a root via 9P. For each run the command checks the number of lines and outputs hashes, the number of steps and the time of the entire emulator run.

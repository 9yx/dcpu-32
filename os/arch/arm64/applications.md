# ARM64 console coverage

All 126 distinct shell and desktop commands in the OS Makefile build as individual AArch64 ELF files. This list excludes probes and demos. Some commands support a subset of the original modes, as described below.

The optional [Rust std application](../../user/guest-std/README.md#signed-arm64-applications)
uses the same signed ELF loader. Its stdprobe diagnostic is outside the 126 commands.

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
[PID 1](../../user/arm64/apps/loader.rs) asks the POSIX server to check the HMAC
before writing a temporary file, syncs it through POSIX, reads it back and
requests verification again. The old
version moves to `/data/previous/NAME` before the new file takes its place in
`/data/bin/NAME`. A missing primary falls back to the previous copy. An
interrupted write can leave a `.new` file which blocks replacement until cleaned up.
The two renames are separate operations. This is a lab deployment mechanism
with a shared key, without crash consistency guarantees for the whole volume.

The [server](../../user/arm64/posix.rs) selects the verification buffer
from the IPC sender. PID 1 uses the start of its staging window. A child
uses a bounded, page-aligned offset in its private library cache. The sender
stays blocked until the server returns a status. During exec the server
verifies the image directly. The USB monitor and verifier use one key in
service data. The build checks its placement in the flat image. Protect
the boot image and host artifacts, which still contain this key.

Each invocation reads the executable via POSIX and 9P. The [ELF reader](../../user/arm64/apps/executable.rs)
accepts a fixed two-segment AArch64 layout. The [linker script](../../user/arm64/apps.ld)
places the entry at 0x42001000 and writable data at 0x42200000. The
[kernel](tb128fu/memory.rs) publishes code from a non-executable staging area at
0x42400000, synchronizes caches and enables read-only EL0 execution.
## Processes

The console forks a command and waits for it. PID 2 serves POSIX calls and
9P file access. The [ARM64 adapter](main.rs) uses the common
scheduler for fork, exit, child status, signals and exec. Child writes to the
stack, ELF data, staging area and TLS are private. Duplicated descriptors
share the open file offset. The server handles exit notifications, deferred
pipe reads and close-on-exec.

The board needs unreserved RAM from 0x42000000 through 0x44ffffff.
The two boot tasks have separate slots. Three applications fit in the
base region. The [board adapter](tb128fu/mod.rs) enables six additional
[12 MiB banks](tb128fu/process_ram.rs) only when the boot FDT reports the entire
range 0x56000000 through 0x5a7fffff as RAM and neither static reservations,
the header reservation list nor the FDT itself overlap it. The physical
banks skip firmware regions and use the same virtual layout.
Run `proctest slots` on an extended board. It holds eight children on a
pipe until the next fork fails, then checks private data and exit codes
while reaping them in reverse order. A successful run returns zero.
At fork the [table builder](tb128fu/process_tables.rs) creates a private
TTBR0 root for each child. Staging and exec scratch use 2 MiB blocks.
Code, stack and data use 4 KiB pages so publication and partial ranges
preserve their neighbors. The POSIX server selects the IPC owner's root.
CPU 0 switches TTBR0 with an eight-bit ASID per slot. The boot tree
checks that all private pages are non-global. Fork invalidates the
inactive child's ASID before reusing its root. Publication invalidates
the current ASID on both permission changes. Both paths clean the data
cache through the alias used to copy the code, issue DSB ISH, IC IALLUIS,
DSB ISH and ISB before making it executable. The worker's TTBR switch
includes ISB before entering EL0. All EL0 mappings, including
shared text, are non-global. Workers retire just the outgoing local ASID
after switching to the idle root on ASID 255. That root omits user
stacks and the shared rendezvous page. Full local TLB invalidation
is still required for temporary changes to global GIC mappings.

Fork copies pages eagerly and returns EAGAIN when the slots are occupied.
Execution is cooperative. The console and POSIX server retain access to
device registers, DMA pages, the framebuffer, the debug snapshot and
service stacks, console globals and the service heap. Child roots restrict
these ranges at EL0. Private leaf tables keep the neighboring IPC buffers
accessible. CPU 0 checks the
permissions at each range boundary and at the UFS register page when
present, using AT S1E0R without touching the device.

The POSIX server runs on CPU 0. At boot, each available child slot gets
a permanent service root with ASID `SLOTS + slot`, distinct from the
application ASID `slot`. Both views use the same fixed data bank across
slot reuse. The server cannot execute the client's code. Changing the IPC
owner now selects a TTBR0 without rebuilding mappings or flushing the TLB.
The application ASID still needs invalidation on reuse and publication.

The linker reserves 216 KiB for nine service roots at the bottom of the
EL1 stack area and enforces at least 5.75 MiB of stack. `make check-process`
checks the staging page's physical address and EL0 code and table
permissions after address-space switches.

The two EL0 probes in `pairtest` exchange flags on a separate page.
Only their child roots receive temporary access. CPU 0 revokes it on
return, including diagnostic failures, and checks that the snapshot
page stays inaccessible throughout.

The console linker keeps its null buffer callback read-only so the loader
can use IPC from a child without access to service data. Each application
installs its callback in its own writable data. Console code and constants
remain readable by children. Only run trusted builds. Linux binaries are
unsupported.

Install the new monitor and rebuild all commands before using exec.
The console still passes a text line to the program. execve and execvp
pass counted arguments and environment strings with a leading zero byte.
The POSIX server checks permissions and the signed file before committing
a new context. Library resolution runs at startup in that new context.
Both /bin and /usr/bin command paths resolve to /data/bin.

ARM64 and DCPU-32 share [POSIX timer and CPU clock calls](../../user/src/posix_timers.rs).
A rebuilt `proctest cputimer` checks process and thread CPU clocks, a
one-shot timer on each clock, signal payloads, overrun counts and deletion.
The scheduler limits a preemptible dispatch to the earliest notification
on a clock charged by that dispatch, including time billed through POSIX
and its backend. CPU timers do not advance in idle. On cooperative Lenovo
builds the kernel posts expired CPU timers at the next trap, before
processing a signal wait. SIGEV_THREAD requires a notification worker
and remains unavailable on ARM64.

A rebuilt `proctest faults` forks five children and checks their exit
signals through `waitpid`. Misaligned PC and exclusive load each give
SIGBUS, an undefined instruction and unsupported SVC give SIGILL, and
a null load gives SIGSEGV. The [EL0 decoder](user_fault.rs) translates
exception classes and abort status into the shared kernel fault kinds.
The existing BRK child test still expects SIGILL. The console debugger
handles its own breakpoints separately.

Run `python3 -B usb_debug.py run proctest` with execprobe installed.
The test exercises fork, shared offsets, pipe EOF, waitpid, child faults,
failed exec and a successful exec with an empty argument and FD_CLOEXEC.
With a matching rebuilt `proctest`, the parent polls a pipe while the child
waits 10 ms in `poll(&mut [], 10)` before writing. Run `make check-process`
here to exercise both clients in QEMU without installing any applications.
The ARM64 adapter uses the shared poll wire format and waits for the earliest
monotonic poll deadline in RECEIVE_PROCESS_EVENT. The server selects a
deferred client's staging pages only after scheduler admission. On the
tablet, idle deadline waits still spin with IRQs masked.

Run `python3 -B usb_debug.py run eventtest` on a paired tablet with a working
RTC. This console command opens four temporary descriptors, checks eventfd
read/write, one-shot and edge-triggered epoll watches, timer disarm and an
absolute realtime poll, then closes the descriptors. It leaves one timer
unread across two waits to check that neither a consumed edge nor a
write-only poll reports it again. It needs no package installation. The
scripted QEMU profile uses an already expired absolute timer without a PMIC.
The broker sends both clock deadlines through the same receive operation.
A timer can wake a waiter before the enclosing poll timeout. Relative timers
use the architectural counter even for a realtime descriptor.
Use `python3 -B usb_debug.py run 'env -i K=value env'` to try replacement
with a different environment.

Use `ps -ef` to see the console and running commands. The
scheduler records the original argument list up to its snapshot limit.
The environment is excluded. `time true` reports wall time and the CPU
time accounted to waited children, including service work charged to them.
The console login record for `logname` lives at `/data/etc/console-login`.
The regular file must belong to UID 0 and disallow writes by group and
others. Without a configured record the command reports no login name.

Account lookups on ARM64 use /data/etc/passwd and /data/etc/group.
For newgrp, each path component must be owned by UID 0 and disallow writes
by group and others. Links are rejected. Requests requiring a group password
are denied. Supply shell input via a pipe, for example
`sh -c echo id -g | newgrp demo`. If the change fails, the shell runs with
the old group and its exit code can still be zero. Check the diagnostic and
the resulting group. With /data/etc absent, `check_apps.py --accounts`
creates and removes a temporary database to test both outcomes.

## Shared libraries

`cksum` calls `dcpu_crc_step` in `/data/lib/libcrc.so`, which imports
`dcpu_crc_table` from [libtable.so](../../programs/src/bin/cksum/libtable.rs).
The other 113 commands still link statically. Install the monitor supporting
transitive dependencies first. Install libraries before their consumers.
The next launch picks up changes to either library.

```sh
make install-apps COMMANDS="libtable.so libcrc.so cksum"
python3 -B usb_debug.py run 'app-id cksum'
make install-apps COMMANDS=libcrc.so
python3 -B usb_debug.py run 'app-id libcrc.so'
python3 -B usb_debug.py run 'app-id cksum'
```

With all programs installed and an empty `/tmp`, run `make apps COMMANDS=libtable.so`
then `python3 -B check_apps.py --replace-table` to test rejection of a damaged
upload, replacement, unchanged consumer versions and a known checksum.
The library uses the same HMAC, version check and backup directory as commands.
Only commands appear in `apps`. A missing dependency or unresolved symbol
stops execution with status 126 before the kernel publishes code.

Follow the [Rust export](../../programs/src/bin/cksum/libcrc.rs),
[linker script](../../user/arm64/dynamic.ld), [ELF64 reader](../../user/src/dynamic/elf64.rs)
and [loader](../../user/arm64/apps/loader.rs). An ET_EXEC or ET_DYN may specify
multiple DT_NEEDED entries. The loader resolves imports in breadth-first order,
starting at the executable. It checks each library's DT_SONAME against the
requested filename and loads each distinct library once, including cycles.
The limit is eight distinct libraries per invocation. Names are `lib` plus lowercase ASCII letters
and `.so`, up to 16 bytes total. The executable gets 1536 KiB and all
libraries share 512 KiB of each RX, RW and staging window. Each library
reserves the larger of its packaged file and RW memory size, rounded up to
4 KiB, at matching offsets in all three windows. Library code starts
at 0x42180000 and writable data at 0x42380000. All dynamic objects use two PT_LOAD
segments and PT_DYNAMIC. The loader uses DT_HASH for the symbol count,
binds global symbols eagerly and limits RELA writes to aligned RW slots.
It handles R_AARCH64_RELATIVE, ABS64, GLOB_DAT, JUMP_SLOT and TLS_TPREL.
Symbol versioning, lazy binding and constructors are unsupported. The [DCPU-32 ELF32 loader](../../user/src/dynamic/elf.rs)
retains its own ABI.

## Loading at runtime

The [ARM64 C entry points](../../user/arm64/dlfcn.rs) expose `dlopen`,
`dlsym`, `dlclose` and `dlerror` to linked applications. Use a library basename
or its absolute `/data/lib/` path. The current profile requires a named library.
RTLD_NOW and RTLD_LAZY both bind eagerly. The default scope is local.
RTLD_GLOBAL makes the dependency group available to later opens.
An explicit handle searches the requested module and its dependencies.

The console retains authenticated files in a 512 KiB cache for the duration
of one command. Startup and later opens share the same eight slots. Runtime
opening requires an executable that fits the 1536 KiB profile. Repeated
opens increment a reference count. The last close invalidates the handle.
Modules stay mapped until command exit, including mutable data and TLS.
Reopening issues a fresh handle. A failed open leaves live modules intact.

The fourth program header can describe PT_TLS in a shared library. The
single command thread uses TPIDR_EL0 and one aligned 4 KiB page per library.
The loader copies the initialization image and zeroes the rest. The
initial-exec model supports module-defined TLS symbols and offsets.
Thread creation, external TLS references and TLSDESC are outside this profile.

After installing the new monitor and the checksum libraries, run the
[diagnostic](../../user/arm64/dltest.rs) from the paired host. It checks
error clearing, handle lifetime, symbol scope and the [TLS counter](../../user/arm64/libtls.rs)
across an additional library load. Each run should print `dlopen TLS 41->43 OK`.
The diagnostic is included in `apps` in addition to the 126 ported commands.

```sh
make install-apps COMMANDS="libtls.so dltest"
python3 -B usb_debug.py run dltest
python3 -B usb_debug.py run dltest
```

## Shell and recipes

Install `sh man make ed ipcrm more sccs write proctest` with the current monitor. From the
paired host, pass the entire script as the remainder of the monitor line
after `sh -c `. The host shell removes the outer quotes in these examples.

```sh
python3 -B usb_debug.py run 'sh -c echo hello | wc -c'
python3 -B usb_debug.py run 'sh -c false & wait $!'
python3 -B usb_debug.py run status
python3 -B usb_debug.py run 'man -k ^echo'
```

The first command prints 6. The status after wait is 1. Use `sh /tmp/script`
for longer input. The [tablet adapter](../../programs/src/tablet.rs) preserves
the script for the [shared shell](../../programs/src/shell/run.rs).
The shell occupies one slot, leaving up to eight pipeline stages on the
extended board and two on the base layout. The full USB regression expects
the extended layout.
Interactive job control and custom signal traps are unavailable.
Use `ed -s` with input from a file or pipe. The editor inherits INT/HUP
dispositions and cannot save an emergency copy on hangup.

The [spawn implementation](../../user/src/spawn.rs) supports file actions,
signal masks and defaults. Identity, scheduling and session/group changes
return ENOSYS. Make uses its normal jobserver for `-j` and checks blocked interrupts
at command boundaries. Allow one slot per recipe shell plus slots for its
external commands. The scheduler still runs on one core. The signed man executable embeds the guest manual catalog.
Pages print directly unless a terminal pager is specified with PAGER.

The tablet uses the stream mode of `more`, including `-s` to squeeze
blank lines. It has no interactive pager controls. The single boot console
accepts `write` for the configured login using an inherited terminal output
descriptor. There is no PTY routing. SCCS checks blocked SIGINT at cancellation
points. A blocking read or validator wait can delay cancellation.

The default `tablet` terminal uses carriage return for `tput init` and
scrolls 12 lines for `tput clear` and `tput reset`. This preserves status
rows and the GPI panel. Use `-T vt510` for escape sequences intended for
another terminal. The tablet supports built-in descriptions only.

## Console limits

Use `put /tmp/in abc`, then `tr a-z A-Z < /tmp/in` for file input.
The console restores its event descriptor after the program exits. Interactive
stdin is unavailable. Use the sh executable for pipelines and quoting. Bare `ls`, `ls /tmp`,
`ls /data`, `uname`, `cat name` and `rm name` retain the console shortcuts.
Use `ls -l /tmp`, `uname -a` or `rm /tmp/name` to invoke the ELF variants.
The 9P exFAT mount uses the POSIX clock for changes including ftruncate.
Dates earlier than 1980 are clamped to the earliest exFAT timestamp.
The RTC is read-only. Its raw value on the test tablet gives a date in 1974,
while the 9P mount reports the Unix epoch for new files in `/tmp`. Do not rely
on wall time or file timestamps for build ordering.
`sleep` and `timeout` use the shared scheduler's monotonic deadlines.
For example, `timeout .2 sleep 2` returns 124. ARM64 checks deadlines on
kernel entry and polls the counter when all tasks are blocked. A CPU loop
without system calls can delay a timeout indefinitely. The synchronous
console waits for the foreground job, including long sleeps.
`stty` only reports settings and `tail -f` is unavailable. Signal support covers default and ignored dispositions. Custom handlers are unavailable.
The console, GPI panel, storage and USB recovery remain in the boot image.
Run `python3 -B check_apps.py` with an empty /tmp to check the installed list
and exercise locale handling. It restores LANG to C.UTF-8.

The POSIX server provides System V message queues and semaphore sets.
Use `ipcs` to list them and `ipcrm` to remove them. System V shared
memory is unavailable. The test creates a private queue and semaphore set,
removes them by ID, and checks that repeated removal fails.

## Scanner and parser generators

The [lex](../../programs/src/generators/lex_main.rs) and
[yacc](../../programs/src/generators/yacc_main.rs) programs are separate
Rust executables. They produce C source. Run them in a writable directory,
for example with `sh -c cd /tmp && lex /tmp/scanner.l` and
`sh -c cd /tmp && yacc -dl /tmp/grammar.y`. The output files are
`lex.yy.c`, `y.tab.c` and `y.tab.h`. Compile generated code on a host with
a C99 compiler and POSIX regex support. Only compile trusted inputs, as
actions and user code are copied into the generated files.

* `lex` accepts `-n` and `-t`, named expressions, quoted text and C actions.
  The generated scanner buffers text to EOF and chooses the first longest
  match. Start conditions, trailing context and REJECT are unsupported.
* `yacc` accepts `-dltv`, `-b` and `-p`. It builds LALR tables, resolves
  precedence and supports final actions with integer semantic values.
  Line directives are always omitted. Mid-rule actions, typed unions and
  error recovery are unsupported.
* Each program reads one specification up to 32 KiB. Limits include 256
  scanner rules, 64 parser terminals including EOF, 128 productions and
  256 states. Generated parsers use a fixed stack of 512 entries.

Run `cargo test --manifest-path os/Cargo.toml -p dcpu32-programs --lib generators`
from the repository root with `cc` and `cksum` installed. This compiles and
executes the generated code. The USB test checks the same eight output sizes
and checksums against [the fixture manifest](../../tests/generators/cksum.txt).

## AWK

Run `sh -c echo 10 5 | awk '{print $1 + $2}'` for inline source with spaces,
or use `awk -F: -f /tmp/sum.awk /tmp/data` from the monitor. The
[Rust interpreter](../../programs/src/awk/mod.rs) uses the guest ERE engine
and libm. Its [POSIX adapter](../../programs/src/awk/main.rs) reads records
through the shared line reader and runs command input through the guest shell.
Only run trusted scripts. The [same test script](../../tests/awk.sh) exercises
the original One True Awk build on DCPU-32 and the Rust implementation on ARM64.

The tablet supports UTF-8 line input, BEGIN and END, patterns, scalar and array
assignments, loops, arithmetic, print, a subset of printf, file output, and
`getline var` from a file or command. It does not implement the entire AWK
language. User functions, range patterns, custom record separators, sub/gsub
and output pipes are unavailable. Source files are limited to 32 KiB apiece,
with 2048 tokens per program, 4096 fields per record and 2048 keys per array.

## Macro processing

The tablet builds [m4 in Rust](../../programs/src/m4/main.rs). The DCPU-32
build still uses OpenBSD m4. Both exercise [the same macro input](../../tests/m4.in).
Use `m4 -DVALUE=one /tmp/value` with a file containing `VALUE`. The tablet
reads named inputs under `/tmp` and `/data` through POSIX. Only process trusted
files because `syscmd` runs the guest shell with the caller's permissions.

This implementation operates on bytes. Each input and diversion is limited
to 64 KiB, with up to 64 nested calls. A 128 KiB expansion budget charges
64 bytes per invocation plus the replacement length. Arithmetic uses the
shell's 32-bit integer expressions. The `-s` option emits initial file
directives only. Tracing and regular expression extensions are unavailable.

## PM desktop settings

The console control panel requires a monitor with the PM desktop service.
Run `pmcpl list`, `pmcpl set double-click 379` and `pmcpl get double-click`.
The tablet serves PMWIN desktop records on `/dev/pmsend` through POSIX
and 9P. A setting is shared by clients and resets on reboot.

| Setting | Range | Default |
| --- | --- | --- |
| `swap` | 0 or 1 | 0 |
| `double-click` | 1–10000 ms | 500 |
| `blink` | 0–10000 ms | 500 |

These values are available to PM clients. The existing single-tap GPI
browser has no mouse or blinking text cursor and does not use them.
`pmcpl bell` reports that no speaker is available. The PMWIN control panel
window and the rest of the window service are pending.

## File Manager

The ARM64 console runs one action per invocation of `pmfile DIR`. The PMWIN
window is pending. With no action, it lists the directory in name order.
Directory names end in `/`. Select an entry by its name without the slash.

- `pmfile /tmp mkdir work` creates a folder. Use `pmfile /tmp open work`
  to list its contents and `pmfile /tmp/work up` to list its parent.
- `pmfile /data/bin open echo hello` launches a program and waits for its
  exit status. Use the actual directory `/data/bin` when browsing programs.
- `pmfile /tmp copy work backup --confirm` recursively copies the selected
  entry. `pmfile /tmp move backup saved --confirm` renames the copy.
  These actions can replace existing files. Relative targets resolve in DIR.
- `pmfile /tmp delete saved --confirm` removes a file, symbolic link or
  empty directory. It refuses to delete a nonempty directory.

## Program Starter and Print Queue

The tablet currently provides console interfaces for `pmexec` and `pmspool`.
Their PMWIN windows still require the desktop session service.

- `pmexec echo ready` starts a foreground program and returns its exit status.
  Use `pmexec -c printf '<%s>' 'a b'` in the monitor to parse a launcher line
  with the desktop quoting rules. Shell expansion requires an explicit shell.
- `pmspool /tmp/q submit /tmp/page.met` creates a private queue if needed,
  validates the file and publishes a copy. Relative inputs resolve inside
  the queue. The original remains in place.
- `pmspool /tmp/q list` shows pending, active and failed jobs.
  Use `cancel NAME` for pending or failed jobs and `retry NAME` for failed
  jobs. Use the basename shown by `list`.
- `pmspool /tmp/q print` runs the spooler once and waits for completion.
  Use `ls /tmp/q` to see the resulting print files.

## File printing

Place a completed IBM_Q_STD metafile in a queue directory under `/tmp` and
run `gpi-spooler --once /tmp/q`. For example, `page.met` produces the
IBM 4201 byte stream `page.prn` in the same directory. The tablet uses
the shared GPI rasterizer without a public font service or physical LPT port.
The queue requires hard links for publication. Copy results to persistent
storage before restarting. An existing output is never replaced. Failed
inputs remain under the reported `.printing-*` name (`.failed-*` with
`--desktop-once`). Without either flag the spooler polls continuously.

## Background tasks in the console

Use `pmshell run echo hello` to wait for a program and return its status.
`pmshell start sleep 60` prints the child PID and returns after spawning.
The PID confirms creation only. A later exec failure can still end the job.
`pmshell list` shows PID, state and command for live jobs adopted by PID 1
in the same session with the same effective user, including shell jobs.
Use `pmshell stop PID`, `pmshell resume PID` or `pmshell close PID` for one
listed process. Close sends SIGTERM and continues stopped jobs so they can
handle it. Programs can ignore SIGTERM. The console collects exited orphans
before the next external command. Graphical window activation and WM_CLOSE
still require a PMWIN desktop session.

## Profiling POSIX requests

Run `bpfprof echo hello` to see the child's output, elapsed and CPU
times in microseconds, and counts sorted by frequency. `bpfprof -- cat FILE`
also accepts a command with arguments. The profiler attaches the same eBPF
counter as on DCPU-32 in the child before exec. The POSIX service validates
and executes the program. The parent reads its map after waitpid and returns
the command's exit status. Counts include the launch and startup requests.
The ARM64 client sends inline IPC data without truncating pointers.

CPU sampling and attachment to existing processes (`--cpu` and `-p`)
require a separate sample stream and return status 2 on ARM64.

## Separate executables (126)

ar asa awk basename bc bpfprof cal cat chgrp chmod chown cksum cmp comm compress cp csplit ctags cut date dd df diff dirname du echo ed env expand expr false file find fold fuser gencat getconf gettext gpi-spooler grep head iconv id ipcrm ipcs join kill lex link ln locale localedef logger logname ls m4 make man mesg mkdir mkfifo more msgfmt mv newgrp ngettext nice nl nm nohup od paste patch pathchk pax pmcpl pmexec pmfile pmshell pmspool pr printf ps pwd readlink realpath renice rm rmdir sccs sed sh sleep sort split strings strip stty sync tabs tail tee test time timeout touch tput tr true tsort tty uname uncompress unexpand uniq unlink uudecode uuencode wc what who write xargs xgettext yacc zcat

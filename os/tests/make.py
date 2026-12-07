"""Check make recipes, dependencies, and timestamps through both guest boot profiles."""
from io import BytesIO
from pathlib import Path
from struct import pack
from subprocess import run
import sys
import tarfile
from tempfile import TemporaryDirectory

emulator, direct, ninep, make, shell, cat, touch, echo, cp, chmod, ar, printf, mkdir, sccs, cmp, pr, mkfifo = sys.argv[1:]
rules = b""".POSIX:
WORD = initial
LABEL = $(WORD)
all: /tmp/out /tmp/once
/tmp/out: /tmp/input
	@echo "$(LABEL):$?" > $@
/tmp/once:
	@echo first > $@
/tmp/dry:
	@echo dry > /tmp/dry
forced:
	+@echo forced > /tmp/forced
broken:
	@false
independent:
	@echo independent > /tmp/independent
recursive:
	@$(MAKE) -f /extra.mk inherited
cycle: other
other: cycle
"""
extra = b""".SILENT: extra
extra: ; echo accessory
inherited: ; @echo "$(WORD)"
"""
inference = b""".SUFFIXES:
.SUFFIXES: .one .two .out
.one.out:
	@echo preliminary > $@
.one.out:
	@echo "$* from $< affected by $?" > $@
.two.out:
	@echo wrong > $@
/tmp/tgt.out: /tmp/header
"""
outer = b"""/tmp/generated.mk:
	@echo 'GENERATED = generated' > $@
LIST = common.mk /tmp/generated.mk
include $(LIST)
-include /tmp/optional-missing
included:
	@echo "$(COMMON) $(NESTED) $(GENERATED)"
"""
common = b"""COMMON = common
include nested.mk
"""
script = b"""set -e
echo input > /tmp/input
/bin/touch -t 200001010000 /tmp/input
cd /
/bin/make WORD=command
/bin/cat /tmp/out /tmp/once
/bin/touch -t 200001010001 /tmp/out
/bin/make -q /tmp/out
/bin/make WORD=unexpected
/bin/cat /tmp/out
/bin/touch -t 200001010002 /tmp/input
if /bin/make -q /tmp/out; then exit 31; else test "$?" -eq 1; fi
WORD=environment /bin/make -e /tmp/out
/bin/cat /tmp/out
/bin/make -n /tmp/dry forced > /tmp/dry-log
test ! -f /tmp/dry
/bin/cat /tmp/dry-log
/bin/cat /tmp/forced
/bin/make -st /tmp/dry
test -f /tmp/dry
test ! -s /tmp/dry
if /bin/make -k broken independent 2>/tmp/ignored; then exit 32; else test "$?" -eq 2; fi
/bin/cat /tmp/independent
if /bin/make cycle 2>/tmp/ignored; then exit 33; else test "$?" -eq 2; fi
/bin/cat /tmp/ignored
/bin/make -f /Makefile -f /extra.mk extra
/bin/make 'WORD=two words' recursive
echo 'inline: ; @echo hash#value' | /bin/make -f - inline
/bin/make -n -f /rules/main.mk included > /tmp/include-preview
test -f /tmp/generated.mk
/bin/make -f /rules/main.mk included
if /bin/make -f /missing-include.mk 2>/tmp/ignored; then exit 34; else test "$?" -eq 2; fi
if /bin/make -f /include-cycle.mk 2>/tmp/ignored; then exit 35; else test "$?" -eq 2; fi
/bin/cat /tmp/ignored
: > /tmp/tgt.one
: > /tmp/tgt.two
: > /tmp/header
/bin/make -r -f /inference.mk /tmp/tgt.out
/bin/cat /tmp/tgt.out
echo '#!/bin/sh' > /tmp/tool.sh
if /bin/make -r -f /empty.mk /tmp/tool 2>/tmp/ignored; then exit 36; else test "$?" -eq 2; fi
/bin/make -s -f /empty.mk /tmp/tool
test -x /tmp/tool
echo make-ok
"""
expected = b"\n".join([
    b"$ . /checks",
    b"command:/tmp/input",
    b"first",
    b"command:/tmp/input",
    b"environment:/tmp/input",
    b"echo dry > /tmp/dry",
    b"echo forced > /tmp/forced",
    b"forced",
    b"independent",
    b"make: cycle: dependency cycle",
    b"accessory",
    b"two words",
    b"hash#value",
    b"common nested generated",
    b"make: /include-cycle.mk:1: include cycle",
    b"/tmp/tgt from /tmp/tgt.one affected by /tmp/header /tmp/tgt.one",
    b"make-ok",
    b"$ exit 0",
    b"console: stopped",
    b"",
])

archive_rules = b"""lib.a(a.o): a.o a.o
	@echo "$@|$%|$*|$^|$+|$(^D)|$(+F)"
	@$(AR) -rc "$@" "$%"
"""
archive_script = b"""set -e
cd /tmp
echo original > a.o
echo long > long-object-filename.o
/bin/touch -d 2000-01-01T00:00:00.500Z a.o long-object-filename.o
/bin/make -s -f /archive.mk ARFLAGS=-r 'lib.a(a.o)' 'lib.a(long-object-filename.o)'
/bin/ar t lib.a
/bin/make -q -f /archive.mk 'lib.a(a.o)' 'lib.a(long-object-filename.o)'
echo changed > a.o
/bin/touch -t 200101010000 a.o
if /bin/make -q -f /archive.mk 'lib.a(a.o)'; then exit 37; else test "$?" -eq 1; fi
/bin/make -st -f /archive.mk 'lib.a(a.o)'
/bin/make -q -f /archive.mk 'lib.a(a.o)'
/bin/ar -p lib.a a.o
test ! -f 'lib.a(a.o)'
echo archive-ok
"""
archive_expected = b"\n".join([
    b"$ . /archive-checks",
    b"lib.a|a.o|a|a.o|a.o a.o|.|a.o a.o",
    b"a.o",
    b"long-object-filename.o",
    b"original",
    b"archive-ok",
    b"$ exit 0",
    b"console: stopped",
    b"",
])

parallel_rules = b""".POSIX:
SUBMAKE = $(MAKE)
parallel: left right .WAIT barrier
left:
	@: > /tmp/left
	@while ! test -f /tmp/right; do :; done
	@: > /tmp/left-done
right:
	@test -z "$$DCPU32_MAKE_JOBSERVER"
	@: > /tmp/right
	@while ! test -f /tmp/left; do :; done
	@: > /tmp/right-done
barrier:
	@test -f /tmp/left-done && test -f /tmp/right-done
outer: nested gate
nested:
	@while ! test -f /tmp/gate; do :; done; test -n "$$DCPU32_MAKE_JOBSERVER"; $(SUBMAKE) -s -f /sub.mk sub EXPECTED="$$DCPU32_MAKE_JOBSERVER"
gate:
	@: > /tmp/gate
	@while ! test -f /tmp/sub-first; do :; done
	@: > /tmp/release
failure: sibling broken .WAIT skipped
sibling:
	@: > /tmp/sibling
	@while ! test -f /tmp/fail; do :; done
	@: > /tmp/drained
broken:
	@while ! test -f /tmp/sibling; do :; done
	@: > /tmp/fail; exit 1
skipped:
	@: > /tmp/skipped
independent:
	@: > /tmp/kept
"""
sub_rules = b""".POSIX:
sub: first second
first:
	+@test "$$DCPU32_MAKE_JOBSERVER" = "$(EXPECTED)"
	@: > /tmp/sub-first
	@while ! test -f /tmp/release; do :; done
second:
	@test -f /tmp/release
serial: serial-first serial-second
serial-first:
	@: > /tmp/serial-first
serial-second:
	@test -f /tmp/serial-first
	@test "$$MAKEFLAGS" = "-sj2"
"""
parallel_script = b"""set -e
if /bin/make -j0 -f /parallel.mk parallel 2>/dev/null; then exit 35; else test "$?" -eq 2; fi
/bin/make -j 2 -f /parallel.mk parallel
/bin/make -j2 -f /parallel.mk outer
/bin/make -sj2 -f /sub.mk -f /serial.mk serial
if /bin/make -kj2 -f /parallel.mk failure independent 2>/dev/null; then exit 36; else test "$?" -eq 2; fi
test -f /tmp/drained && test -f /tmp/kept && test ! -f /tmp/skipped
echo parallel-ok
"""
parallel_expected = b"$ . /parallel-checks\nparallel-ok\n$ exit 0\nconsole: stopped\n"

interrupt_rules = b""".POSIX:
all: /tmp/incomplete /tmp/precious /tmp/phony .WAIT skipped
.PRECIOUS: /tmp/precious
.PHONY: /tmp/phony force
/tmp/incomplete: force
	@echo partial > /tmp/incomplete; : > /tmp/incomplete-ready; while test -f /tmp/incomplete; do :; done
/tmp/precious:
	@: > /tmp/precious; while test -f /tmp/precious; do :; done
/tmp/phony:
	@: > /tmp/phony; while test -f /tmp/phony; do :; done
skipped:
	@: > /tmp/skipped
/tmp/dry-interrupt:
	+@: > /tmp/dry-interrupt; while test -f /tmp/dry-interrupt; do :; done
ignored:
	@: > /tmp/ignore-ready; while ! test -f /tmp/ignore-release; do :; done
"""
interrupt_script = b"""set -e
/bin/touch -t 200101010000 /tmp/incomplete
/bin/make -j3 -f /interrupt.mk all 2>/tmp/diagnostics &
runner=$!
while ! test -f /tmp/incomplete-ready || ! test -f /tmp/precious || ! test -f /tmp/phony; do :; done
kill -s TERM "$runner"
if wait "$runner"; then exit 38; else test "$?" -eq 2; fi
test ! -f /tmp/incomplete
test -f /tmp/precious
test -f /tmp/phony
test ! -f /tmp/skipped
/bin/cat /tmp/diagnostics
/bin/make -sn -f /interrupt.mk /tmp/dry-interrupt &
runner=$!
while ! test -f /tmp/dry-interrupt; do :; done
kill -s TERM "$runner"
if wait "$runner"; then exit 39; else test "$?" -eq 143; fi
test -f /tmp/dry-interrupt
/bin/make -sf /interrupt.mk -f /precious.mk /tmp/protected &
runner=$!
while ! test -f /tmp/protected; do :; done
kill -s TERM "$runner"
if wait "$runner"; then exit 40; else test "$?" -eq 143; fi
test -f /tmp/protected
(trap '' TERM; exec /bin/make -f /interrupt.mk ignored) &
runner=$!
while ! test -f /tmp/ignore-ready; do :; done
kill -s TERM "$runner"
: > /tmp/ignore-release
wait "$runner"
echo interrupt-ok
"""
interrupt_expected = b"\n".join([
    b"$ /bin/sh /interrupt-checks",
    b"make: /tmp/incomplete: removed incomplete target after interruption",
    b"interrupt-ok",
    b"$ exit 0",
    b"console: stopped",
    b"",
])

macro_rules = b""".POSIX:
FILE_SEED = before
FILE_SIMPLE ::= $(FILE_SEED):$$(literal)
FILE_SIMPLE += $(FILE_SEED)
FILE_TRIPLE :::= $(FILE_SEED):$$(literal)
FILE_TRIPLE += $(FILE_SEED)
FILE_SEED = after
top:
	@echo 'parent $(FIX)|$(PART)|$(DEFER)|$(SPACES)|$(FLAG)'
	@echo "env $$FIX|$$PART|$$DEFER|$$SPACES|$${FLAG-unset}"
	@echo 'file $(FILE_SIMPLE)|$(FILE_TRIPLE)|$(CHAIN0)'
	@$(MAKE) -s -f /macro.mk SEED=child child
child:
	@echo 'child $(FIX)|$(PART)|$(DEFER)|$(SPACES)|$(FLAG)'
"""
macro_rules += b"".join(f"CHAIN{i} = $(CHAIN{i + 1})\n".encode() for i in range(100)) + b"CHAIN100 = depth-ok\n"
macro_script = br"""set -e
MAKEFLAGS='FLAG=inherited' SEED=environment /bin/make -sf /macro.mk SEED=first 'FIX::=$(SEED):$$(literal)' 'PART:::=$(SEED):$$(literal)' 'DEFER=$(SEED)' 'SPACES=two words\here' SEED=parent top
/bin/make -sf /macro.mk -q 'CYCLE=$(CYCLE)' /macro.mk
echo macros-ok
"""
macro_expected = b"\n".join([
    b"$ . /macro-checks",
    br"parent first:$(literal)|first:$(literal)|parent|two words\here|inherited",
    br"env first:$(literal)|first:$(literal)|parent|two words\here|unset",
    b"file before:$(literal) before|before:$(literal) after|depth-ok",
    br"child first:$(literal)|first:$(literal)|child|two words\here|inherited",
    b"macros-ok",
    b"$ exit 0",
    b"console: stopped",
    b"",
])

shell_assignment_rules = br""".POSIX:
PRINT = /bin/printf
WORD = first
CAPTURE != $(PRINT) '\013 \n%s\n\n tail\n\n' '$(WORD)'; $(PRINT) 'stderr stays visible\n' >&2; exit 7
LARGE != $(PRINT) '%8193s\n' done
DEFERRED != $(PRINT) '%s\n' '$$(LATER)'
INCLUDE_PATH != $(PRINT) '%s\n' /capture-include.mk
HIDDEN != : > /tmp/override-side-effect; $(PRINT) ignored
include $(INCLUDE_PATH)
LATER = late
all:
	@echo '<$(CAPTURE)>|<$(LARGE)>|<$(DEFERRED)>|<$(INCLUDED)>|<$(HIDDEN)>'
	@test -f /tmp/override-side-effect
"""
silent_assignment_rules = b""".POSIX:
SILENT != : > /tmp/assignment-ready; while test -f /tmp/assignment-ready; do :; done
all:
	@echo unreachable
"""
shell_assignment_script = b"""set -e
/bin/make -sf /capture.mk HIDDEN=cli all
/bin/make -sf /silent-assignment.mk all &
runner=$!
while ! test -f /tmp/assignment-ready; do :; done
kill -s TERM "$runner"
if wait "$runner"; then exit 41; else test "$?" -eq 143; fi
echo shell-assignment-ok
"""
shell_assignment_expected = b"\n".join([
    b"$ /bin/sh /capture-checks",
    b"stderr stays visible",
    b"<first   tail >|<done>|<late>|<included>|<cli>",
    b"shell-assignment-ok",
    b"$ exit 0",
    b"console: stopped",
    b"",
])

directory_rules = b""".POSIX:
root: report
	@cd /tmp; "$(MAKE)" -sf /directory.mk report
report:
	@echo "$(CURDIR)|$${CURDIR-unset}|$$(pwd -P)"
identity:
	@echo '$(MAKE)'
"""
directory_script = b"""set -e
unset CURDIR MAKE
CURDIR=/wrong ./bin/make -sf /directory.mk root
CURDIR=/environment /bin/make -esf /directory.mk report
CURDIR=/wrong /bin/make -sf /directory.mk -f /directory-override.mk report
MAKEFLAGS='CURDIR=from-flags' ./bin/make -sf /directory.mk root
/bin/make -sf /directory.mk CURDIR=from-cli root
MAKE=from-env /bin/make -sf /directory.mk identity
echo directory-ok
"""
directory_expected = b"\n".join([
    b"$ /bin/sh /directory-checks",
    b"/|/|/",
    b"/tmp|/tmp|/tmp",
    b"/environment|/environment|/",
    b"from-file|from-file|/",
    b"from-flags|unset|/",
    b"from-flags|unset|/tmp",
    b"from-cli|from-cli|/",
    b"from-cli|from-cli|/tmp",
    b"from-env",
    b"directory-ok",
    b"$ exit 0",
    b"console: stopped",
    b"",
])

pattern_rules = b""".POSIX:
SELECTOR = SOURCES
$(SELECTOR) = src/a.c src/b.c notes.txt src/.c
CHOICE = PICK.c
PICK = SOURCES
DRIVER = MAKE
PATTERN = src/%.c
MODIFIER = $(PATTERN)=obj/%-%=x.o
ODD = preone-x% preone-xZ
INPUTS = src/a.c src/b.c
all: $(INPUTS:src/%.c=/tmp/%.o)
	@echo 'pattern $(${SELECTOR}:$(MODIFIER))'
	@echo 'name ${$(CHOICE:.c=)}'
	@echo 'suffix $(SOURCES:.c=.o) | $(LINES:.c=.o)'
	@echo 'literal $(ODD:pre%-x%=obj/%)'
	@echo 'delete $(SOURCES:src/%.c=) | <$(UNDEFINED:src/%.c=empty)>'
	@echo 'auto $(@:%=run/%) | $(^:.o=.ready)'
	@test -n "$$DCPU32_MAKE_JOBSERVER"; ${$(DRIVER)} -s -f /patterns.mk child
/tmp/a.o /tmp/b.o:
	@: > $@
child:
	@echo child-pattern
"""
pattern_script = b"""set -e
LINES='one.c
two.c' /bin/make -sj2 -f /patterns.mk all
echo patterns-ok
"""
pattern_expected = b"\n".join([
    b"$ /bin/sh /pattern-checks",
    b"pattern obj/a-%=x.o obj/b-%=x.o notes.txt obj/-%=x.o",
    b"name SOURCES",
    b"suffix src/a.o src/b.o notes.txt src/.o | one.o two.o",
    b"literal obj/one preone-xZ",
    b"delete notes.txt | <>",
    b"auto run/all | /tmp/a.ready /tmp/b.ready",
    b"child-pattern",
    b"patterns-ok",
    b"$ exit 0",
    b"console: stopped",
    b"",
])

special_rules = b""".POSIX:
.IGNORE:
.SILENT: unrelated
include /special-controls.mk
.PHONY: phony-missing
all: aggregate declared phony-missing continue
aggregate: missing
declared:
continue:
	false
	echo continued
.DEFAULT:
	echo "fallback <$<> <$@>"
"""
named_special_rules = b""".POSIX:
.IGNORE: relaxed
.SILENT: relaxed
relaxed:
	false
	echo relaxed
strict:
	@false
"""
special_script = b"""set -e
/bin/make -f /special.mk all
/bin/make -f /named-special.mk relaxed
if /bin/make -f /named-special.mk strict 2>/dev/null; then exit 42; else test "$?" -eq 2; fi
echo special-ok
"""
special_expected = b"\n".join([
    b"$ /bin/sh /special-checks",
    b"fallback <missing> <missing>",
    b"continued",
    b"relaxed",
    b"special-ok",
    b"$ exit 0",
    b"console: stopped",
    b"",
])

flags_rules = b""".POSIX:
.SILENT:
.SILENT: unrelated
root:
	@$(MAKE) -f /flags-child.mk child
macro-root:
	@$(MAKE) -f /flags-child.mk macro
effective:
	@echo "effective $$MAKEFLAGS"
sequence: broken independent
broken:
	@false
independent:
	@echo continued-after-failure
"""
flags_child = b""".POSIX:
child:
	@echo "child $$MAKEFLAGS"
macro:
	@echo 'macro $(-VALUE)'
"""
flags_script = b"""set -e
dump=$(/bin/make -spr -f /flags.mk root)
case "$dump" in *'child -rs') ;; *) exit 43 ;; esac
case "$dump" in *'child:'*) exit 44 ;; esac
case "$dump" in *'.SILENT:
.SILENT: unrelated'*) ;; *) exit 45 ;; esac
echo dump-local
MAKEFLAGS=ks /bin/make -Sf /flags.mk effective
if MAKEFLAGS=ks /bin/make -Sf /flags.mk sequence 2>/dev/null; then exit 46; else test "$?" -eq 2; fi
if MAKEFLAGS='-S -k' /bin/make -sf /flags.mk sequence 2>/dev/null; then exit 47; else test "$?" -eq 2; fi
/bin/make -sf /flags.mk -- '-VALUE=two words' macro-root
echo flags-ok
"""
flags_expected = b"\n".join([
    b"$ /bin/sh /flags-checks",
    b"dump-local",
    b"effective -Ss",
    b"continued-after-failure",
    b"macro two words",
    b"flags-ok",
    b"$ exit 0",
    b"console: stopped",
    b"",
])

timestamp_rules = b""".POSIX:
.PHONY: /tmp/force
all: /tmp/stable /tmp/rebuilt /tmp/side /tmp/virtual-parent /tmp/phony-parent
/tmp/stable: /tmp/unchanged
	@echo unexpected-stable
/tmp/rebuilt: /tmp/changed /tmp/unchanged
	@echo "rebuilt $?"
/tmp/unchanged: /tmp/trigger
	@echo checked-unchanged
/tmp/changed: /tmp/trigger
	@/bin/touch -t 200401010000 $@
/tmp/side: /tmp/producer
	@echo unexpected-side
/tmp/producer:
	@/bin/touch -t 200501010000 $@; /bin/touch -t 200601010000 /tmp/side
/tmp/virtual-parent: virtual
	@echo "missing $?"
/tmp/phony-parent: /tmp/force
	@echo "phony $?"
virtual:
"""
timestamp_script = b"""set -e
/bin/touch -t 200101010000 /tmp/unchanged /tmp/changed /tmp/force
/bin/touch -t 200201010000 /tmp/trigger
/bin/touch -t 200301010000 /tmp/stable /tmp/rebuilt /tmp/virtual-parent /tmp/phony-parent
if /bin/make -q -f /timestamps.mk /tmp/stable; then exit 48; else test "$?" -eq 1; fi
/bin/make -s -f /timestamps.mk all
/bin/make -q -f /timestamps.mk /tmp/side
echo timestamps-ok
"""
timestamp_expected = b"\n".join([
    b"$ /bin/sh /timestamp-checks",
    b"checked-unchanged",
    b"rebuilt /tmp/changed",
    b"missing virtual",
    b"phony /tmp/force",
    b"timestamps-ok",
    b"$ exit 0",
    b"console: stopped",
    b"",
])

line_rules = (
    b".POSIX:\n"
    b"WORDS = left\\\n"
    b"\t  right\n"
    b"TRAIL = keep" + b"  \n"
    b"COMMENT = b\\#c # discarded\n"
    b"all: inline tab generated show\n"
    b"inline: \\\n"
    b"\t/empty.mk ; @/bin/printf '%s\\n' 'inline\\\n"
    b"\t\tcontinued'\n"
    b"tab:\n"
    b"\t@/bin/printf '%s\\n' 'tab\\\n"
    b"\tsecond'\n"
    b"generated:\n"
    b"\t@$(RECIPE_TEXT)\n"
    b"show:\n"
    b"\t@/bin/printf '<%s>|<%s>|<%s>\\n' '$(WORDS)' '$(TRAIL)' '$(COMMENT)'\n"
)
line_script = br"""set -e
RECIPE_TEXT='/bin/printf "%s\n" "macro\
	line"' /bin/make -sf /line.mk all
echo line-syntax-ok
"""
line_expected = b"\n".join([
    b"$ /bin/sh /line-checks",
    b"inline\\",
    b"\tcontinued",
    b"tab\\",
    b"second",
    b"macroline",
    b"<left right>|<keep  >|<b#c >",
    b"line-syntax-ok",
    b"$ exit 0",
    b"console: stopped",
    b"",
])

goal_rules = b""".POSIX:
.SUFFIXES:
.SUFFIXES: .src .alt .dst
.src.dst:
	@echo "inferred $< -> $@"
.alt.dst:
	@echo unexpected-alternate
include /dot-goal.mk
z:
	@echo unexpected-default
"""
goal_script = b"""set -e
echo source > /tmp/goal.src
echo alternate > /tmp/goal.alt
/bin/make -sf /goal.mk -f /late-goal.mk
/bin/make -sf /goal.mk -f /late-goal.mk /tmp/goal.dst
/bin/make -sf /goal.mk -f /late-goal.mk .src.dst
/bin/make -sf /goal.mk -f /empty-suffix.mk /tmp/goal.dst
if /bin/make -sf /inference-only.mk 2>/dev/null; then exit 49; else test "$?" -eq 2; fi
echo default-goals-ok
"""
goal_expected = b"\n".join([
    b"$ /bin/sh /goal-checks",
    b"selected .stamp",
    b"inferred /tmp/goal.src -> /tmp/goal.dst",
    b"explicit .src.dst",
    b"default-goals-ok",
    b"$ exit 0",
    b"console: stopped",
    b"",
])

archive_inference_rules = b""".POSIX:
.SUFFIXES:
.SUFFIXES: .src .a
.src.a:
	@echo "$@|$%|$*|$<|$^|$?|$(^F)|$(?D)|$+"
	@/bin/cp "$<" "$%"
	@/bin/touch -t 200101010000 "$%"
	@/bin/ar -rc "$@" "$%"
lib.a(member.o): header header
"""
archive_inference_script = b"""set -e
cd /tmp
echo source > member.src
echo dependency > header
/bin/touch -t 200001010000 member.src
/bin/touch -t 200201010000 header
/bin/make -sf /archive-inference.mk 'lib.a(member.o)'
/bin/make -sf /archive-inference.mk 'lib.a(member.o)'
/bin/ar -p lib.a member.o
echo archive-inference-ok
"""
archive_inference_expected = b"\n".join([
    b"$ /bin/sh /archive-inference-checks",
    b"lib.a|member.o|member|member.src|member.src|member.src|member.src|.|header header member.src",
    b"lib.a|member.o|member|member.src|member.src|member.src|member.src|.|header header member.src",
    b"source",
    b"archive-inference-ok",
    b"$ exit 0",
    b"console: stopped",
    b"",
])

sccs_rules = b""".POSIX:
.SUFFIXES:
.SUFFIXES: .src .dst
.src.dst:
	@/bin/cp "$<" "$@"
.SCCS_GET:
	@if test -f "$@"; then /bin/chmod u+w "$@"; fi
	@/bin/cp "$(@D)/SCCS/s.$(@F)" "$@"
	@/bin/touch -t 200201010000 "$@"
	@/bin/chmod a-w "$@"
all: /tmp/stale writable group-write missing.dst
	@/bin/cat /tmp/stale writable group-write missing.dst
"""
sccs_script = b"""set -e
cd /tmp
/bin/mkdir SCCS
echo replacement > SCCS/s.stale
echo replacement > SCCS/s.writable
echo replacement > SCCS/s.group-write
echo restored > SCCS/s.missing.src
echo unused > SCCS/s.default.src
/bin/touch -t 200101010000 SCCS/s.stale SCCS/s.writable SCCS/s.group-write SCCS/s.missing.src
echo stale > stale
echo local > writable
echo shared > group-write
/bin/touch -t 200001010000 stale writable group-write
/bin/chmod 444 stale
/bin/chmod 646 writable
/bin/chmod 464 group-write
if /bin/make -qf /sccs.mk /tmp/stale; then exit 51; else test "$?" -eq 1; fi
test "$(/bin/cat stale)" = stale
/bin/make -sf /sccs.mk
/bin/make -qf /sccs.mk /tmp/stale writable group-write missing.dst
/bin/make -n default.src
/bin/make -n SCCSFLAGS=-d. SCCSGETFLAGS=-p default.src
test ! -f default.src
echo sccs-get-ok
"""
sccs_expected = b"\n".join([
    b"$ /bin/sh /sccs-checks",
    b"replacement",
    b"local",
    b"shared",
    b"restored",
    b'sccs  get -s "default.src"',
    b'sccs -d. get -p "default.src"',
    b"sccs-get-ok",
    b"$ exit 0",
    b"console: stopped",
    b"",
])

sccs_default_script = b"""set -e
cd /tmp
/bin/mkdir SCCS
/bin/cp /history-upper SCCS/s.Makefile
/bin/sccs get -sp -r1.1 SCCS/s.Makefile
/bin/sccs get -sp -r1.2 SCCS/s.Makefile
/bin/cp /keyword-history SCCS/s.keyword
/bin/sccs get -sp keyword
/bin/sccs get -skp keyword
/bin/make -s
/bin/cp /local-history-upper s.Makefile
/bin/make -s
/bin/cp /history-lower SCCS/s.makefile
/bin/make -s
/bin/cp /local-history-lower s.makefile
/bin/make -s
test ! -f makefile
test ! -f Makefile
echo damaged >> s.makefile
if /bin/make -s 2>/dev/null; then exit 51; else test "$?" -eq 2; fi
/bin/make -sf /empty.mk /empty.mk
echo 'all: ; @echo plain-upper' > Makefile
/bin/make -s
echo 'all: ; @echo plain-lower' > makefile
/bin/make -s
/bin/cp /history-upper SCCS/s.source
/bin/sccs get -s source
/bin/cat source
/bin/sccs get -s -r1.1 source
/bin/cat source
/bin/chmod u+w source
echo 'working edit' > source
if /bin/sccs get -s source 2>/dev/null; then exit 52; fi
/bin/cat source
/bin/cp /history-upper SCCS/s.from-history
/bin/make -sf /empty.mk from-history
/bin/cat from-history
echo sccs-default-ok
"""
sccs_default_expected = b"""$ /bin/sh /sccs-default-checks
all: ; @echo old-history
all: ; @echo history-upper
all: ; @echo 1.2
all: ; @echo %I%
history-upper
local-history-upper
history-lower
local-history-lower
plain-upper
plain-lower
all: ; @echo history-upper
all: ; @echo old-history
working edit
all: ; @echo history-upper
sccs-default-ok
$ exit 0
console: stopped
"""
def sccs_history(result):
    # Two revisions created with GNU CSSC admin, get -e and delta.
    # The first insertion ends inside the second revision's delete range.
    payload = (
        b"\x01s 00001/00001/00000\n\x01d D 1.2 26/01/01 00:00:00 test 2 1\n\x01c update\n\x01e\n"
        b"\x01s 00001/00000/00000\n\x01d D 1.1 26/01/01 00:00:00 test 1 0\n\x01c initial\n\x01e\n"
        b"\x01u\n\x01U\n\x01f e 0\n\x01t\n\x01T\n"
        b"\x01I 1\n\x01D 2\nall: ; @echo old-history\n\x01E 1\n\x01E 2\n"
        b"\x01I 2\nall: ; @echo " + result + b"\n\x01E 2\n"
    )
    return b"\x01h%05d\n" % (sum(payload) & 0xFFFF) + payload

sccs_keyword_fields_script = br"""set -e
cd /tmp
export TZ=UTC0
/bin/cp /s.keyword-fields s.fields
/bin/sccs get -sp s.fields > actual
{
    read first
    read second
    read third
} < actual
test "$first" = 's.fields|/tmp/s.fields|1|25/01/02|01/02/25|01:02:03|@(#)textfields1.2@(#)|%K%'
test "$second" = 'line 2'
case "$third" in
    '10/01/01|01/01/10|00:'[0-5][0-9]:[0-5][0-9]) ;;
    *) exit 70 ;;
esac
/bin/sccs get -smp -r1.1 -i1.2 s.fields > actual
{
    read -r first
    read -r second
} < actual
tab=$(/bin/printf '\t')
test "$first" = "1.2${tab}s.fields|/tmp/s.fields|1|25/01/02|01/02/25|01:02:03|@(#)textfields1.1@(#)|%K%"
test "$second" = "1.2${tab}line 2"
test "$(/bin/sccs get -skp -r1.1 s.fields)" = 'old %E% %C%'
test "$(/bin/sccs get -sp -r1.1 s.fields)" = 'old 24/12/31 1'
case "$(/bin/sccs prs -d:GB: s.fields)" in
    's.fields|/tmp/s.fields|1|25/01/02|01/02/25|01:02:03|@(#)textfields1.2@(#)|%K%'*) ;;
    *) exit 71 ;;
esac
echo '%F%|%P%|%C%' > created
/bin/sccs -p . create created >/dev/null
test "$(/bin/cat created)" = 's.created|/tmp/s.created|1'
/bin/sccs edit -s s.fields
echo local > fields
/bin/sccs unedit s.fields >/dev/null
read -r first < fields
test "$first" = 's.fields|/tmp/s.fields|1|25/01/02|01/02/25|01:02:03|@(#)textfields1.2@(#)|%K%'
/bin/sccs -p . clean
test ! -e fields
echo sccs-keyword-fields-ok
"""
sccs_keyword_fields_expected = b"""$ /bin/sh /sccs-keyword-fields-checks
sccs-keyword-fields-ok
$ exit 0
console: stopped
"""
sccs_keyword_fields_payload = sccs_history(b"field-keywords")[8:].replace(
    b"1.2 26/01/01 00:00:00", b"1.2 25/01/02 01:02:03"
).replace(
    b"1.1 26/01/01 00:00:00", b"1.1 24/12/31 21:22:23"
).replace(
    b"\x01f e 0\n", b"\x01f e 0\n\x01f t text\n"
).replace(
    b"all: ; @echo old-history", b"old %E% %C%"
).replace(
    b"all: ; @echo field-keywords", b"%F%|%P%|%C%|%E%|%G%|%U%|%A%|%K%\nline %C%\n%D%|%H%|%T%"
).replace(
    b"00001/00001/00000", b"00003/00001/00000", 1
)
sccs_keyword_fields_history = (
    b"\x01h%05d\n" % (sum(sccs_keyword_fields_payload) & 0xFFFF) + sccs_keyword_fields_payload
)

# GNU CSSC generated the branch, merge and exclusion. The last delta also
# has a stored ignore record, which GNU CSSC independently reads back.
sccs_selection_history = (
    b'\x01h30689\n'
    b'\x01s 00001/00000/00004\n'
    b'\x01d D 1.5 26/01/01 00:00:00 test 6 5\n'
    b'\x01g 3\n'
    b'\x01c ignore\n'
    b'\x01e\n'
    b'\x01s 00001/00000/00003\n'
    b'\x01d D 1.4 26/01/01 00:00:00 test 5 4\n'
    b'\x01x 2\n'
    b'\x01c exclude\n'
    b'\x01e\n'
    b'\x01s 00001/00000/00003\n'
    b'\x01d D 1.3 26/01/01 00:00:00 test 4 3\n'
    b'\x01i 2\n'
    b'\x01c include\n'
    b'\x01e\n'
    b'\x01s 00001/00000/00001\n'
    b'\x01d D 1.2 26/01/01 00:00:00 test 3 1\n'
    b'\x01c trunk\n'
    b'\x01e\n'
    b'\x01s 00001/00000/00001\n'
    b'\x01d D 1.1.1.1 26/01/01 00:00:00 test 2 1\n'
    b'\x01c branch\n'
    b'\x01e\n'
    b'\x01s 00001/00000/00000\n'
    b'\x01d D 1.1 26/01/01 00:00:00 test 1 0\n'
    b'\x01c initial\n'
    b'\x01e\n'
    b'\x01u\n'
    b'\x01U\n'
    b'\x01f b\n'
    b'\x01f e 0\n'
    b'\x01t\n'
    b'\x01T\n'
    b'\x01I 1\n'
    b'base\n'
    b'\x01E 1\n'
    b'\x01I 2\n'
    b'branch\n'
    b'\x01E 2\n'
    b'\x01I 3\n'
    b'trunk\n'
    b'\x01E 3\n'
    b'\x01I 4\n'
    b'included\n'
    b'\x01E 4\n'
    b'\x01I 5\n'
    b'excluded\n'
    b'\x01E 5\n'
    b'\x01I 6\n'
    b'ignored\n'
    b'\x01E 6\n'
)
sccs_bad_selection = sccs_selection_history.split(b"\n", 1)[1].replace(b"\x01g 3\n", b"\x01g 99\n")
sccs_bad_selection = b"\x01h%05d\n" % (sum(sccs_bad_selection) & 0xFFFF) + sccs_bad_selection
sccs_selection_script = b"""set -e
for revision in 1.1 1.1.1.1 1.2 1.3 1.4 1.5; do
    echo "$revision"
    /bin/sccs get -sp -r"$revision" /s.selection
done
echo include-list
/bin/sccs get -sp -r1.5 -i 1.1.1.1,1.2 /s.selection
echo include-range
/bin/sccs get -sp -r1.1 -i1.3-1.4 /s.selection
echo exclude-range
/bin/sccs get -sp -r1.5 -x1.3-1.4 /s.selection
echo cross-branch-range
/bin/sccs get -sp -r1.5 -x1.1-1.1.1.1 /s.selection
echo include-precedence
/bin/sccs get -sp -r1.5 -x 1.1.1.1 -i1.1.1.1 /s.selection
if /bin/sccs get -sp -x1.2-1.1.1.1 /s.selection 2>/dev/null; then exit 54; fi
if /bin/sccs get -sp -i1.2, /s.selection 2>/dev/null; then exit 55; fi
if /bin/sccs get -sp -i9.9 /s.selection 2>/dev/null; then exit 56; fi
if /bin/sccs get -sp /s.bad-selection 2>/dev/null; then exit 53; fi
echo sccs-selection-ok
"""
sccs_selection_expected = b"""$ /bin/sh /sccs-selection-checks
1.1
base
1.1.1.1
base
branch
1.2
base
trunk
1.3
base
branch
trunk
included
1.4
base
trunk
included
excluded
1.5
base
included
excluded
ignored
include-list
base
branch
trunk
included
excluded
ignored
include-range
base
included
excluded
exclude-range
base
ignored
cross-branch-range
included
excluded
ignored
include-precedence
base
branch
included
excluded
ignored
sccs-selection-ok
$ exit 0
console: stopped
"""

# GNU CSSC generated this encoded weave from binary_first and binary_second.
binary_first = b"\x00\x01\xff%I%\n" + bytes(range(1, 49)) + b"plain"
binary_second = b"\x01\x00\xfe%I%\r\n" + bytes(range(49, 0, -1)) + b"\x00"
binary_weave = (
    b'\x01s 00002/00002/00001\n'
    b'\x01d D 1.2 26/01/01 00:00:00 test 2 1\n'
    b'\x01c binary\n'
    b'\x01e\n'
    b'\x01s 00003/00000/00000\n'
    b'\x01d D 1.1 26/01/01 00:00:00 test 1 0\n'
    b'\x01c initial\n'
    b'\x01e\n'
    b'\x01u\n'
    b'\x01U\n'
    b'\x01f e 1\n'
    b'\x01t\n'
    b'\x01T\n'
    b'\x01I 1\n'
    b'\x01D 2\n'
    b'M  \'_)4DE"@$" P0%!@<("0H+# T.#Q 1$A,4%187&!D:&QP=\'A\\@(2(C)"4F\n'
    b"/)R@I*BLL+2XO,'!L86EN\n"
    b'\x01E 2\n'
    b'\x01I 2\n'
    b'M 0#^)4DE#0HQ,"\\N+2PK*BDH)R8E)",B(2 ?\'AT<&QH9&!<6%103$A$0#PX-\n'
    b'-# L*"0@\'!@4$ P(!    \n'
    b'\x01E 2\n'
    b' \n'
    b'\x01E 1\n'
)
binary_history = b"\x01h%05d\n" % (sum(binary_weave) & 0xFFFF) + binary_weave
binary_unterminated = binary_weave.replace(b"\n \n\x01E 1\n", b"\n\x01E 1\n")
binary_unterminated = b"\x01h%05d\n" % (sum(binary_unterminated) & 0xFFFF) + binary_unterminated
sccs_binary_script = b"""set -e
cd /tmp
/bin/sccs get -sp -r1.1 /s.binary > first
/bin/cmp first /binary-first
/bin/sccs get -sp /s.binary > second
/bin/cmp second /binary-second
/bin/cp /s.binary s.binary
/bin/sccs get -s s.binary
/bin/cmp binary /binary-second
if /bin/sccs get -sp /s.unterminated 2>/dev/null > bad; then exit 57; fi
test ! -s bad
echo sccs-binary-ok
"""
sccs_binary_expected = b"""$ /bin/sh /sccs-binary-checks
sccs-binary-ok
$ exit 0
console: stopped
"""

sccs_line_prefix_script = br"""set -e
cd /tmp
/bin/printf '%s\n' 'one %I%' 'keep %M%' > initial
/bin/sccs admin -fb -fmnamed -iinitial s.demo
/bin/sccs edit -s s.demo
/bin/printf '%s\n' 'changed %I%' 'keep %M%' > demo
/bin/sccs delta -sysecond s.demo
/bin/sccs get -smp s.demo > actual
/bin/printf '1.2\tchanged 1.2\n1.1\tkeep named\n' > expected
/bin/cmp actual expected
/bin/sccs get -snp s.demo > actual
/bin/printf 'named\tchanged 1.2\nnamed\tkeep named\n' > expected
/bin/cmp actual expected
/bin/sccs get -smn s.demo
/bin/printf 'named\t1.2\tchanged 1.2\nnamed\t1.1\tkeep named\n' > expected
/bin/cmp demo expected
/bin/sccs get -skmnp -r1.1 s.demo > actual
/bin/printf 'named\t1.1\tone %%I%%\nnamed\t1.1\tkeep %%M%%\n' > expected
/bin/cmp actual expected
/bin/sccs get -bes -r1.1 s.demo
/bin/printf '%s\n' 'branch %I%' 'keep %M%' > demo
/bin/sccs delta -sybranch s.demo
/bin/sccs get -smnp -r1.1.1.1 s.demo > actual
/bin/printf 'named\t1.1.1.1\tbranch 1.1.1.1\nnamed\t1.1\tkeep named\n' > expected
/bin/cmp actual expected
/bin/sccs get -smnp /s.binary > actual
/bin/cmp actual /expected-binary-prefixes
echo sccs-line-prefix-ok
"""
sccs_line_prefix_expected = b"""$ /bin/sh /sccs-line-prefix-checks
sccs-line-prefix-ok
$ exit 0
console: stopped
"""
binary_with_prefixes = b"binary\t1.2\t" + binary_second.replace(b"\n", b"\nbinary\t1.2\t")

sccs_batch_get_script = br"""set -e
cd /tmp
/bin/mkdir data data/s.directory
/bin/printf '%s\n' 'first %I%' 'old %M%' > initial
/bin/sccs admin -iinitial data/s.one
echo 'second %I%' > initial
/bin/sccs admin -iinitial data/s.two
echo ignored > data/noise
/bin/sccs get -p data > actual 2> reports
/bin/printf 'first 1.1\nold one\nsecond 1.1\n' > expected
/bin/cmp actual expected
/bin/printf '\ndata/s.one:\n1.1\n2 lines\n\ndata/s.two:\n1.1\n1 lines\n' > expected
/bin/cmp reports expected
/bin/printf '%s\n' data/s.two data/noise data/s.missing data/s.directory data/s.one |
    /bin/sccs -d /tmp get -sp - > actual 2> reports
/bin/printf 'second 1.1\nfirst 1.1\nold one\n' > expected
/bin/cmp actual expected
test ! -s reports
echo 'bad history' > s.bad
if /bin/sccs get -p data/s.one s.bad data/s.two > actual 2> reports; then exit 70; fi
/bin/printf 'first 1.1\nold one\nsecond 1.1\n' > expected
/bin/cmp actual expected
/bin/printf '\ndata/s.one:\n1.1\n2 lines\nsccs: s.bad: invalid SCCS v4 history\n\ndata/s.two:\n1.1\n1 lines\n' > expected
/bin/cmp reports expected
/bin/sccs get -eg data/s.one data/s.two > reports
/bin/printf '\ndata/s.one:\n1.1\nnew delta 1.2\n\ndata/s.two:\n1.1\nnew delta 1.2\n' > expected
/bin/cmp reports expected
test ! -e one
test ! -e two
test -s data/p.one
test -s data/p.two
/bin/sccs get -gp -r1.1 -i1.2 /s.val > actual 2> reports
/bin/printf 'Included:\n1.2\n1.1\n' > expected
/bin/cmp reports expected
test ! -s actual
/bin/sccs get -gp -r1.2 -x1.2 /s.val > actual 2> reports
/bin/printf 'Excluded:\n1.2\n1.2\n' > expected
/bin/cmp reports expected
test ! -s actual
echo sccs-batch-get-ok
"""
sccs_batch_get_expected = b"""$ /bin/sh /sccs-batch-get-checks
sccs-batch-get-ok
$ exit 0
console: stopped
"""

sccs_admin_script = b"""set -e
cd /tmp
/bin/mkdir SCCS
/bin/printf '%s\n' 'all: ; @echo generated-history' > source
/bin/printf '%s\n' 'first description line' 'second description line' > description
/bin/sccs admin -isource -r3 -tdescription -yinitial s.makefile
/bin/make -s
/bin/sccs get -sp -r3.1 s.makefile > retrieved
/bin/cmp source retrieved
/bin/cp s.makefile saved
if /bin/sccs admin -n s.makefile 2>/dev/null; then exit 58; fi
/bin/cmp saved s.makefile
/bin/sccs admin -n s.empty one
/bin/sccs get -sp s.empty > empty
test ! -s empty
/bin/sccs get -sp one > empty
test ! -s empty
/bin/sccs admin -i s.binary < /binary-second
/bin/sccs get -sp s.binary > binary
/bin/cmp binary /binary-second
/bin/sccs admin -bi s.forced < source
/bin/sccs get -sp s.forced > retrieved
/bin/cmp source retrieved
echo sccs-admin-ok
"""
sccs_admin_expected = b"""$ /bin/sh /sccs-admin-checks
generated-history
sccs-admin-ok
$ exit 0
console: stopped
"""

sccs_initial_sid_script = br"""set -e
cd /tmp
echo 'original %I%' > initial
/bin/sccs admin -iinitial -r03.002.0.0 s.demo
test "$(/bin/sccs prs -d:I: s.demo)" = 3.2
test "$(/bin/sccs get -sp -r3 s.demo)" = 'original 3.2'
/bin/sccs edit -s s.demo
read base next author date time < p.demo
test "$base/$next" = 3.2/3.3
echo 'updated %I%' > demo
/bin/sccs delta -syupdated s.demo
test "$(/bin/sccs get -sp s.demo)" = 'updated 3.3'
for sid in 3.0 3.2.1 3.2.0.1 3.2.0.0.0 10000.1; do
    if /bin/sccs admin -iinitial -r"$sid" s.rejected 2>/dev/null; then exit 70; fi
    test ! -e s.rejected
    test ! -e z.rejected
done
/bin/printf '%s\n' s.first note 's.second entry' | /bin/sccs admin -n -
test -f s.first
test -f 's.second entry'
test ! -e note
test ! -e z.first
test ! -e 'z.second entry'
/bin/printf '%s\n' s.listed | /bin/sccs admin -iinitial -r 4.5 -
test "$(/bin/sccs get -sp s.listed)" = 'original 4.5'
if /bin/printf '%s\n' s.ambiguous | /bin/sccs admin -i - 2>/dev/null; then exit 71; fi
test ! -e s.ambiguous
/bin/touch z.locked
if /bin/sccs admin -iinitial -r4.5 s.locked 2>/dev/null; then exit 72; fi
test -f z.locked
test ! -e s.locked
echo 'created %I%' > created
/bin/sccs -p . create -r7.4 created >/dev/null
test "$(/bin/cat created)" = 'created 7.4'
test "$(/bin/cat ,created)" = 'created %I%'
/bin/sccs admin -h s.demo s.first 's.second entry' s.listed s.created
echo sccs-initial-sid-ok
"""
sccs_initial_sid_expected = b"""$ /bin/sh /sccs-initial-sid-checks
sccs-initial-sid-ok
$ exit 0
console: stopped
"""

sccs_admin_metadata_script = br"""set -e
cd /tmp
echo '%M% %Q% %Y% %I%' > initial
echo 'original description' > description
/bin/sccs admin -iinitial -aother -tdescription s.demo
test "$(/bin/sccs prs -d:UN: s.demo)" = other
test "$(/bin/sccs prs -d:FD: s.demo)" = 'original description'
author=$(/bin/sccs prs -d:P: s.demo)
if /bin/sccs edit -s s.demo 2>/dev/null; then exit 70; fi
echo 'updated description' > description
/bin/sccs admin -e other -a "$author" -fmexample -fqtag -ftsource -tdescription s.demo
test "$(/bin/sccs prs -d:UN: s.demo)" = "$author"
test "$(/bin/sccs prs -d:FD: s.demo)" = 'updated description'
test "$(/bin/sccs get -sp s.demo)" = 'example tag source 1.1'
/bin/sccs edit -s s.demo
echo 'second %I%' > demo
/bin/sccs delta -sysecond s.demo
/bin/sccs admin -a "!$author" -fd1.1 -fl1,2,3 -t s.demo
test "$(/bin/sccs prs -d:FD: s.demo)" = none
test "$(/bin/sccs get -sp s.demo)" = 'example tag source 1.1'
test "$(/bin/sccs get -sp -r1.2 s.demo)" = 'second 1.2'
if /bin/sccs edit -s s.demo 2>/dev/null; then exit 71; fi
/bin/sccs admin -e "!$author" s.demo
if /bin/sccs edit -s s.demo 2>/dev/null; then exit 72; fi
/bin/sccs admin -dl1 -dl3 s.demo
test "$(/bin/sccs prs -d:LK: s.demo)" = 2
/bin/sccs edit -s s.demo
/bin/sccs unget -s s.demo
/bin/sccs admin -dd -dm -dq -dt -dla s.demo
test "$(/bin/sccs get -sp s.demo)" = 'second 1.2'
test "$(/bin/sccs get -sp -r1.1 s.demo)" = 'demo   1.1'
/bin/cp s.demo saved
/bin/printf '%s' broken > description
if /bin/sccs admin -a other -tdescription s.demo 2>/dev/null; then exit 73; fi
/bin/cmp saved s.demo
test ! -e z.demo
/bin/touch z.demo
if /bin/sccs admin -a other s.demo 2>/dev/null; then exit 74; fi
/bin/cmp saved s.demo
test -f z.demo
/bin/sccs admin -h s.demo
echo sccs-admin-metadata-ok
"""
sccs_admin_metadata_expected = b"""$ /bin/sh /sccs-admin-metadata-checks
sccs-admin-metadata-ok
$ exit 0
console: stopped
"""

sccs_identification_script = br"""set -e
cd /tmp
echo 'plain %K%' > initial
if /bin/sccs admin -iinitial -fi s.reject 2>/dev/null; then exit 70; fi
test ! -e s.reject
/bin/sccs admin -n -fi s.empty
/bin/sccs admin -iinitial s.demo
if /bin/sccs admin -fiinvalid s.demo 2>/dev/null; then exit 71; fi
/bin/sccs admin '-fibuild %I% tag ' s.demo
test "$(/bin/sccs prs -d:KV: s.demo)" = 'build %I% tag '
if /bin/sccs get -s s.demo 2>/dev/null; then exit 72; fi
test ! -e demo
if /bin/sccs get -sp s.demo > captured 2>/dev/null; then exit 73; fi
test ! -s captured
test "$(/bin/sccs get -skp s.demo)" = 'plain %K%'
/bin/sccs get -sg s.demo
/bin/sccs edit -s s.demo
/bin/cp s.demo saved
/bin/cp p.demo reservation
echo 'build %I% tag' > demo
if /bin/sccs delta -syreject s.demo 2>/dev/null; then exit 74; fi
/bin/cmp saved s.demo
/bin/cmp reservation p.demo
test "$(/bin/cat demo)" = 'build %I% tag'
test ! -e z.demo
echo 'label build %I% tag end' > demo
/bin/sccs delta -syaccept s.demo
test "$(/bin/sccs get -sp s.demo)" = 'label build 1.2 tag end'
test ! -e p.demo
/bin/sccs admin -di s.demo
test "$(/bin/sccs get -sp -r1.1 s.demo)" = 'plain %K%'
/bin/sccs admin -fi s.demo
/bin/sccs edit -s s.demo
echo 'module %M%' > demo
/bin/sccs delta -syany s.demo
test "$(/bin/sccs get -sp s.demo)" = 'module demo'
echo sccs-identification-ok
"""
sccs_identification_expected = b"""$ /bin/sh /sccs-identification-checks
sccs-identification-ok
$ exit 0
console: stopped
"""

sccs_null_deltas_script = br"""set -e
cd /tmp
echo 'initial %I%' > initial
/bin/sccs admin -fn -fj -fb -iinitial s.demo
test "$(/bin/sccs prs -d:ND: s.demo)" = yes
/bin/sccs get -esg -r3 s.demo
/bin/sccs get -es -r5 s.demo
echo 'fifth %I%' > demo
/bin/cp s.demo saved
/bin/cp p.demo reservations
if /bin/sccs delta -syunavailable -r5.1 s.demo 2>/dev/null; then exit 70; fi
/bin/cmp saved s.demo
/bin/cmp reservations p.demo
test "$(/bin/cat demo)" = 'fifth %I%'
test ! -e z.demo
echo 'third %I%' > demo
/bin/sccs delta -sythird -r3.1 s.demo
test "$(/bin/sccs get -sp -r2.1 s.demo)" = 'initial 2.1'
test "$(/bin/sccs prs -r2.1 -d:C: s.demo)" = 'AUTO NULL DELTA'
echo 'fifth %I%' > demo
/bin/sccs delta -syfifth -r5.1 s.demo
test "$(/bin/sccs get -sp -r3.1 s.demo)" = 'third 3.1'
test "$(/bin/sccs get -sp -r4.1 s.demo)" = 'initial 4.1'
test "$(/bin/sccs get -sp -r5.1 s.demo)" = 'fifth 5.1'
test ! -e p.demo
/bin/sccs get -bes -r2.1 s.demo
echo 'branch %I%' > demo
/bin/sccs delta -sybranch s.demo
test "$(/bin/sccs get -sp -r2.1.1.1 s.demo)" = 'branch 2.1.1.1'
/bin/sccs admin -dn s.demo
test "$(/bin/sccs prs -d:ND: s.demo)" = no
/bin/sccs get -es -r7 s.demo
echo 'seventh %I%' > demo
/bin/sccs delta -syseventh s.demo
test "$(/bin/sccs get -sp -r7.1 s.demo)" = 'seventh 7.1'
status=0
/bin/sccs val -s -r6.1 s.demo || status=$?
test "$status" = 4
/bin/sccs admin -h s.demo
echo sccs-null-deltas-ok
"""
sccs_null_deltas_expected = b"""$ /bin/sh /sccs-null-deltas-checks
sccs-null-deltas-ok
$ exit 0
console: stopped
"""

sccs_edit_script = b"""set -e
cd /tmp
/bin/mkdir SCCS
/bin/cp /keyword-history SCCS/s.keyword
/bin/sccs get -s keyword
/bin/sccs get -es keyword
test "$(/bin/cat keyword)" = 'all: ; @echo %I%'
read old next author stamp time < SCCS/p.keyword
test "$old" = 1.2
test "$next" = 1.3
test -n "$author"
test -n "$stamp"
test -n "$time"
test ! -e SCCS/z.keyword
echo 'working edit' > keyword
/bin/cp SCCS/p.keyword saved
if /bin/sccs get -es keyword 2>/dev/null; then exit 59; fi
/bin/cmp saved SCCS/p.keyword
test "$(/bin/cat keyword)" = 'working edit'
/bin/cp /s.selection s.branch
/bin/sccs get -es -r1.1 -i1.1.1.1 s.branch
read old next author stamp time include < p.branch
test "$old" = 1.1
test "$next" = 1.1.2.1
test "$include" = '-i1.1.1.1'
test ! -e z.branch
/bin/cp /keyword-history s.conflict
echo 'existing edit' > conflict
if /bin/sccs get -es s.conflict 2>/dev/null; then exit 60; fi
test ! -e p.conflict
test ! -e z.conflict
test "$(/bin/cat conflict)" = 'existing edit'
echo sccs-edit-ok
"""
sccs_edit_expected = b"""$ /bin/sh /sccs-edit-checks
sccs-edit-ok
$ exit 0
console: stopped
"""

sccs_delta_script = b"""set -e
cd /tmp
/bin/printf '%s\n' first keep remove last > initial
/bin/sccs admin -iinitial s.source
/bin/sccs get -es s.source
/bin/cp /binary-second source
if /bin/sccs delta -syinvalid s.source 2>/dev/null; then exit 61; fi
test -f p.source
/bin/cmp source /binary-second
/bin/sccs get -sp s.source > old
/bin/cmp initial old
/bin/printf '%s\n' first keep insert last > source
/bin/cp source trunk-expected
/bin/sccs delta -p -r1.2 -ytrunk s.source
test ! -e source
test ! -e p.source
test ! -e z.source
/bin/sccs get -es -r1.1 s.source
/bin/printf '%s\n' first branch keep remove last > source
/bin/sccs delta -nspybranch s.source
test -f source
test ! -e p.source
/bin/sccs get -sp -r1.1.1.1 s.source > branch
/bin/cmp source branch
/bin/sccs get -sp -r1.2 s.source > trunk
/bin/cmp trunk-expected trunk
/bin/sccs get -sp -r1.1 s.source > old
/bin/cmp initial old
/bin/sccs admin -bi/binary-first s.blob
/bin/sccs get -es s.blob
/bin/cp /binary-second blob
/bin/sccs delta -sybinary s.blob
/bin/sccs get -sp s.blob > binary
/bin/cmp binary /binary-second
/bin/sccs get -sp -r1.1 s.blob > binary
/bin/cmp binary /binary-first
/bin/cp /history-upper s.ignore
/bin/sccs get -es s.ignore
echo extra >> ignore
if /bin/sccs delta -sg9.1 -ybad s.ignore 2>/dev/null; then exit 67; fi
test -f p.ignore
/bin/sccs delta -sp -g 1.2 -yignore s.ignore
/bin/sccs get -sp -r1.2 s.ignore
/bin/sccs get -sp -r1.3 s.ignore
echo sccs-delta-ok
"""
sccs_delta_expected = b"""$ /bin/sh /sccs-delta-checks
1.2
3c3
< remove
---
> insert
1 inserted
1 deleted
3 unchanged
1a2
> branch
1a2
> extra
all: ; @echo history-upper
all: ; @echo old-history
extra
sccs-delta-ok
$ exit 0
console: stopped
"""

sccs_commands_script = br"""set -e
cd /tmp
echo initial >source
PROJECTDIR=/missing admin -isource s.history
test "$(PROJECTDIR=/missing /bin/get -sp s.history)" = initial
get -es s.history
case "$(sact s.history)" in '1.1 1.2 '*) ;; *) exit 70 ;; esac
echo changed >history
delta -syupdated s.history
test "$(prs -d ':I:' s.history)" = 1.2
test "$(sccs get -sp s.history)" = changed
get -es s.history
unget -s s.history
test ! -e p.history
rmdel -r1.2 s.history
val s.history
test "$(get -sp s.history)" = initial
echo sccs-commands-ok
"""
sccs_commands_expected = b"""$ /bin/sh /sccs-commands-checks
sccs-commands-ok
$ exit 0
console: stopped
"""

sccs_timezone_script = b"""set -e
cd /tmp
TZ=Asia/Kathmandu
export TZ
/bin/printf '%s\\n' '%D% %T%' > zone-initial
/bin/sccs admin -izone-initial s.zone
case "$(/bin/sccs prs -d ':I: :D: :T:' s.zone)" in '1.1 10/01/01 05:45:'*) ;; *) exit 68 ;; esac
case "$(/bin/sccs get -sp s.zone)" in '10/01/01 05:45:'*) ;; *) exit 69 ;; esac
/bin/sccs get -es s.zone
case "$(/bin/cat p.zone)" in '1.1 1.2 '*' 10/01/01 05:45:'*) ;; *) exit 70 ;; esac
echo changed >> zone
/bin/sccs delta -syupdated s.zone
case "$(/bin/sccs prs -d ':I: :D: :T:' s.zone)" in '1.2 10/01/01 05:45:'*) ;; *) exit 71 ;; esac
echo sccs-timezone-ok
"""
sccs_timezone_expected = b"""$ /bin/sh /sccs-timezone-checks
sccs-timezone-ok
$ exit 0
console: stopped
"""

sccs_unget_script = b"""set -e
cd /tmp
/bin/mkdir SCCS
/bin/cp /history-upper SCCS/s.file
/bin/sccs sact file > none
test ! -s none
/bin/sccs get -es file
echo 'unfinished change' > file
/bin/sccs sact file > active
/bin/cmp active SCCS/p.file
if /bin/sccs unget -sn -r1.2 file 2>/dev/null; then exit 62; fi
/bin/cmp active SCCS/p.file
/bin/sccs unget -nr1.3 file
test ! -e SCCS/p.file
test ! -e SCCS/z.file
test "$(/bin/cat file)" = 'unfinished change'
/bin/cp /history-upper SCCS/s.cancel
/bin/sccs get -es cancel
/bin/sccs unget -s cancel
test ! -e cancel
test ! -e SCCS/p.cancel
/bin/cp /history-upper SCCS/s.shared
/bin/sccs get -es shared
/bin/cp SCCS/p.shared shared-active
echo '1.2 1.4 other 26/01/01 00:00:00 -i1.1' >> SCCS/p.shared
/bin/sccs sact SCCS > directory-output
/bin/printf '\\nSCCS/s.shared:\\n' > directory-expected
/bin/cat shared-active >> directory-expected
/bin/printf '%s\\n' '1.2 1.4 other 26/01/01 00:00:00' >> directory-expected
/bin/cmp directory-output directory-expected
/bin/printf '%s\\n' not-a-history SCCS/s.shared | /bin/sccs unget -sn -
test -f shared
test ! -e SCCS/z.shared
test "$(/bin/cat SCCS/p.shared)" = '1.2 1.4 other 26/01/01 00:00:00 -i1.1'
if /bin/sccs unget -s -r1.4 shared 2>/dev/null; then exit 63; fi
test -f shared
echo sccs-unget-ok
"""
sccs_unget_expected = b"""$ /bin/sh /sccs-unget-checks
1.3
sccs-unget-ok
$ exit 0
console: stopped
"""

sccs_joint_script = b"""set -e
cd /tmp
/bin/mkdir SCCS first second third
/bin/cp /history-upper SCCS/s.shared
cd first
/bin/sccs get -es /tmp/SCCS/s.shared
echo first-edit > shared
/bin/cp /tmp/SCCS/p.shared /tmp/original-pending
cd /tmp/second
echo keep-me > shared
if /bin/sccs get -es -r1.1 /tmp/SCCS/s.shared 2>/dev/null; then exit 64; fi
/bin/cmp /tmp/original-pending /tmp/SCCS/p.shared
test "$(/bin/cat shared)" = keep-me
/bin/chmod a-w shared
if /bin/sccs get -es /tmp/SCCS/s.shared 2>/dev/null; then exit 65; fi
/bin/sccs get -es -r1.1 /tmp/SCCS/s.shared
echo second-edit > shared
if /bin/sccs delta -syambiguous /tmp/SCCS/s.shared 2>/dev/null; then exit 66; fi
/bin/sccs delta -sr1.1.1.1 -ybranch /tmp/SCCS/s.shared
test ! -e shared
/bin/cmp /tmp/original-pending /tmp/SCCS/p.shared
cd /tmp/first
test "$(/bin/cat shared)" = first-edit
/bin/sccs delta -sr1.3 -ytrunk /tmp/SCCS/s.shared
test ! -e /tmp/SCCS/p.shared
/bin/sccs get -sp -r1.3 /tmp/SCCS/s.shared
/bin/sccs get -sp -r1.1.1.1 /tmp/SCCS/s.shared

cd /tmp
echo initial > initial
/bin/sccs admin -fj -iinitial SCCS/s.joint
cd first
/bin/sccs get -es /tmp/SCCS/s.joint
cd /tmp/second
/bin/sccs get -es /tmp/SCCS/s.joint
cd /tmp/third
/bin/sccs get -es /tmp/SCCS/s.joint
/bin/sccs unget -r1.1.2.1 /tmp/SCCS/s.joint
test ! -e joint
cd /tmp/second
/bin/sccs unget -r1.1.1.1 /tmp/SCCS/s.joint
test ! -e joint
cd /tmp/first
/bin/sccs unget -r1.2 /tmp/SCCS/s.joint
test ! -e joint
test ! -e /tmp/SCCS/p.joint
test ! -e /tmp/SCCS/z.joint
echo sccs-joint-ok
"""
sccs_joint_expected = b"""$ /bin/sh /sccs-joint-checks
first-edit
second-edit
1.1.2.1
1.1.1.1
1.2
sccs-joint-ok
$ exit 0
console: stopped
"""

sccs_batch_delta_script = br"""set -e
cd /tmp
/bin/mkdir histories
echo 'original %I%' > initial
/bin/sccs admin -iinitial histories/s.one
/bin/sccs admin -iinitial histories/s.two
echo ignored > histories/noise
/bin/sccs get -es histories
echo 'first %I%' > one
echo 'second %I%' > two
/bin/sccs delta -syfolder histories
test "$(/bin/sccs get -sp histories/s.one)" = 'first 1.2'
test "$(/bin/sccs get -sp histories/s.two)" = 'second 1.2'
/bin/sccs get -es histories
echo 'another first %I%' > one
echo 'another second %I%' > two
if /bin/printf '%s\n' histories/s.one histories/s.two | /bin/sccs delta -s - 2>/dev/null; then exit 70; fi
test -s histories/p.one
test -s histories/p.two
/bin/printf '%s\n' histories/s.two histories/noise histories/s.missing histories/s.one |
    /bin/sccs delta -sylist -
test "$(/bin/sccs get -sp histories/s.one)" = 'another first 1.3'
test "$(/bin/sccs get -sp histories/s.two)" = 'another second 1.3'
test ! -e histories/p.one
test ! -e histories/p.two
PATH=/bin /bin/sccs admin -iinitial -fvcheck-mr -fttext -m 'INIT-1 INIT-2' s.issue
/bin/sccs admin -iinitial -fv -mINIT s.other
/bin/sccs get -es s.issue s.other
echo 'issue %I%' > issue
echo 'other %I%' > other
if /bin/printf '%s\n' s.issue | PATH=/bin /bin/sccs delta -sylist - 2>/dev/null; then exit 71; fi
if /bin/printf '%s\n' s.issue s.other | PATH=/bin /bin/sccs delta -sylist -mBAD - 2>/dev/null; then exit 72; fi
test -s p.issue
test -s p.other
test "$(/bin/sccs get -sp s.issue)" = 'original 1.1'
test "$(/bin/sccs get -sp s.other)" = 'original 1.1'
/bin/printf '%s\n' s.issue s.other | PATH=/bin /bin/sccs delta -sylist -m 'FIX-1 FIX-2' -
test "$(/bin/sccs get -sp s.issue)" = 'issue 1.2'
test "$(/bin/sccs get -sp s.other)" = 'other 1.2'
echo sccs-batch-delta-ok
"""
sccs_batch_delta_expected = b"""$ /bin/sh /sccs-batch-delta-checks
sccs-batch-delta-ok
$ exit 0
console: stopped
"""

sccs_delta_sid_script = br"""set -e
cd /tmp
echo 'initial %I%' > initial
/bin/sccs admin -iinitial -fb -fj s.demo
/bin/sccs get -es -r5 s.demo
echo 'fifth %I%' > demo
/bin/sccs delta -syrelease -r05 s.demo
test "$(/bin/sccs get -sp -r5.1 s.demo)" = 'fifth 5.1'
/bin/sccs get -es -r3 s.demo
echo 'branch %I%' > demo
/bin/sccs delta -syolder -r3 s.demo
test "$(/bin/sccs get -sp -r1.1.1.1 s.demo)" = 'branch 1.1.1.1'
/bin/sccs get -es -r1.1.1 s.demo
echo 'branch continued %I%' > demo
/bin/sccs delta -sybranch -r01.01.01 s.demo
test "$(/bin/sccs get -sp -r1.1.1.2 s.demo)" = 'branch continued 1.1.1.2'
/bin/sccs get -esg -r1.1 s.demo
/bin/sccs get -es -r1.1 s.demo
echo 'selected %I%' > demo
/bin/cp s.demo saved
/bin/cp p.demo reservations
if /bin/sccs delta -syambiguous -r1 s.demo 2>/dev/null; then exit 73; fi
/bin/cmp saved s.demo
/bin/cmp reservations p.demo
test "$(/bin/cat demo)" = 'selected %I%'
test ! -e z.demo
/bin/sccs delta -syexact -r01.01.02.01 s.demo
test "$(/bin/sccs get -sp -r1.1.2.1 s.demo)" = 'selected 1.1.2.1'
read base next author date time < p.demo
test "$base/$next" = 1.1/1.1.3.1
echo sccs-delta-sid-ok
"""
sccs_delta_sid_expected = b"""$ /bin/sh /sccs-delta-sid-checks
sccs-delta-sid-ok
$ exit 0
console: stopped
"""

sccs_interrupt_validator = b"""#!/bin/sh
case "$3" in
    OK) exit 0 ;;
    HOLD)
        echo "$$" > /tmp/sccs-validator-ready
        while ! test -f /tmp/sccs-validator-release; do :; done
        ;;
esac
"""
sccs_interrupt_script = br"""set -e
cd /tmp
echo 'original %I%' > initial
/bin/sccs admin -iinitial s.demo
/bin/sccs edit -s s.demo
echo 'interrupted %I%' > demo
/bin/cp s.demo saved
/bin/cp p.demo reservation
/bin/mkfifo note
(trap - INT; exec /bin/sccs delta -s s.demo < note 2> diagnostics) &
runner=$!
exec 3>note
while ! test -f z.demo; do :; done
/bin/printf '%s' unfinished >&3
kill -s INT "$runner"
if wait "$runner"; then exit 70; else test "$?" -eq 130; fi
exec 3>&-
test ! -e z.demo
/bin/cmp saved s.demo
/bin/cmp reservation p.demo
test "$(/bin/cat demo)" = 'interrupted %I%'
/bin/sccs delta -syretried s.demo
test "$(/bin/sccs get -sp s.demo)" = 'interrupted 1.2'

PATH=/bin /bin/sccs admin -iinitial -fvwait-mr -mOK s.issue
/bin/sccs edit -s s.issue
echo 'validated %I%' > issue
/bin/cp s.issue saved
/bin/cp p.issue reservation
(trap - INT; PATH=/bin exec /bin/sccs delta -syvalidator -mHOLD s.issue 2> diagnostics) &
runner=$!
while ! test -s sccs-validator-ready; do :; done
read validator < sccs-validator-ready
kill -s 0 "$validator"
kill -s INT "$runner"
if wait "$runner"; then exit 71; else test "$?" -eq 130; fi
test ! -e z.issue
if kill -s 0 "$validator" 2>/dev/null; then exit 72; fi
/bin/cmp saved s.issue
/bin/cmp reservation p.issue
test "$(/bin/cat issue)" = 'validated %I%'
PATH=/bin /bin/sccs delta -syretried -mOK s.issue
test "$(/bin/sccs get -sp s.issue)" = 'validated 1.2'
echo sccs-interrupt-ok
"""
sccs_interrupt_expected = b"""$ /bin/sh /sccs-interrupt-checks
sccs-interrupt-ok
$ exit 0
console: stopped
"""

sccs_mr_validator = b"""#!/bin/sh
test "$#" -eq 4 && test "$1" = issue && test "$2" = text || exit 81
case "$3,$4" in
    INIT-1,INIT-2|FIX-1,FIX-2) exit 0 ;;
    *) exit 82 ;;
esac
"""
sccs_mr_script = b"""set -e
cd /tmp
echo initial > initial
if /bin/sccs admin -iinitial -mINIT-1 s.no-policy 2>/dev/null; then exit 71; fi
test ! -e s.no-policy
if /bin/sccs admin -iinitial -fvcheck-mr -fttext -mBAD s.issue 2>/dev/null; then exit 72; fi
test ! -e s.issue
PATH=/bin /bin/sccs admin -iinitial -fvcheck-mr -fttext -m 'INIT-1 INIT-2' s.issue
/bin/sccs get -es s.issue
echo edited > issue
/bin/cp s.issue history-before
/bin/cp p.issue pending-before
if PATH=/bin /bin/sccs delta -syreject -mBAD s.issue 2>/dev/null; then exit 73; fi
/bin/cmp s.issue history-before
/bin/cmp p.issue pending-before
test "$(/bin/cat issue)" = edited
test ! -e z.issue
/bin/printf '%s\\n' 'FIX-1 FIX-2' | PATH=/bin /bin/sccs delta -sychecked s.issue
test ! -e p.issue
/bin/sccs get -sp s.issue
/bin/sccs admin -n -fv -m '' s.empty-mr
/bin/sccs get -sp s.empty-mr > empty-mr
test ! -s empty-mr
echo sccs-mr-ok
"""
sccs_mr_expected = b"""$ /bin/sh /sccs-mr-checks
edited
sccs-mr-ok
$ exit 0
console: stopped
"""

# Keep the malformed reference's checksum valid so validation must inspect the weave.
sccs_val_history = sccs_history(b"validated")
sccs_val_payload = sccs_val_history[8:].replace(b"\x01f e 0\n", b"\x01f e 0\n\x01f m fixture\n\x01f t text\n")
sccs_val_history = b"\x01h%05d\n" % (sum(sccs_val_payload) & 0xFFFF) + sccs_val_payload
sccs_val_bad_sum = b"\x01h00000\n" + sccs_val_payload
sccs_val_bad_weave = sccs_val_payload.replace(b"\x01I 2\n", b"\x01I 9\n")
sccs_val_bad_weave = b"\x01h%05d\n" % (sum(sccs_val_bad_weave) & 0xFFFF) + sccs_val_bad_weave
# GNU CSSC rmdel leaves the serial in the table with type R.
sccs_val_removed = (
    b"\x01s 00001/00001/00000\n\x01d R 1.2 26/01/01 00:01:00 test 2 1\n\x01c removed\n\x01e\n"
    b"\x01s 00001/00000/00000\n\x01d D 1.1 26/01/01 00:00:00 test 1 0\n\x01c initial\n\x01e\n"
    b"\x01u\n\x01U\n\x01f e 0\n\x01t\n\x01T\n\x01I 1\ninitial\n\x01E 1\n"
)
sccs_val_removed = b"\x01h%05d\n" % (sum(sccs_val_removed) & 0xFFFF) + sccs_val_removed
sccs_val_script = br"""set -e
cd /tmp
/bin/sccs val -r1.2 -m fixture -y text /s.val
/bin/sccs val -r1.5 /s.selection
/bin/sccs val /s.binary
/bin/sccs admin -h /s.val /s.selection /s.binary
status=0
/bin/sccs val -s -r1 /s.val || status=$?
test "$status" -eq 8
status=0
/bin/sccs val -s -r 1.2 /s.removed || status=$?
test "$status" -eq 4
status=0
/bin/sccs val -s -r 4.1 -y binary -m other /s.val /s.absent /s.bad-sum /s.bad-weave /s.plain || status=$?
test "$status" -eq 55
status=0
/bin/sccs val -s /s.unterminated || status=$?
test "$status" -eq 32
status=0
/bin/sccs val || status=$?
test "$status" -eq 128
status=0
/bin/sccs val -ss /s.val || status=$?
test "$status" -eq 64
status=0
/bin/printf '%s\n' '-r 1.1 /s.val' '-m other /s.val' '-s /s.absent' '/s.bad-sum' | /bin/sccs val - > val-report || status=$?
test "$status" -eq 49
/bin/cmp val-report /expected-val-report
if /bin/sccs admin -h /s.bad-sum 2>/dev/null; then exit 75; fi
if /bin/sccs admin -h /s.bad-weave 2>/dev/null; then exit 76; fi
/bin/cp /s.bad-sum s.repair
/bin/sccs admin -z s.repair
/bin/cmp s.repair /s.val
/bin/printf '%s\n' 's.repair' | /bin/sccs admin -h -
/bin/cp /s.bad-weave s.refuse
if /bin/sccs admin -z s.refuse 2>/dev/null; then exit 77; fi
/bin/cmp s.refuse /s.bad-weave
test ! -e z.refuse
echo sccs-val-ok
"""
sccs_val_report = b"-m other /s.val\n\n /s.val: module name mismatch\n/s.bad-sum\n\n /s.bad-sum: corrupted SCCS file\n"
sccs_val_expected = b"""$ /bin/sh /sccs-val-checks
sccs-val-ok
$ exit 0
console: stopped
"""

# GNU CSSC rmdel -r1.2 on sccs_history(b"discard").
sccs_rmdel_oracle = (
    b"\x01h10900\n"
    b"\x01s 00001/00001/00000\n\x01d R 1.2 26/01/01 00:00:00 test 2 1\n\x01c update\n\x01e\n"
    b"\x01s 00001/00000/00000\n\x01d D 1.1 26/01/01 00:00:00 test 1 0\n\x01c initial\n\x01e\n"
    b"\x01u\n\x01U\n\x01f e 0\n\x01t\n\x01T\n\x01I 1\nall: ; @echo old-history\n\x01E 1\n"
)
sccs_rmdel_script = br"""set -e
cd /tmp
echo initial > initial
/bin/sccs admin -fb -iinitial s.source
/bin/sccs get -es s.source
echo trunk > source
/bin/sccs delta -sytrunk s.source
/bin/sccs get -es -b -r1.1 s.source
echo branch > source
/bin/sccs delta -sybranch s.source
/bin/sccs get -sp -r1.1 s.source > before-base
/bin/sccs get -sp -r1.2 s.source > before-trunk
/bin/sccs get -es -r1.1.1.1 s.source
/bin/cp s.source history-before
/bin/cp p.source pending-before
if /bin/sccs rmdel -r 1.1.1.1 s.source 2>/dev/null; then exit 71; fi
if /bin/sccs rmdel -r1.1 s.source 2>/dev/null; then exit 72; fi
/bin/cmp s.source history-before
/bin/cmp p.source pending-before
/bin/sccs unget -s s.source
/bin/printf '%s\n' s.source | /bin/sccs rmdel -r1.1.1.1 -
/bin/sccs admin -h s.source
status=0
/bin/sccs val -s -r1.1.1.1 s.source || status=$?
test "$status" -eq 4
/bin/sccs get -sp -r1.1 s.source > after-base
/bin/sccs get -sp -r1.2 s.source > after-trunk
/bin/cmp before-base after-base
/bin/cmp before-trunk after-trunk
/bin/sccs get -es -b -r1.1 s.source
echo reused > source
/bin/sccs delta -syreused s.source
test "$(/bin/sccs get -sp -r1.1.1.1 s.source)" = reused
/bin/sccs admin -h s.source
/bin/cp /s.selection s.selection
if /bin/sccs rmdel -r1.1.1.1 s.selection 2>/dev/null; then exit 73; fi
/bin/cmp /s.selection s.selection
/bin/cp /s.binary s.binary
/bin/sccs rmdel -r1.2 s.binary
/bin/sccs get -sp s.binary > binary-after
/bin/cmp binary-after /binary-first
/bin/sccs rmdel -r1.1 s.binary
/bin/sccs admin -h s.binary
status=0
/bin/sccs val -s -r1.1 s.binary || status=$?
test "$status" -eq 4
test ! -e z.source
test ! -e z.binary
/bin/mkdir discard
/bin/cp /s.discard discard/s.discard
/bin/sccs rmdel -r1.2 discard
/bin/cmp discard/s.discard /expected-rmdel
echo sccs-rmdel-ok
"""
sccs_rmdel_expected = b"""$ /bin/sh /sccs-rmdel-checks
sccs-rmdel-ok
$ exit 0
console: stopped
"""

sccs_prs_payload = (
    sccs_val_payload.replace(b"D 1.1 26/01/01", b"D 1.1 25/12/31")
    .replace(b"\x01c update\n", b"\x01m FIX-7\n\x01c update\n\x01c details\n")
    .replace(b"\x01u\n\x01U", b"\x01u\ntest\n\x01U")
    .replace(b"\x01t\n\x01T", b"\x01t\na report fixture\n\x01T")
)
sccs_prs_history = b"\x01h%05d\n" % (sum(sccs_prs_payload) & 0xFFFF) + sccs_prs_payload
sccs_prs_script = br"""set -e
cd /tmp
/bin/sccs prs /s.prs
/bin/sccs prs -d ':F:|:PN:|:M:|:Y:|:I:|:R:. :L: :B: :S:|:DS:|:DP:|:unknown:' /s.prs
/bin/sccs prs -r1.1 -d ':I:\t:Dy:/:Dm:/:Dd: :Th:::Tm:::Ts:\n' /s.prs
/bin/sccs prs -r1.2 -d ':UN::FD::FL::MR::C:' /s.prs
/bin/sccs prs -r1.2 -d ':GB:' /s.prs
/bin/sccs prs -r1.2 -d ':BD:' /s.prs > body
/bin/cmp body /expected-prs-weave
/bin/sccs prs -r1.1 -d ':GB:' /s.binary > body
/bin/cmp body /expected-prs-binary
/bin/sccs prs -e -c2512 -d ':I:' /s.prs
/bin/sccs prs -l -c251231000000 -d ':I:' /s.prs
/bin/sccs prs -r1.1.1.1 -d ':B:|:S:' /s.selection
/bin/sccs prs -e -r1.1.1.1 -d ':I:' /s.selection
/bin/sccs prs -l -r1.1.1.1 -d ':I:' /s.selection
/bin/sccs prs -a -r1.2 -d ':DT:|:I:|:GB:' /s.removed
/bin/sccs prs -e -r1.5 -d ':I:|:DI:' /s.selection
/bin/cp /s.selection s.prs-merge
/bin/sccs rmdel -r1.5 s.prs-merge
/bin/sccs prs -a -r1.5 -d ':GB:' s.prs-merge
if /bin/sccs prs -r1.2 -d ':I:' /s.removed 2>/dev/null; then exit 71; fi
if /bin/sccs prs -l -c250229 -d ':I:' /s.prs 2>/dev/null; then exit 72; fi
/bin/printf '%s\n' /s.prs | /bin/sccs prs -r -d ':I:' -
echo sccs-prs-ok
"""
sccs_prs_expected = b"""$ /bin/sh /sccs-prs-checks
/s.prs:

D 1.2 26/01/01 00:00:00 test 2 1\t00001/00001/00000
MRs:
FIX-7
COMMENTS:
update
details

D 1.1 25/12/31 00:00:00 test 1 0\t00001/00000/00000
MRs:
COMMENTS:
initial

s.prs|/s.prs|fixture|text|1.2|1. 2  |2|1|:unknown:
1.1\t25/12/31 00:00:00
test
a report fixture
module\tfixture
type\ttext
FIX-7
update
details

all: ; @echo validated

1.1
1.2
1.1
1|1
1.1.1.1
1.1
1.5
1.4
1.3
1.2
1.1.1.1
R|1.2|initial

1.5|//3
1.4|/2/
1.3|2//
1.2|//
1.1.1.1|//
1.1|//
base
included
excluded

1.2
sccs-prs-ok
$ exit 0
console: stopped
"""

sccs_layout_script = br"""set -e
cd /tmp
/bin/mkdir -p repo/src/history repo/src/SCCS elsewhere/src/SCCS
echo initial > initial
echo project-default > other
/bin/sccs -d repo -p history admin -iinitial src/widget
/bin/sccs -d repo admin -iother src/widget
/bin/sccs -d elsewhere admin -iother src/widget
test -e repo/src/history/s.widget
test -e repo/src/SCCS/s.widget
PROJECTDIR=/tmp/elsewhere /bin/sccs -d /tmp/repo -p history get -sp src/widget
PROJECTDIR=/tmp/repo /bin/sccs get -sp src/widget
PROJECTDIR=repo /bin/sccs get -sp src/widget
PROJECTDIR=builder /bin/sccs get -sp widget
/bin/sccs -d repo -p history get -sp src/history/s.widget
/bin/sccs -d elsewhere get -sp /tmp/repo/src/history/s.widget
/bin/sccs -rp/tmp/repo/src/history/s. get -sp widget
/bin/sccs -d repo -p history edit -s src/widget
test -f widget
test -f repo/src/history/p.widget
/bin/sccs -d repo -p history sact src/widget > pending
test -s pending
echo updated > widget
/bin/sccs -d repo -p history delta -syupdated src/widget
test ! -e repo/src/history/p.widget
/bin/sccs -d repo -p history print -d ':I: :C:' src/widget
/bin/sccs -d repo prs -d ':I:' src/history
/bin/sccs -d repo -p history edit -s src/widget
/bin/printf '%s\n' src/history/s.widget | /bin/sccs -d repo unget -s -
test ! -e widget
test ! -e repo/src/history/p.widget
/bin/printf '%s\n' '-r1.2 src/widget' | /bin/sccs -d repo -p history val -
echo '@(#)widget-build' > image
/bin/sccs -d elsewhere what -s image
echo sccs-layout-ok
"""
sccs_layout_expected = b"""$ /bin/sh /sccs-layout-checks
initial
project-default
project-default
project-default
initial
initial
initial
1.2 updated

1.2
image:
\twidget-build
sccs-layout-ok
$ exit 0
console: stopped
"""

sccs_status_script = br"""set -e
cd /tmp
/bin/mkdir -p repo/src/history SCCS
/bin/sccs -d repo -p history admin -n src/branch src/trunk src/idle
echo '1.1 1.1.1.1 alice 10/01/01 00:00:00' > repo/src/history/p.branch
/bin/printf '%s\n' '1.1 1.2 alice 10/01/01 00:00:00' '1.1 1.1.2.1 bob 10/01/01 00:00:00' > repo/src/history/p.trunk
echo '1.1 1.2 alice 10/01/01 00:00:00' > repo/src/history/p.orphan
/bin/sccs -d repo -p history info src
/bin/sccs -d repo -p history info -b -u alice src
/bin/sccs -d repo -p history info -b -ubob src
/bin/sccs -d repo -p history tell src
/bin/sccs -d repo -p history tell -u bob src
status=0
/bin/sccs -d repo -p history check -u alice src || status=$?
test "$status" -eq 1
/bin/sccs -d repo -p history check -u absent src > empty-output
test ! -s empty-output
/bin/sccs -p /tmp/repo/src/history tell -b
/bin/sccs -d repo -p history tell -U src > foreign-only
test ! -s foreign-only
/bin/sccs admin -n current
/bin/sccs edit -s current
/bin/sccs tell -U
/bin/sccs unget -s current
/bin/sccs check -U > empty-output
test ! -s empty-output
echo broken > repo/src/history/p.idle
status=0
/bin/sccs -d repo -p history info -u absent src > bad-output 2>/dev/null || status=$?
test "$status" -eq 1
test ! -s bad-output
echo sccs-status-ok
"""
sccs_status_expected = b"""$ /bin/sh /sccs-status-checks
      branch: being edited: 1.1 1.1.1.1 alice 10/01/01 00:00:00
       trunk: being edited: 1.1 1.2 alice 10/01/01 00:00:00
       trunk: being edited: 1.1 1.1.2.1 bob 10/01/01 00:00:00
       trunk: being edited: 1.1 1.2 alice 10/01/01 00:00:00
Nothing being edited (on trunk) by bob
branch
trunk
trunk
      branch: being edited: 1.1 1.1.1.1 alice 10/01/01 00:00:00
       trunk: being edited: 1.1 1.2 alice 10/01/01 00:00:00
trunk
current
sccs-status-ok
$ exit 0
console: stopped
"""

sccs_unedit_script = br"""set -e
cd /tmp
/bin/mkdir -p repo/src/history elsewhere
echo 'initial %I%' > initial
/bin/sccs -d repo -p history admin -fb -iinitial src/doc
/bin/sccs -d repo -p history edit -s src/doc
echo 'latest %I%' > doc
/bin/sccs -d repo -p history delta -sysecond src/doc
/bin/sccs -d repo -p history edit -s -r1.1 src/doc
set -- $(/bin/sccs -d repo -p history sact src/doc)
echo "1.2 1.3 $3 10/01/01 00:00:00" >> repo/src/history/p.doc
echo '1.2 1.4 foreign 10/01/01 00:00:00' > foreign
/bin/cat foreign >> repo/src/history/p.doc
echo local-change > doc
/bin/sccs -d repo -p history unedit src/doc
test "$(/bin/cat doc)" = 'latest 1.2'
/bin/cmp foreign repo/src/history/p.doc
/bin/sccs -d repo -p history get -s src/doc
if /bin/sccs -d repo -p history unedit src/doc 2>/dev/null; then exit 71; fi
/bin/cmp foreign repo/src/history/p.doc
test "$(/bin/cat doc)" = 'latest 1.2'
/bin/sccs -d repo -p history admin -n src/empty
/bin/sccs -d repo -p history edit -s src/empty
cd elsewhere
/bin/sccs unedit /tmp/repo/src/history/s.empty
test -f empty
test ! -s empty
test ! -e /tmp/repo/src/history/p.empty
cd /tmp
/bin/sccs -d repo -p history admin -iinitial src/rollback
/bin/sccs -d repo -p history edit -s src/rollback
/bin/cp repo/src/history/p.rollback rollback-reservation
cd /
if error=$(/bin/sccs -d /tmp/repo -p history unedit src/rollback 2>&1); then exit 72; fi
test "$error" = 'sccs: src/rollback: cannot create working file'
/bin/cmp /rollback /expected-unedit-rollback
/bin/cmp /tmp/rollback-reservation /tmp/repo/src/history/p.rollback
test ! -e /tmp/repo/src/history/z.rollback
cd /tmp
/bin/sccs -d repo -p history admin -iinitial src/corrupt
/bin/sccs -d repo -p history edit -s src/corrupt
echo local-change > corrupt
/bin/cp repo/src/history/p.corrupt corrupt-reservation
/bin/chmod u+w repo/src/history/s.corrupt
/bin/cp /s.bad-sum repo/src/history/s.corrupt
if /bin/sccs -d repo -p history unedit src/corrupt 2>/dev/null; then exit 73; fi
/bin/cmp corrupt-reservation repo/src/history/p.corrupt
test "$(/bin/cat corrupt)" = local-change
echo sccs-unedit-ok
"""
sccs_unedit_expected = b"""$ /bin/sh /sccs-unedit-checks
1.2
1.1
sccs-unedit-ok
$ exit 0
console: stopped
"""

sccs_clean_script = br"""set -e
cd /tmp
/bin/mkdir -p repo/src/history
echo 'original %I%' > initial
/bin/sccs -d repo -p history admin -iinitial src/doc
/bin/sccs -d repo -p history edit -s src/doc
echo 'latest %I%' > doc
/bin/sccs -d repo -p history delta -syupdated src/doc
/bin/sccs -d repo -p history get -sr1.1 src/doc
/bin/sccs -d repo -p history admin -iinitial src/trunk
/bin/sccs -d repo -p history edit -s src/trunk
/bin/sccs -d repo -p history admin -fb -iinitial src/branch
/bin/sccs -d repo -p history edit -bs src/branch
/bin/sccs -d repo -p history admin -iinitial src/changed
echo 'local edits' > changed
/bin/chmod a-w changed
/bin/cp /s.binary repo/src/history/s.zbinary
/bin/sccs -d repo -p history get -s src/zbinary
/bin/cp /s.bad-sum repo/src/history/s.corrupt
echo 'local data' > corrupt
status=0
error=$(/bin/sccs -d repo -p history clean src 2>&1) || status=$?
test "$status" -eq 1
test "$error" = 'sccs: repo/src/history/s.corrupt: SCCS history checksum mismatch'
test ! -e doc
test ! -e zbinary
test -e trunk
test -e branch
test "$(/bin/cat corrupt)" = 'local data'
test "$(/bin/cat changed)" = 'local edits'
test "$(/bin/cat initial)" = 'original %I%'
test -f repo/src/history/p.branch
test -f repo/src/history/p.trunk
/bin/mkdir special
/bin/sccs -d repo -p history admin -n src/special
status=0
/bin/sccs -d repo -p history clean -b src 2>/dev/null || status=$?
test "$status" -eq 1
test ! -e branch
test -d special
test -e trunk
test -f repo/src/history/p.branch
test -f repo/src/history/p.trunk
test ! -e repo/src/history/z.corrupt
/bin/sccs -d repo -p history get -s src/doc
test "$(/bin/cat doc)" = 'latest 1.2'
echo sccs-clean-ok
"""
sccs_clean_expected = b"""$ /bin/sh /sccs-clean-checks
sccs-clean-ok
$ exit 0
console: stopped
"""

sccs_diffs_script = br"""set -e
cd /tmp
/bin/cp /s.prs s.doc
echo 'all: ; @echo changed' > doc
/bin/sccs diffs s.doc
/bin/sccs diffs -c '25/12/31 00:00:00' s.doc
/bin/sccs diffs -e -r1.1 s.doc
context=$(/bin/sccs diffs -C s.doc)
case "$context" in *'*** s.doc'*'--- doc'*'! all: ; @echo validated'*) ;; *) exit 70 ;; esac
context=$(TZ=UTC0 LC_TIME=ru_RU.UTF-8 /bin/sccs diffs -C s.doc)
case "$context" in *'*** s.doc 01.01.2010, 00:00:00'*'--- doc 01.01.2010, 00:00:00'*) ;; *) exit 76 ;; esac
unified=$(/bin/sccs diffs -U0 s.doc)
case "$unified" in *'@@ -1 +1 @@'*'-all: ; @echo validated'*'+all: ; @echo changed'*) ;; *) exit 71 ;; esac
pages=$(/bin/sccs diffs -l s.doc)
case "$pages" in *'Page 1'*'1c1'*'> all: ; @echo changed'*) ;; *) exit 72 ;; esac
/bin/printf 'all:\342\200\203; @echo validated\343\200\200\n' > doc
localized=$(LC_ALL=C.UTF-8 /bin/sccs diffs -bs s.doc)
case "$localized" in *'Files s.doc and doc are identical') ;; *) exit 75 ;; esac
echo 'all:  ; @echo validated  ' > doc
/bin/sccs diffs -bsh s.doc
/bin/cp /keyword-history s.keyword
echo 'all: ; @echo %I%' > keyword
/bin/sccs diffs -s s.keyword
/bin/cp /s.selection s.selection
echo base > selection
echo branch >> selection
/bin/sccs diffs -s -tr1.1 s.selection
/bin/sccs diffs -s -r1.1 -i1.1.1.1 s.selection
echo base > selection
/bin/sccs diffs -s -r1.1.1.1 -x1.1.1.1 s.selection
/bin/cp /s.binary s.binary
/bin/cp /binary-first binary
/bin/sccs diffs s.binary
test "$(/bin/cat doc)" = 'all:  ; @echo validated  '
test ! -e p.doc
test ! -e z.doc
if /bin/sccs diffs -r9.9 s.doc 2>/dev/null; then exit 73; fi
if /bin/sccs diffs -c250229 s.doc 2>/dev/null; then exit 74; fi
echo sccs-diffs-ok
"""
sccs_diffs_expected = b"""$ /bin/sh /sccs-diffs-checks

------- doc -------
1c1
< all: ; @echo validated
---
> all: ; @echo changed

------- doc -------
1c1
< all: ; @echo old-history
---
> all: ; @echo changed

------- doc -------
1c
all: ; @echo changed
.

------- doc -------
Files s.doc and doc are identical

------- keyword -------
Files s.keyword and keyword are identical

------- selection -------
Files s.selection and selection are identical

------- selection -------
Files s.selection and selection are identical

------- selection -------
Files s.selection and selection are identical

------- binary -------
Binary files s.binary and binary differ
sccs-diffs-ok
$ exit 0
console: stopped
"""

sccs_create_script = br"""set -e
cd /tmp
/bin/mkdir -p SCCS repo/src/history src
echo 'source %I%' > source
/bin/sccs create -r3 -yinitial source
test "$(/bin/cat source)" = 'source 3.1'
test "$(/bin/cat ,source)" = 'source %I%'
test "$(/bin/sccs prs -d ':I: :C:' source)" = '3.1 initial'
/bin/sccs get -s source
test ! -e SCCS/p.source
test ! -e SCCS/z.source
echo local-data > taken
/bin/sccs admin -n -yoriginal taken
if /bin/sccs create -yreplace taken 2>/dev/null; then exit 70; fi
test "$(/bin/cat taken)" = local-data
test "$(/bin/sccs prs -d ':C:' taken)" = original
test ! -e ,taken
test ! -e SCCS/z.taken
echo working-data > blocked
echo backup-data > ,blocked
if /bin/sccs create blocked 2>/dev/null; then exit 71; fi
test "$(/bin/cat blocked)" = working-data
test "$(/bin/cat ,blocked)" = backup-data
test ! -e SCCS/s.blocked
test ! -e SCCS/z.blocked
echo 'widget %I%' > src/widget
/bin/sccs -d repo -p history create -ywidget src/widget
test "$(/bin/cat widget)" = 'widget 1.1'
test ! -e src/widget
test "$(/bin/cat src/,widget)" = 'widget %I%'
test "$(/bin/sccs -d repo -p history get -sp src/widget)" = 'widget 1.1'
if /bin/sccs create nonexistent 2>/dev/null; then exit 72; fi
test ! -e SCCS/s.nonexistent
/bin/sccs clean
/bin/sccs -d repo -p history clean src
echo rollback-data > src/readonly
cd /
if error=$(/bin/sccs -p /tmp/repo/src/history create /tmp/src/readonly 2>&1); then exit 73; fi
test "$error" = 'sccs: /tmp/src/readonly: cannot create working file'
test "$(/bin/cat /tmp/src/readonly)" = rollback-data
test ! -e /tmp/src/,readonly
test ! -e /tmp/repo/src/history/s.readonly
test ! -e /tmp/repo/src/history/z.readonly
echo sccs-create-ok
"""
sccs_create_expected = b"""$ /bin/sh /sccs-create-checks
3.1
1 lines
1.1
1 lines
sccs-create-ok
$ exit 0
console: stopped
"""

sccs_checkpoint_script = br"""set -e
cd /tmp
echo 'first %I%' > initial
/bin/sccs admin -iinitial s.source
/bin/sccs edit -s s.source
echo 'second %I%' > source
/bin/sccs delget -s -ysecond s.source
test "$(/bin/cat source)" = 'second 1.2'
test ! -e p.source
/bin/sccs edit -s s.source
echo 'third %I%' > source
/bin/sccs deledit -slythird s.source
test "$(/bin/cat source)" = 'third %I%'
read base next author date time < p.source
test "$base" = 1.3
test "$next" = 1.4
test -s l.source
read listed stamp time author < l.source
test "$listed" = 1.3
echo 'fourth %I%' > source
/bin/sccs delget -sk -r1.4 -yfourth s.source
test "$(/bin/cat source)" = 'fourth %I%'
test ! -e p.source
/bin/chmod a-w source
/bin/sccs edit -s s.source
echo 'fifth %I%' > source
/bin/sccs admin -n s.block
if /bin/sccs delget -syfifth s.source s.block 2>/dev/null; then exit 70; fi
test ! -e source
test ! -e p.source
test "$(/bin/sccs get -sp s.source)" = 'fifth 1.5'
test ! -e block
/bin/sccs get -sc2512 -p /s.prs
/bin/sccs get -sgL -c2512 /s.prs
echo sccs-checkpoint-ok
"""
sccs_checkpoint_expected = b"""$ /bin/sh /sccs-checkpoint-checks
all: ; @echo old-history
**C 1.2\t26/01/01 00:00:00 test
\tFIX-7
\tupdate
\tdetails

    1.1\t25/12/31 00:00:00 test
\tinitial

sccs-checkpoint-ok
$ exit 0
console: stopped
"""

sccs_release_selection_script = br"""set -e
cd /tmp
echo 'first %I%' > initial
/bin/sccs admin -fb -iinitial s.release
/bin/sccs get -es -r5 s.release
read base next author date time < p.release
test "$base/$next" = 1.1/5.1
echo 'fifth %I%' > release
/bin/sccs delta -syfifth s.release
test "$(/bin/sccs get -sp -r3 s.release)" = 'first 1.1'
test "$(/bin/sccs get -sp -r6 s.release)" = 'fifth 5.1'
if /bin/sccs get -sp -r3.1 s.release 2>/dev/null; then exit 70; fi
/bin/sccs get -es -r3 s.release
read base next author date time < p.release
test "$base/$next" = 1.1/1.1.1.1
echo 'branch %I%' > release
/bin/sccs delget -sybranch s.release
test "$(/bin/cat release)" = 'branch 1.1.1.1'
test "$(/bin/sccs get -spt s.release)" = 'fifth 5.1'
test "$(/bin/sccs get -spt -r3 s.release)" = 'branch 1.1.1.1'
test "$(/bin/sccs get -spt -r6 s.release)" = 'fifth 5.1'
/bin/sccs get -es -r1.1.1 s.release
read base next author date time < p.release
test "$base/$next" = 1.1.1.1/1.1.1.2
echo 'checkpoint %I%' > release
/bin/sccs deledit -sycheckpoint s.release
test "$(/bin/cat release)" = 'checkpoint %I%'
read base next author date time < p.release
test "$base/$next" = 1.1.1.2/1.1.1.3
/bin/sccs unget -s s.release
/bin/sccs admin -fd3 s.release
test "$(/bin/sccs get -sp s.release)" = 'first 1.1'
test "$(/bin/sccs get -spt s.release)" = 'checkpoint 1.1.1.2'
test "$(/bin/sccs get -sp -r5.1 s.release)" = 'fifth 5.1'
/bin/sccs admin -dd s.release
/bin/sccs get -esg -r6 s.release
read base next author date time < p.release
test "$base/$next" = 5.1/6.1
/bin/sccs unget -sn s.release
/bin/sccs admin -r2 -iinitial s.start
if /bin/sccs get -sp -r1 s.start 2>/dev/null; then exit 71; fi
echo sccs-release-selection-ok
"""
sccs_release_selection_expected = b"""$ /bin/sh /sccs-release-selection-checks
sccs-release-selection-ok
$ exit 0
console: stopped
"""

sccs_cutoff_script = br"""set -e
cd /tmp
/bin/cp /s.cutoff s.demo
/bin/sccs get -esc2512 -i1.2 s.demo
test "$(/bin/cat demo)" = 'all: ; @echo old-history'
read base next user date time exclude < p.demo
test "$base" = 1.1
test "$next" = 1.1.1.1
test "$exclude" = '-x1.2'
echo edited > demo
/bin/sccs delta -syedit s.demo
test "$(/bin/sccs get -sp -r1.1.1.1 s.demo)" = edited
test "$(/bin/sccs get -sp -r1.2 s.demo)" = 'all: ; @echo validated'
echo sccs-cutoff-ok
"""
sccs_cutoff_payload = sccs_prs_payload.replace(b"\x01u\ntest\n\x01U", b"\x01u\n\x01U")
sccs_cutoff_history = b"\x01h%05d\n" % (sum(sccs_cutoff_payload) & 0xFFFF) + sccs_cutoff_payload
sccs_cutoff_expected = b"""$ /bin/sh /sccs-cutoff-checks
sccs-cutoff-ok
$ exit 0
console: stopped
"""

sccs_fix_script = br"""set -e
cd /tmp
echo 'original %I%' > initial
/bin/sccs admin -fb -iinitial s.trunk
/bin/sccs admin -fb -iinitial s.branch
/bin/sccs edit -s s.trunk
echo 'trunk %I%' > trunk
/bin/sccs delta -sytrunk s.trunk
/bin/sccs fix -r 1.2 s.trunk
test "$(/bin/cat trunk)" = 'trunk %I%'
read base next author date time < p.trunk
test "$base" = 1.1
test "$next" = 1.2
status=0
/bin/sccs val -s -r1.2 s.trunk || status=$?
test "$status" = 4
echo 'revised %I%' > trunk
/bin/sccs delta -syrevised s.trunk
test "$(/bin/sccs get -sp -r1.2 s.trunk)" = 'revised 1.2'
if /bin/sccs fix -r1.1 s.trunk 2>/dev/null; then exit 70; fi
test ! -e trunk
test ! -e p.trunk
/bin/sccs edit -s s.branch
echo 'trunk %I%' > branch
/bin/sccs delta -sytrunk s.branch
/bin/sccs get -bes -r1.1 s.branch
echo 'branch %I%' > branch
/bin/sccs delta -sybranch s.branch
/bin/sccs fix -r1.1.1.1 s.branch
test "$(/bin/cat branch)" = 'branch %I%'
read base next author date time < p.branch
test "$base" = 1.2
test "$next" = 1.3
if /bin/sccs fix -r1.2 s.branch 2>/dev/null; then exit 71; fi
test "$(/bin/cat branch)" = 'branch %I%'
read base next author date time < p.branch
test "$base" = 1.2
test "$next" = 1.3
test "$(/bin/sccs get -sp -r1.2 s.branch)" = 'trunk 1.2'
echo sccs-fix-ok
"""
sccs_fix_expected = b"""$ /bin/sh /sccs-fix-checks
1.2
1 lines
1.1
new delta 1.2
1.1.1.1
1 lines
1.2
new delta 1.3
sccs-fix-ok
$ exit 0
console: stopped
"""

sccs_fix_rollback_script = br"""set -e
cd /tmp
/bin/sccs admin -n s.last
/bin/sccs fix -r1.1 s.last
/bin/sccs admin -h s.last
test -f last
test ! -s last
test ! -e p.last
/bin/cp /s.val s.fix-readonly
cd /
if error=$(/bin/sccs fix -r1.2 /tmp/s.fix-readonly 2>&1); then exit 72; fi
test "$error" = 'sccs: /tmp/s.fix-readonly: cannot create working file'
/bin/cmp /s.val /tmp/s.fix-readonly
test ! -e /tmp/p.fix-readonly
test ! -e /tmp/z.fix-readonly
test ! -e /fix-readonly
echo sccs-fix-rollback-ok
"""
sccs_fix_rollback_expected = b"""$ /bin/sh /sccs-fix-rollback-checks
1.1
0 lines
sccs-fix-rollback-ok
$ exit 0
console: stopped
"""

with TemporaryDirectory() as temporary:
    directory = Path(temporary)
    disk = directory / "make.ustar"
    events = directory / "uart.events"
    kathmandu = b"TZif" + bytes(16) + pack(">6I", 0, 0, 0, 0, 1, 6)
    kathmandu += pack(">iBB", 20700, 0, 0) + b"+0545\0"
    with tarfile.open(disk, "w", format=tarfile.USTAR_FORMAT) as archive:
        for directory_name in ("bin", "rules", "etc", "usr", "usr/share", "usr/share/zoneinfo",
                               "usr/share/zoneinfo/Asia"):
            entry = tarfile.TarInfo(directory_name)
            entry.type = tarfile.DIRTYPE
            entry.mode = 0o755
            archive.addfile(entry)
        for name, path in (("make", make), ("sh", shell), ("cat", cat), ("touch", touch), ("echo", echo),
                           ("cp", cp), ("chmod", chmod), ("ar", ar), ("printf", printf), ("mkdir", mkdir),
                           ("sccs", sccs), ("cmp", cmp), ("pr", pr), ("mkfifo", mkfifo)):
            entry = archive.gettarinfo(path, arcname=f"bin/{name}")
            entry.mode = 0o755
            with Path(path).open("rb") as program:
                archive.addfile(entry, program)
        for name in ("admin", "delta", "get", "prs", "rmdel", "sact", "unget", "val"):
            entry = tarfile.TarInfo(f"bin/{name}")
            entry.type, entry.linkname = tarfile.SYMTYPE, "sccs"
            entry.mode = 0o777
            archive.addfile(entry)
        for name, contents in (
            ("Makefile", rules), ("extra.mk", extra), ("checks", script),
            ("rules/main.mk", outer), ("common.mk", common), ("nested.mk", b"NESTED = nested\n"),
            ("inference.mk", inference), ("empty.mk", b""),
            ("missing-include.mk", b"include /not-present.mk\n"),
            ("include-cycle.mk", b"include /include-cycle.mk\n"),
            ("archive.mk", archive_rules), ("archive-checks", archive_script),
            ("archive-inference.mk", archive_inference_rules), ("archive-inference-checks", archive_inference_script),
            ("sccs.mk", sccs_rules), ("sccs-checks", sccs_script),
            ("sccs-default-checks", sccs_default_script),
            ("sccs-selection-checks", sccs_selection_script),
            ("sccs-binary-checks", sccs_binary_script),
            ("sccs-admin-checks", sccs_admin_script),
            ("sccs-line-prefix-checks", sccs_line_prefix_script),
            ("sccs-batch-get-checks", sccs_batch_get_script),
            ("sccs-keyword-fields-checks", sccs_keyword_fields_script),
            ("s.keyword-fields", sccs_keyword_fields_history),
            ("expected-binary-prefixes", binary_with_prefixes),
            ("sccs-admin-metadata-checks", sccs_admin_metadata_script),
            ("sccs-initial-sid-checks", sccs_initial_sid_script),
            ("sccs-identification-checks", sccs_identification_script),
            ("sccs-null-deltas-checks", sccs_null_deltas_script),
            ("sccs-edit-checks", sccs_edit_script),
            ("sccs-delta-checks", sccs_delta_script),
            ("sccs-timezone-checks", sccs_timezone_script),
            ("sccs-commands-checks", sccs_commands_script),
            ("usr/share/zoneinfo/Asia/Kathmandu", kathmandu),
            ("sccs-unget-checks", sccs_unget_script),
            ("sccs-joint-checks", sccs_joint_script),
            ("sccs-checkpoint-checks", sccs_checkpoint_script),
            ("sccs-fix-checks", sccs_fix_script),
            ("sccs-fix-rollback-checks", sccs_fix_rollback_script),
            ("sccs-cutoff-checks", sccs_cutoff_script), ("s.cutoff", sccs_cutoff_history),
            ("sccs-release-selection-checks", sccs_release_selection_script),
            ("sccs-create-checks", sccs_create_script),
            ("sccs-diffs-checks", sccs_diffs_script),
            ("sccs-clean-checks", sccs_clean_script),
            ("sccs-unedit-checks", sccs_unedit_script),
            ("rollback", b"existing working copy\n"), ("expected-unedit-rollback", b"existing working copy\n"),
            ("sccs-status-checks", sccs_status_script),
            ("sccs-layout-checks", sccs_layout_script),
            ("etc/passwd", b"builder:x:900:900:Builder:/tmp/repo:/bin/sh\n"),
            ("sccs-prs-checks", sccs_prs_script), ("s.prs", sccs_prs_history),
            ("expected-prs-weave", sccs_prs_payload.split(b"\x01T\n", 1)[1] + b"\n"),
            ("expected-prs-binary", binary_first + b"\n"),
            ("sccs-rmdel-checks", sccs_rmdel_script),
            ("s.discard", sccs_history(b"discard")), ("expected-rmdel", sccs_rmdel_oracle),
            ("sccs-val-checks", sccs_val_script), ("expected-val-report", sccs_val_report),
            ("s.val", sccs_val_history), ("s.bad-sum", sccs_val_bad_sum), ("s.bad-weave", sccs_val_bad_weave),
            ("s.selection", sccs_selection_history),
            ("s.plain", b"not an SCCS file\n"), ("s.removed", sccs_val_removed),
            ("sccs-mr-checks", sccs_mr_script), ("bin/check-mr", sccs_mr_validator),
            ("sccs-interrupt-checks", sccs_interrupt_script), ("bin/wait-mr", sccs_interrupt_validator),
            ("sccs-batch-delta-checks", sccs_batch_delta_script),
            ("sccs-delta-sid-checks", sccs_delta_sid_script),
            ("s.binary", binary_history), ("s.unterminated", binary_unterminated),
            ("binary-first", binary_first), ("binary-second", binary_second),
            ("s.selection", sccs_selection_history), ("s.bad-selection", sccs_bad_selection),
            ("history-upper", sccs_history(b"history-upper")),
            ("local-history-upper", sccs_history(b"local-history-upper")),
            ("history-lower", sccs_history(b"history-lower")),
            ("local-history-lower", sccs_history(b"local-history-lower")),
            ("keyword-history", sccs_history(b"%I%")),
            ("parallel.mk", parallel_rules), ("sub.mk", sub_rules),
            ("serial.mk", b".NOTPARALLEL:\n"), ("parallel-checks", parallel_script),
            ("interrupt.mk", interrupt_rules), ("interrupt-checks", interrupt_script),
            ("macro.mk", macro_rules), ("macro-checks", macro_script),
            ("capture.mk", shell_assignment_rules), ("capture-checks", shell_assignment_script),
            ("directory.mk", directory_rules), ("directory-checks", directory_script),
            ("patterns.mk", pattern_rules), ("pattern-checks", pattern_script),
            ("special.mk", special_rules), ("special-checks", special_script),
            ("special-controls.mk", b".IGNORE: unrelated\n.SILENT:\n"),
            ("named-special.mk", named_special_rules),
            ("flags.mk", flags_rules), ("flags-child.mk", flags_child), ("flags-checks", flags_script),
            ("timestamps.mk", timestamp_rules), ("timestamp-checks", timestamp_script),
            ("line.mk", line_rules), ("line-checks", line_script),
            ("goal.mk", goal_rules), ("goal-checks", goal_script),
            ("dot-goal.mk", b".stamp other: ; @echo selected $@\n"),
            ("late-goal.mk", b".src.dst: /empty.mk ; @echo explicit $@\n"),
            ("empty-suffix.mk", b".src.dst: ;\n"),
            ("inference-only.mk", b".POSIX:\n.SUFFIXES:\n.SUFFIXES: .src .dst\n.src.dst: ;\n"),
            ("directory-override.mk", b"CURDIR = from-file\n"),
            ("silent-assignment.mk", silent_assignment_rules), ("capture-include.mk", b"INCLUDED = included\n"),
            ("precious.mk", b".PRECIOUS:\n.PRECIOUS: other\n"
             b"/tmp/protected: ; @: > /tmp/protected; while test -f /tmp/protected; do :; done\n"),
        ):
            entry = tarfile.TarInfo(name)
            entry.size = len(contents)
            if name in ("bin/check-mr", "bin/wait-mr"):
                entry.mode = 0o755
            archive.addfile(entry, BytesIO(contents))
    for session, output in (
        (b". /checks\nexit 0\n", expected),
        (b". /archive-checks\nexit 0\n", archive_expected),
        (b"/bin/sh /archive-inference-checks\nexit 0\n", archive_inference_expected),
        (b". /parallel-checks\nexit 0\n", parallel_expected),
        (b"/bin/sh /interrupt-checks\nexit 0\n", interrupt_expected),
        (b". /macro-checks\nexit 0\n", macro_expected),
        (b"/bin/sh /capture-checks\nexit 0\n", shell_assignment_expected),
        (b"/bin/sh /directory-checks\nexit 0\n", directory_expected),
        (b"/bin/sh /pattern-checks\nexit 0\n", pattern_expected),
        (b"/bin/sh /special-checks\nexit 0\n", special_expected),
        (b"/bin/sh /flags-checks\nexit 0\n", flags_expected),
        (b"/bin/sh /timestamp-checks\nexit 0\n", timestamp_expected),
        (b"/bin/sh /line-checks\nexit 0\n", line_expected),
        (b"/bin/sh /goal-checks\nexit 0\n", goal_expected),
        (b"/bin/sh /sccs-checks\nexit 0\n", sccs_expected),
        (b"/bin/sh /sccs-default-checks\nexit 0\n", sccs_default_expected),
        (b"/bin/sh /sccs-selection-checks\nexit 0\n", sccs_selection_expected),
        (b"/bin/sh /sccs-binary-checks\nexit 0\n", sccs_binary_expected),
        (b"/bin/sh /sccs-admin-checks\nexit 0\n", sccs_admin_expected),
        (b"/bin/sh /sccs-line-prefix-checks\nexit 0\n", sccs_line_prefix_expected),
        (b"/bin/sh /sccs-batch-get-checks\nexit 0\n", sccs_batch_get_expected),
        (b"/bin/sh /sccs-keyword-fields-checks\nexit 0\n", sccs_keyword_fields_expected),
        (b"/bin/sh /sccs-admin-metadata-checks\nexit 0\n", sccs_admin_metadata_expected),
        (b"/bin/sh /sccs-initial-sid-checks\nexit 0\n", sccs_initial_sid_expected),
        (b"/bin/sh /sccs-identification-checks\nexit 0\n", sccs_identification_expected),
        (b"/bin/sh /sccs-null-deltas-checks\nexit 0\n", sccs_null_deltas_expected),
        (b"/bin/sh /sccs-edit-checks\nexit 0\n", sccs_edit_expected),
        (b"/bin/sh /sccs-delta-checks\nexit 0\n", sccs_delta_expected),
        (b"/bin/sh /sccs-timezone-checks\nexit 0\n", sccs_timezone_expected),
        (b"/bin/sh /sccs-commands-checks\nexit 0\n", sccs_commands_expected),
        (b"/bin/sh /sccs-unget-checks\nexit 0\n", sccs_unget_expected),
        (b"/bin/sh /sccs-joint-checks\nexit 0\n", sccs_joint_expected),
        (b"/bin/sh /sccs-checkpoint-checks\nexit 0\n", sccs_checkpoint_expected),
        (b"/bin/sh /sccs-fix-checks\nexit 0\n", sccs_fix_expected),
        (b"/bin/sh /sccs-fix-rollback-checks\nexit 0\n", sccs_fix_rollback_expected),
        (b"/bin/sh /sccs-cutoff-checks\nexit 0\n", sccs_cutoff_expected),
        (b"/bin/sh /sccs-release-selection-checks\nexit 0\n", sccs_release_selection_expected),
        (b"/bin/sh /sccs-create-checks\nexit 0\n", sccs_create_expected),
        (b"/bin/sh /sccs-diffs-checks\nexit 0\n", sccs_diffs_expected),
        (b"/bin/sh /sccs-clean-checks\nexit 0\n", sccs_clean_expected),
        (b"/bin/sh /sccs-unedit-checks\nexit 0\n", sccs_unedit_expected),
        (b"/bin/sh /sccs-status-checks\nexit 0\n", sccs_status_expected),
        (b"/bin/sh /sccs-layout-checks\nexit 0\n", sccs_layout_expected),
        (b"/bin/sh /sccs-prs-checks\nexit 0\n", sccs_prs_expected),
        (b"/bin/sh /sccs-rmdel-checks\nexit 0\n", sccs_rmdel_expected),
        (b"/bin/sh /sccs-val-checks\nexit 0\n", sccs_val_expected),
        (b"/bin/sh /sccs-mr-checks\nexit 0\n", sccs_mr_expected),
        (b"/bin/sh /sccs-interrupt-checks\nexit 0\n", sccs_interrupt_expected),
        (b"/bin/sh /sccs-batch-delta-checks\nexit 0\n", sccs_batch_delta_expected),
        (b"/bin/sh /sccs-delta-sid-checks\nexit 0\n", sccs_delta_sid_expected),
    ):
        events.write_text("".join(f"0 rx {byte}\n" for byte in session))
        for image in (direct, ninep):
            result = run(
                [emulator, "run", image, "300000000", "--ram-mib", "32",
                 "--disk-ro", str(disk), "--events", str(events), "--rtc-us", "1262304000000000"],
                capture_output=True, timeout=30,
            )
            assert result.returncode == 0 and b"Halted " in result.stderr, result
            assert result.stdout == output, (image, result.stdout, output, result.stderr)

print("make dependencies, archive inference, SCCS source recovery, timestamps, options, parallel recipes, interruption, macro assignments, substitutions, special rules, recursive flags, working directories, continued lines and default goals passed in both profiles")

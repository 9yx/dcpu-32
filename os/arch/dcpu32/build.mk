# Included by os/Makefile. Paths are relative to os/.
ROOT := $(abspath ..)
OUT := $(ROOT)/target/os
TARGET := dcpu32-unknown-none-elf
BINS := $(OUT)/$(TARGET)/release
GUEST_RUSTC ?= $(ROOT)/target/rustc-dcpu32/x86_64-unknown-linux-gnu/stage1/bin/rustc
LLVM_CONFIG ?= llvm-config
EMU := $(ROOT)/target/release/dcpu32
SDL_OUT ?= $(ROOT)/target/sdl3
SDL_EMU := $(SDL_OUT)/release/dcpu32
GUEST = RUSTC="$(GUEST_RUSTC)" LLVM_CONFIG="$(LLVM_CONFIG)" "$(ROOT)/tools/rustc-dcpu32/guest-build.py"
FLAGS := --locked --target-dir "$(OUT)" --release --target $(TARGET)
GRAPHICS_RAM_MIB := 40
GRAPHICS_CLIENTS := -p dcpu32-user -p dcpu32-programs --features dcpu32-programs/graphics
INTERACTIVE_STEPS := 18446744073709551615
SHELL_ROOT := $(OUT)/shell-root
TZDATA_DIR ?= /usr/share/zoneinfo
MAN_CATALOG := usr/share/man/commands.tsv
ASCII_CHARMAP := usr/share/i18n/charmaps/US-ASCII
PRIMARY_EQUIVALENCES := usr/share/i18n/primary-equivalences.bin
LOCALE_SOURCES := $(addprefix usr/share/i18n/locales/,de_DE en_US)
LIBC_CATALOG_DIR := usr/share/locale/de_DE/LC_MESSAGES
LIBC_CATALOG := $(LIBC_CATALOG_DIR)/libc.mo
SHELL_ETC := passwd group hosts networks protocols services console-login
SHELL_FILES := $(addprefix rootfs/etc/,$(SHELL_ETC)) rootfs/$(MAN_CATALOG) rootfs/$(ASCII_CHARMAP) $(addprefix rootfs/,$(LOCALE_SOURCES))
TEXT_EXTRAS := bc compress uncompress zcat
SHELL_C_TOOLS := awk m4 yacc lex
SHELL_TOOLS := sh cat dd $(SHELL_C_TOOLS) gencat msgfmt xgettext gettext ngettext expr grep sed diff patch ed pr cal paste comm join tr od file ar nm strip asa what compress uncompress zcat pax strings nl split csplit fold expand unexpand iconv locale localedef echo pwd true false sync tee head tail cut sort tsort uniq basename dirname wc link unlink touch date time timeout nohup logger ipcs ipcrm uuencode uudecode sleep kill env xargs nice renice id logname who mesg write ps getconf pathchk uname tty stty tabs chmod man \
	tput fuser bc more ctags test mkdir rmdir ln rm cp mv printf mkfifo ls find df du cksum cmp realpath readlink chown chgrp make sccs
SHELL_TOOLS += newgrp $(if $(wildcard programs/src/bin/bpfprof.rs),bpfprof)
SHELL_EXES := $(addprefix $(BINS)/,$(SHELL_TOOLS))
SCCS_COMMANDS := admin delta get prs rmdel sact unget val
AWK_SRC := programs/third-party/one-true-awk
AWK_LICENSE := usr/share/licenses/one-true-awk/LICENSE
AWK_OBJECTS := $(addprefix $(OUT)/awk/,$(addsuffix .o,awkgram.tab b lex lib main math parse proctab run tran))
M4_SRC := programs/third-party/openbsd-m4
M4_LICENSE := usr/share/licenses/openbsd-m4/LICENSE
M4_OBJECTS := $(addprefix $(OUT)/m4/,$(addsuffix .o,eval expr look main misc gnum4 trace tokenizer parser ohash strtonum guest))
YACC_SRC := programs/third-party/openbsd-yacc
YACC_LICENSE := usr/share/licenses/openbsd-yacc/LICENSE
YACC_OBJECTS := $(addprefix $(OUT)/yacc/,$(addsuffix .o,closure error lalr lr0 main mkpar output reader skeleton symtab verbose warshall))
YACC_LIBRARY_OBJECTS := $(addprefix $(OUT)/yacc/,liby-main.o liby-error.o)
YACC_LIBRARY := $(OUT)/yacc/liby.a
LEX_SRC := programs/third-party/openbsd-flex
LEX_LICENSE := usr/share/licenses/openbsd-flex/LICENSE
LEX_OBJECTS := $(addprefix $(OUT)/lex/,$(addsuffix .o,buf ccl dfa ecs filter gen main misc nfa options parse regex scan scanflags scanopt skel sym tables tables_shared tblcmp yylex))
LEX_LIBRARY_OBJECTS := $(addprefix $(OUT)/lex/,libmain.o libyywrap.o)
LEX_LIBRARY := $(OUT)/lex/libl.a
GUEST_C_RUNTIME := $(addprefix $(BINS)/examples/,libdcpu32crt.rlib libdcpu32c.a)
GUEST_C_TOOLCHAIN := $(OUT)/guest-c/toolchain

.PHONY: image emulator run check shell-check shell-image shell shell-9p shell-direct exfat-image exfat-check graphics graphics-check user-window user-window-check user-system-menu-check bench-wc c-runtime
image: boot-direct-binaries image-tool
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/init" "$(BINS)/posix-server" "$(OUT)/system.bin"

.PHONY: boot-direct-binaries boot-9p-binaries image-tool shell-programs test-binaries emulator-sdl
boot-direct-binaries:
	$(GUEST) build $(FLAGS) -p dcpu32-microkernel -p dcpu32-user --bin microkernel --bin init --bin posix-server

boot-9p-binaries:
	$(GUEST) build $(FLAGS) -p dcpu32-microkernel -p dcpu32-user --bin microkernel --bin posix-server-9p --bin archive-server

image-tool:
	cargo build --locked --target-dir "$(OUT)" --release --bin os-image

shell-programs: $(addprefix $(BINS)/,$(SHELL_C_TOOLS)) $(YACC_LIBRARY) $(LEX_LIBRARY)
	$(GUEST) build $(FLAGS) -p dcpu32-programs $(addprefix --bin ,$(filter-out $(SHELL_C_TOOLS) $(TEXT_EXTRAS),$(SHELL_TOOLS)))
	$(GUEST) build $(FLAGS) -p dcpu32-programs --features text-extras $(addprefix --bin ,$(TEXT_EXTRAS))

.PHONY: guest-c-toolchain
guest-c-toolchain:

$(GUEST_C_TOOLCHAIN): guest-c-toolchain
	@set -e; \
	mkdir -p "$(@D)"; \
	llvm_bin=$$("$(LLVM_CONFIG)" --bindir); \
	plugin=$$($(GUEST) --backend); \
	sysroot=$$("$(GUEST_RUSTC)" --print sysroot); \
	host=$$("$(GUEST_RUSTC)" -vV | sed -n 's/^host: //p'); \
	linker="$$sysroot/lib/rustlib/$$host/bin/dcpu32-ld"; \
	temp="$@.$$$$.tmp"; \
	trap 'rm -f -- "$$temp"' EXIT; \
	{ printf '%s\n' "$$llvm_bin" "$$plugin" "$$linker"; \
	  stat -Lc '%n %s %y %z' "$$llvm_bin/clang" "$$llvm_bin/llc" "$$llvm_bin/llvm-ar" "$$plugin" "$$linker"; } > "$$temp"; \
	if ! cmp -s "$$temp" "$@"; then mv "$$temp" "$@"; fi

define compile-guest-c
	@set -e; \
	mkdir -p "$(@D)"; \
	llvm_bin=$$(sed -n '1p' "$(GUEST_C_TOOLCHAIN)"); \
	plugin=$$(sed -n '2p' "$(GUEST_C_TOOLCHAIN)"); \
	"$$llvm_bin/clang" -target armv7-unknown-none-eabi -ffreestanding -fno-builtin -nostdinc \
	    -Iuser/include -I"$(dir $<)" -D_POSIX_C_SOURCE=202405L -std=c17 -Os -MD -MP -MF "$@.d" -MT "$@" \
	    -S -emit-llvm "$<" -o "$@.frontend.ll"; \
	sed -E 's/^target datalayout = .*/target datalayout = "e-m:e-p:32:32-i64:64-n32-S128"/; s/ "target-(cpu|features)"="[^"]*"//g' \
	    "$@.frontend.ll" > "$@.ll"; \
	LD_PRELOAD="$$plugin" "$$llvm_bin/llc" -march=dcpu32 -mtriple=$(TARGET) $(1) -filetype=obj "$@.ll" -o "$@.tmp"; \
	mv "$@.tmp" "$@"
endef

$(OUT)/awk/%.o: $(AWK_SRC)/%.c $(GUEST_C_TOOLCHAIN) Makefile arch/dcpu32/build.mk
	$(compile-guest-c)

# The checked-in parser and scanner are regenerated explicitly.
$(M4_SRC)/parser.c $(M4_SRC)/tokenizer.c $(LEX_SRC)/parse.c $(LEX_SRC)/scan.c:
	@test -f "$@"

$(OUT)/m4/%.o: $(M4_SRC)/%.c $(GUEST_C_TOOLCHAIN) Makefile arch/dcpu32/build.mk
	$(compile-guest-c)

$(OUT)/yacc/%.o: $(YACC_SRC)/%.c $(GUEST_C_TOOLCHAIN) Makefile arch/dcpu32/build.mk
	$(compile-guest-c)

$(OUT)/lex/%.o: $(LEX_SRC)/%.c $(GUEST_C_TOOLCHAIN) Makefile arch/dcpu32/build.mk
	$(compile-guest-c)

$(YACC_LIBRARY): $(YACC_LIBRARY_OBJECTS)
$(LEX_LIBRARY): $(LEX_LIBRARY_OBJECTS)
$(YACC_LIBRARY) $(LEX_LIBRARY): $(GUEST_C_TOOLCHAIN)
	@set -e; \
	llvm_bin=$$(sed -n '1p' "$(GUEST_C_TOOLCHAIN)"); \
	temp="$@.$$$$.tmp"; \
	trap 'rm -f -- "$$temp"' EXIT; \
	"$$llvm_bin/llvm-ar" rcs "$$temp" $(foreach input,$(filter %.o,$^),"$(input)"); \
	mv "$$temp" "$@"

-include $(addsuffix .d,$(AWK_OBJECTS) $(M4_OBJECTS) $(YACC_OBJECTS) $(YACC_LIBRARY_OBJECTS) $(LEX_OBJECTS) $(LEX_LIBRARY_OBJECTS))

$(GUEST_C_RUNTIME): c-runtime
	@test -f "$@"

$(BINS)/awk: $(AWK_OBJECTS)
$(BINS)/m4: $(M4_OBJECTS)
$(BINS)/yacc: $(YACC_OBJECTS)
$(BINS)/lex: $(LEX_OBJECTS)

$(addprefix $(BINS)/,$(SHELL_C_TOOLS)): $(GUEST_C_RUNTIME) $(GUEST_C_TOOLCHAIN)
	@set -e; \
	linker=$$(sed -n '3p' "$(GUEST_C_TOOLCHAIN)"); \
	mkdir -p "$(@D)"; \
	"$$linker" --gc-sections -o "$@.tmp" $(foreach input,$(filter %.o %.a %.rlib,$^),"$(input)"); \
	mv "$@.tmp" "$@"

test-binaries:
	$(GUEST) build $(FLAGS) -p dcpu32-user -p dcpu32-programs --bins

emulator:
	cargo build --manifest-path ../Cargo.toml --release --locked -p dcpu32

emulator-sdl:
	cargo build --manifest-path ../Cargo.toml --target-dir "$(SDL_OUT)" --release --locked -p dcpu32 --features sdl3

run: image emulator
	"$(EMU)" run "$(OUT)/system.bin" 5000000 --ram-mib 32

$(OUT)/shell.bin: boot-direct-binaries shell-programs image-tool
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/sh" "$(BINS)/posix-server" "$@" --env HOME=/root

$(OUT)/shell-9p.bin: boot-9p-binaries shell-programs image-tool
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/sh" "$(BINS)/posix-server-9p" "$@" --archive "$(BINS)/archive-server" --env HOME=/root

shell-image: $(OUT)/shell-9p.bin $(OUT)/shell.bin $(OUT)/shell.ustar

$(OUT)/primary-equivalences.bin: Makefile arch/dcpu32/build.mk Cargo.toml Cargo.lock collation/Cargo.toml collation/build.rs collation/src/lib.rs collation/examples/primary-equivalences.rs
	@set -e; \
	mkdir -p "$(OUT)"; \
	temp="$@.$$$$.tmp"; \
	trap 'rm -f -- "$$temp"' EXIT; \
	cargo run --locked --target-dir "$(OUT)" --release -p dcpu32-collation --example primary-equivalences > "$$temp"; \
	mv "$$temp" "$@"

MSGFMT_SOURCE := programs/src/bin/msgfmt
$(OUT)/msgfmt-host: $(wildcard $(MSGFMT_SOURCE)/*.rs) programs/src/bin/common/c_escape.rs programs/src/bin/common/po_string.rs
	mkdir -p "$(OUT)"
	rustc --edition 2021 "$(MSGFMT_SOURCE)/host.rs" -o "$@"

$(OUT)/libc-de_DE.mo: rootfs/$(LIBC_CATALOG_DIR)/libc.po $(OUT)/msgfmt-host
	@set -e; temp="$@.$$$$.tmp"; \
	trap 'rm -f -- "$$temp"' EXIT; \
	"$(OUT)/msgfmt-host" "$<" > "$$temp"; \
	mv "$$temp" "$@"

$(OUT)/shell.ustar: shell-programs Makefile arch/dcpu32/build.mk $(SHELL_FILES) $(OUT)/primary-equivalences.bin $(OUT)/libc-de_DE.mo $(AWK_SRC)/LICENSE $(M4_SRC)/LICENSE $(YACC_SRC)/LICENSE $(LEX_SRC)/LICENSE
	@set -e; \
	tzdata=; \
	if test -n "$(TZDATA_DIR)" && test -d "$(TZDATA_DIR)"; then \
	    tzdata=$$(cd "$(TZDATA_DIR)" && pwd -P); \
	fi; \
	inputs=$$(printf '%s\n' "$$tzdata" "$(SHELL_TOOLS)"); \
	if test -f "$@" && test -f "$@.inputs" && test "$$(cat "$@.inputs")" = "$$inputs"; then \
	    stale=$$(find Makefile arch/dcpu32/build.mk $(SHELL_FILES) "$(AWK_SRC)/LICENSE" "$(M4_SRC)/LICENSE" "$(YACC_SRC)/LICENSE" "$(LEX_SRC)/LICENSE" "$(YACC_LIBRARY)" "$(LEX_LIBRARY)" "$(OUT)/primary-equivalences.bin" "$(OUT)/libc-de_DE.mo" $(foreach exe,$(SHELL_EXES),"$(exe)") \
	        \( -newer "$@" -o -cnewer "$@" \) -print -quit); \
	    if test -z "$$stale" && test -n "$$tzdata"; then \
	        stale=$$(find "$$tzdata" \( -name posix -o -name right \) -prune -o \
	            \( -newer "$@" -o -cnewer "$@" \) -print -quit); \
	    fi; \
	    if test -z "$$stale"; then exit 0; fi; \
	fi; \
	install -d -m 755 "$(SHELL_ROOT)/bin" "$(SHELL_ROOT)/etc"; \
	install -d -m 700 "$(SHELL_ROOT)/root"; \
	install -m 755 $(foreach exe,$(SHELL_EXES),"$(exe)") "$(SHELL_ROOT)/bin"; \
	chmod 4755 "$(SHELL_ROOT)/bin/newgrp"; \
	install -m 755 "$(BINS)/test" "$(SHELL_ROOT)/bin/["; \
	for command in $(SCCS_COMMANDS); do ln -sfn sccs "$(SHELL_ROOT)/bin/$$command"; done; \
	install -D -m 644 "rootfs/$(MAN_CATALOG)" "$(SHELL_ROOT)/$(MAN_CATALOG)"; \
	install -D -m 644 "$(AWK_SRC)/LICENSE" "$(SHELL_ROOT)/$(AWK_LICENSE)"; \
	install -D -m 644 "$(M4_SRC)/LICENSE" "$(SHELL_ROOT)/$(M4_LICENSE)"; \
	install -D -m 644 "$(YACC_SRC)/LICENSE" "$(SHELL_ROOT)/$(YACC_LICENSE)"; \
	install -D -m 644 "$(LEX_SRC)/LICENSE" "$(SHELL_ROOT)/$(LEX_LICENSE)"; \
	install -D -m 644 "$(LEX_LIBRARY)" "$(SHELL_ROOT)/usr/lib/libl.a"; \
	install -D -m 644 "$(YACC_LIBRARY)" "$(SHELL_ROOT)/usr/lib/liby.a"; \
	install -D -m 644 "rootfs/$(ASCII_CHARMAP)" "$(SHELL_ROOT)/$(ASCII_CHARMAP)"; \
	install -D -m 644 "$(OUT)/primary-equivalences.bin" "$(SHELL_ROOT)/$(PRIMARY_EQUIVALENCES)"; \
	install -D -m 644 $(addprefix rootfs/,$(LOCALE_SOURCES)) -t "$(SHELL_ROOT)/usr/share/i18n/locales"; \
	install -D -m 644 "$(OUT)/libc-de_DE.mo" "$(SHELL_ROOT)/$(LIBC_CATALOG)"; \
	install -m 644 $(addprefix rootfs/etc/,$(SHELL_ETC)) "$(SHELL_ROOT)/etc"; \
	temp="$@.$$$$.tmp"; \
	trap 'rm -f -- "$$temp"' EXIT; \
	tar --format=ustar --no-recursion --numeric-owner --owner=0 --group=0 -C "$(SHELL_ROOT)" -cf "$$temp" \
	    bin $(addprefix bin/,$(SHELL_TOOLS) $(SCCS_COMMANDS)) "bin/[" etc $(addprefix etc/,$(SHELL_ETC)) root usr usr/share usr/share/man "$(MAN_CATALOG)" \
	    usr/share/i18n usr/share/i18n/charmaps "$(ASCII_CHARMAP)" "$(PRIMARY_EQUIVALENCES)" usr/share/i18n/locales $(LOCALE_SOURCES) \
	    usr/share/locale usr/share/locale/de_DE "$(LIBC_CATALOG_DIR)" "$(LIBC_CATALOG)" \
	    usr/share/licenses usr/share/licenses/one-true-awk "$(AWK_LICENSE)" usr/share/licenses/openbsd-m4 "$(M4_LICENSE)" \
	    usr/share/licenses/openbsd-yacc "$(YACC_LICENSE)" usr/share/licenses/openbsd-flex "$(LEX_LICENSE)" \
	    usr/lib usr/lib/liby.a usr/lib/libl.a; \
	if test -n "$$tzdata"; then \
	    tar --format=ustar --append --hard-dereference --numeric-owner --owner=0 --group=0 --sort=name \
	        --exclude=./posix --exclude=./right --transform='flags=rh;s,^\.$$,usr/share/zoneinfo,;s,^\./,usr/share/zoneinfo/,' \
	        -C "$$tzdata" -f "$$temp" .; \
	fi; \
	mv "$$temp" "$@"; \
	printf '%s\n' "$$inputs" > "$@.inputs"

shell: $(OUT)/shell-9p.bin $(OUT)/shell.ustar emulator
	"$(EMU)" run "$(OUT)/shell-9p.bin" $(INTERACTIVE_STEPS) --ram-mib 32 --console --disk-ro "$(OUT)/shell.ustar"

shell-9p: shell

shell-direct: $(OUT)/shell.bin $(OUT)/shell.ustar emulator
	"$(EMU)" run "$(OUT)/shell.bin" $(INTERACTIVE_STEPS) --ram-mib 32 --console --disk-ro "$(OUT)/shell.ustar"

exfat-image: boot-9p-binaries image-tool
	$(GUEST) build $(FLAGS) -p dcpu32-user --bin exfat-probe
	$(GUEST) build $(FLAGS) -p dcpu32-user --features exfat --bin exfat-server
	$(GUEST) build $(FLAGS) -p dcpu32-programs --bin sh --bin cat --bin cp --bin sync --bin pathchk --bin echo --bin programs-probe --bin touch
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/sh" "$(BINS)/posix-server-9p" "$(OUT)/shell-exfat.bin" --archive "$(BINS)/exfat-server"

exfat-check: exfat-image boot-direct-binaries emulator
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/sh" "$(BINS)/posix-server-9p" "$(OUT)/shell-exfat-mount.bin" --archive "$(BINS)/exfat-server" --mount-at /storage/data
	cargo build --locked --target-dir "$(OUT)" --release -p dcpu32-user --features exfat --example exfat-image
	python3 tests/exfat.py "$(EMU)" "$(OUT)/shell-exfat.bin" "$(BINS)/cat" "$(BINS)/exfat-probe" "$(OUT)/shell-exfat-mount.bin" "$(OUT)/release/examples/exfat-image" --sync "$(BINS)/sync" --cp "$(BINS)/cp" --touch "$(BINS)/touch"
	python3 tests/pathchk.py "$(EMU)" "$(OUT)/release/os-image" "$(BINS)" "$(OUT)/release/examples/exfat-image"

$(OUT)/graphics.bin: boot-9p-binaries image-tool
	$(GUEST) build $(FLAGS) $(GRAPHICS_CLIENTS) --bin gdi-demo --bin hgc-server
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/gdi-demo" "$(BINS)/posix-server-9p" "$@" --archive "$(BINS)/archive-server" --graphics "$(BINS)/hgc-server"

graphics: $(OUT)/shell.ustar $(OUT)/graphics.bin emulator-sdl
	"$(SDL_EMU)" run "$(OUT)/graphics.bin" 100000000 --ram-mib $(GRAPHICS_RAM_MIB) --hgc --disk-ro "$(OUT)/shell.ustar"

graphics-check: $(OUT)/shell.ustar $(OUT)/graphics.bin
	DCPU32_GRAPHICS_IMAGE="$(OUT)/graphics.bin" DCPU32_GRAPHICS_ARCHIVE="$(OUT)/shell.ustar" DCPU32_GRAPHICS_RAM_MIB=$(GRAPHICS_RAM_MIB) cargo test --locked --target-dir "$(OUT)" -p os-image --test graphics -- --ignored

.PHONY: sysmem-shared-check
sysmem-shared-check: boot-9p-binaries image-tool
	$(GUEST) build $(FLAGS) -p dcpu32-user --bin sysmem-shared-probe
	tar --format=ustar --numeric-owner --owner=0 --group=0 -C rootfs -cf "$(OUT)/sysmem-shared.ustar" etc
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/sysmem-shared-probe" "$(BINS)/posix-server-9p" "$(OUT)/sysmem-shared.bin" --archive "$(BINS)/archive-server"
	DCPU32_SHARED_IMAGE="$(OUT)/sysmem-shared.bin" DCPU32_SHARED_ARCHIVE="$(OUT)/sysmem-shared.ustar" cargo test --release --locked --target-dir "$(OUT)" -p os-image --test sysmem_shared -- --ignored

.PHONY: sysmem-check
sysmem-check: boot-9p-binaries image-tool
	$(GUEST) build $(FLAGS) -p dcpu32-user --features graphics --bin sysmem-probe --bin hgc-server
	tar --format=ustar --numeric-owner --owner=0 --group=0 -C rootfs -cf "$(OUT)/sysmem.ustar" etc
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/sysmem-probe" "$(BINS)/posix-server-9p" "$(OUT)/sysmem.bin" --archive "$(BINS)/archive-server" --graphics "$(BINS)/hgc-server"
	DCPU32_SYSMEM_IMAGE="$(OUT)/sysmem.bin" DCPU32_SYSMEM_ARCHIVE="$(OUT)/sysmem.ustar" cargo test --locked --target-dir "$(OUT)" -p os-image --test sysmem -- --ignored

.PHONY: fontations-check
fontations-check: boot-9p-binaries image-tool
	test -r "$(FONT_FILE)"
	$(GUEST) build $(FLAGS) -p dcpu32-user -p dcpu32-programs \
		--features dcpu32-programs/fontations --bin font-demo --bin hgc-server
	install -D -m 644 "$(FONT_FILE)" "$(OUT)/fontations-root/font.ttf"
	tar --format=ustar --numeric-owner --owner=0 --group=0 -cf "$(OUT)/fontations.ustar" -C rootfs etc -C "$(OUT)/fontations-root" font.ttf
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/font-demo" "$(BINS)/posix-server-9p" "$(OUT)/fontations.bin" --archive "$(BINS)/archive-server" --graphics "$(BINS)/hgc-server" --env LC_CTYPE=C.UTF-8 --arg /font.ttf --arg 'Fontations Шрифт'
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/font-demo" "$(BINS)/posix-server-9p" "$(OUT)/fontations-overlay.bin" --archive "$(BINS)/archive-server" --graphics "$(BINS)/hgc-server" --env LC_CTYPE=C.UTF-8 --arg /font.ttf --arg 'Fontations Шрифт' --arg overlay
	DCPU32_FONT_IMAGE="$(OUT)/fontations.bin" DCPU32_FONT_GPU_IMAGE="$(OUT)/fontations-overlay.bin" DCPU32_FONT_ARCHIVE="$(OUT)/fontations.ustar" cargo test --locked --release --target-dir "$(OUT)" -p os-image --test fontations -- --ignored

.PHONY: vello-check
vello-check: boot-9p-binaries image-tool
	$(GUEST) build $(FLAGS) -p dcpu32-user -p dcpu32-programs \
		--features dcpu32-programs/vello-cpu --bin vello-demo --bin hgc-server
	tar --format=ustar --numeric-owner --owner=0 --group=0 -C rootfs -cf "$(OUT)/vello.ustar" etc
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/vello-demo" "$(BINS)/posix-server-9p" "$(OUT)/vello.bin" --archive "$(BINS)/archive-server" --graphics "$(BINS)/hgc-server"
	DCPU32_VELLO_IMAGE="$(OUT)/vello.bin" DCPU32_VELLO_ARCHIVE="$(OUT)/vello.ustar" cargo test --locked --release --target-dir "$(OUT)" -p os-image --test vello -- --ignored

.PHONY: gpi gpi-check gpi-image
# The graphics profile only needs the guest client and its three servers.
gpi-image: boot-9p-binaries image-tool
	$(GUEST) build $(FLAGS) $(GRAPHICS_CLIENTS) --bin gpi-demo --bin hgc-server
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/gpi-demo" "$(BINS)/posix-server-9p" "$(OUT)/gpi.bin" --archive "$(BINS)/archive-server" --graphics "$(BINS)/hgc-server"

.PHONY: gpi-root
GPI_SPOOLER_OUT := $(OUT)/gpi-spooler
gpi-root:
	mkdir -p "$(OUT)/gpi-modules/native"
	# Keep the executable within the guest's exec image limit.
	CARGO_PROFILE_RELEASE_OPT_LEVEL=z CARGO_PROFILE_RELEASE_CODEGEN_UNITS=1 $(GUEST) build --locked --target-dir "$(GPI_SPOOLER_OUT)" --release --target $(TARGET) -p dcpu32-programs --features graphics --bin gpi-spooler
	# The native client exchanges Rust presentation spaces and device contexts with these modules.
	$(GUEST) rustc $(FLAGS) -p dcpu32-gpi --features pm-paint --example pmgpi -- -C codegen-units=1
	$(GUEST) rustc $(FLAGS) -p dcpu32-gpi --features pm-paint --example pmgre -- -C codegen-units=1
	@set -e; for pair in pmgpi:PMGPI pmgre:PMGRE; do \
	    archive="$(BINS)/examples/lib$${pair%:*}.rlib"; \
	    set -- $$(ar t "$$archive" | sed -n '/\.o$$/p'); test "$$#" -eq 1; \
	    ar p "$$archive" "$$1" > "$(OUT)/gpi-modules/native/$${pair#*:}.DLL"; \
	done
	mkdir -p "$(OUT)"
	tar --format=ustar --numeric-owner --owner=0 --group=0 -C rootfs -cf "$(OUT)/gpi.ustar" etc CONFIG.SYS
	tar --format=ustar --numeric-owner --owner=0 --group=0 -rf "$(OUT)/gpi.ustar" -C gpi/tests/fixtures ibm4201-std-line.met
	tar --format=ustar --numeric-owner --owner=0 --group=0 --mode=0755 -rf "$(OUT)/gpi.ustar" -C "$(GPI_SPOOLER_OUT)/$(TARGET)/release" gpi-spooler
	tar --format=ustar --numeric-owner --owner=0 --group=0 -rf "$(OUT)/gpi.ustar" -C "$(OUT)/gpi-modules" native
ifneq ($(strip $(GPI_FONT_DLL) $(GPI_MODULE_DIR)),)
	mkdir -p "$(OUT)/gpi-modules/OS2/DLL"
	tar --no-recursion --format=ustar --numeric-owner --owner=0 --group=0 -rf "$(OUT)/gpi.ustar" -C "$(OUT)/gpi-modules" OS2 OS2/DLL
endif
ifneq ($(GPI_FONT_DLL),)
	cp "$(GPI_FONT_DLL)" "$(OUT)/gpi-modules/OS2/DLL/FONTS.DLL"
	tar --format=ustar --numeric-owner --owner=0 --group=0 -rf "$(OUT)/gpi.ustar" -C "$(OUT)/gpi-modules" OS2/DLL/FONTS.DLL
endif
ifneq ($(GPI_MODULE_DIR),)
	tar --format=ustar --numeric-owner --owner=0 --group=0 --transform='s|^|OS2/DLL/|' -rf "$(OUT)/gpi.ustar" -C "$(GPI_MODULE_DIR)" PMGPI.DLL PMGRE.DLL
endif

gpi: gpi-image gpi-root emulator-sdl
	"$(SDL_EMU)" run "$(OUT)/gpi.bin" $(INTERACTIVE_STEPS) --ram-mib $(GRAPHICS_RAM_MIB) --hgc --disk-ro "$(OUT)/gpi.ustar"

gpi-check: gpi-image gpi-root
	DCPU32_GPI_MODULES="$(if $(GPI_MODULE_DIR),1,0)" DCPU32_GPI_FONT="$(if $(GPI_FONT_DLL),1,0)" DCPU32_GPI_IMAGE="$(OUT)/gpi.bin" DCPU32_GRAPHICS_ARCHIVE="$(OUT)/gpi.ustar" cargo test --locked --release --target-dir "$(OUT)" -p os-image --test gpi -- --ignored

.PHONY: pmwin-root pmwin-check pmwin-module-fixture
pmwin-root:
	$(GUEST) rustc $(FLAGS) -p dcpu32-win-user --example pmwin -- -C codegen-units=1
	mkdir -p "$(OUT)/pmwin-modules/native"
	@set -e; archive="$(BINS)/examples/libpmwin.rlib"; \
	    set -- $$(ar t "$$archive" | sed -n '/\.o$$/p'); test "$$#" -eq 1; \
	    ar p "$$archive" "$$1" > "$(OUT)/pmwin-modules/native/PMWIN.DLL"
	tar --format=ustar --numeric-owner --owner=0 --group=0 -cf "$(OUT)/pmwin.ustar" -C "$(OUT)/pmwin-modules" native

pmwin-module-fixture:
	mkdir -p "$(OUT)/pmwin-modules/native"
	@set -e; plugin=$$($(GUEST) --backend); llvm_bin=$$("$(LLVM_CONFIG)" --bindir); \
	    linker=$$("$(GUEST_RUSTC)" --print sysroot)/lib/rustlib/$$("$(GUEST_RUSTC)" -vV | sed -n 's/^host: //p')/bin/dcpu32-ld; \
	    LD_PRELOAD="$$plugin" "$$llvm_bin/llvm-mc" -arch=dcpu32 -triple=$(TARGET) -filetype=obj \
	        "$(ROOT)/tools/llvm-dcpu32/tests/shared-provider.s" -o "$(OUT)/pmwin-module-fixture.o"; \
	    "$$linker" -shared -soname libfixture.so --gc-sections \
	        -o "$(OUT)/pmwin-modules/native/libfixture.so" "$(OUT)/pmwin-module-fixture.o"

pmwin-check: boot-9p-binaries image-tool pmwin-root pmwin-module-fixture
	$(GUEST) build $(FLAGS) $(GRAPHICS_CLIENTS) --bin pmwin-probe --bin hgc-server
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/pmwin-probe" "$(BINS)/posix-server-9p" "$(OUT)/pmwin.bin" --archive "$(BINS)/archive-server" --graphics "$(BINS)/hgc-server"
	tar --format=ustar --numeric-owner --owner=0 --group=0 -cf "$(OUT)/pmwin-check.ustar" -C "$(OUT)/pmwin-modules" native
	tar --format=ustar --numeric-owner --owner=0 --group=0 --mode=0755 -rf "$(OUT)/pmwin-check.ustar" \
	    --transform 's|^pmwin-probe$$|native/pmwin-sync-probe|' -C "$(BINS)" pmwin-probe
	DCPU32_PMWIN_IMAGE="$(OUT)/pmwin.bin" DCPU32_PMWIN_ARCHIVE="$(OUT)/pmwin-check.ustar" cargo test --locked --release --target-dir "$(OUT)" -p os-image --test pmwin -- --ignored

PM_DESKTOP_APPS := pmexec pmfile pmcpl pmshell pmspool
PM_DESKTOP_TOOLS := gpi-spooler mv
PM_DESKTOP_OUT := $(OUT)/pm-desktop
PM_DESKTOP_ROOT := $(PM_DESKTOP_OUT)/root
PM_DESKTOP_BINS := $(PM_DESKTOP_OUT)/$(TARGET)/release

.PHONY: pm-desktop pm-desktop-gpu pm-desktop-image pm-desktop-binaries pm-desktop-check
pm-desktop-binaries:
	CARGO_PROFILE_RELEASE_OPT_LEVEL=z CARGO_PROFILE_RELEASE_CODEGEN_UNITS=1 $(GUEST) build --locked --target-dir "$(PM_DESKTOP_OUT)" --release --target $(TARGET) $(GRAPHICS_CLIENTS) --features dcpu32-programs/fontations $(addprefix --bin ,$(PM_DESKTOP_APPS) $(PM_DESKTOP_TOOLS)) --bin hgc-server

pm-desktop-image: boot-9p-binaries image-tool pm-desktop-binaries
	install -d "$(PM_DESKTOP_ROOT)/bin"
	install -m 755 $(foreach program,$(PM_DESKTOP_APPS) $(PM_DESKTOP_TOOLS),"$(PM_DESKTOP_BINS)/$(program)") "$(PM_DESKTOP_ROOT)/bin"
	tar --format=ustar --numeric-owner --owner=0 --group=0 -cf "$(PM_DESKTOP_OUT)/desktop.ustar" -C "$(PM_DESKTOP_ROOT)" bin
	tar --format=ustar --numeric-owner --owner=0 --group=0 -rf "$(PM_DESKTOP_OUT)/desktop.ustar" -C rootfs etc
	@if test -n "$(PM_SYSTEM_FONT)"; then \
	    install -D -m 644 "$(PM_SYSTEM_FONT)" "$(PM_DESKTOP_ROOT)/usr/share/fonts/pm-system.ttf" && \
	    cargo run --locked --target-dir "$(OUT)" --release -p dcpu32-gpi --features fontations --example pm-system-masks -- \
	        "$(PM_DESKTOP_ROOT)/usr/share/fonts/pm-system.ttf" "$(PM_DESKTOP_ROOT)/usr/share/fonts/pm-system.masks" && \
	    chmod 644 "$(PM_DESKTOP_ROOT)/usr/share/fonts/pm-system.masks" && \
	    tar --format=ustar --numeric-owner --owner=0 --group=0 --no-recursion -rf "$(PM_DESKTOP_OUT)/desktop.ustar" -C "$(PM_DESKTOP_ROOT)" \
	        usr usr/share usr/share/fonts usr/share/fonts/pm-system.ttf usr/share/fonts/pm-system.masks; \
	fi
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(PM_DESKTOP_BINS)/pmshell" "$(BINS)/posix-server-9p" "$(PM_DESKTOP_OUT)/desktop.bin" --archive "$(BINS)/archive-server" --graphics "$(PM_DESKTOP_BINS)/hgc-server" --env PATH=/bin --env LANG=C.UTF-8

pm-desktop: pm-desktop-image emulator-sdl
	"$(SDL_EMU)" run "$(PM_DESKTOP_OUT)/desktop.bin" $(INTERACTIVE_STEPS) --block-cache --ram-mib $(GRAPHICS_RAM_MIB) --hgc --disk-ro "$(PM_DESKTOP_OUT)/desktop.ustar"

pm-desktop-gpu: pm-desktop-image emulator-sdl
	"$(SDL_EMU)" run "$(PM_DESKTOP_OUT)/desktop.bin" $(INTERACTIVE_STEPS) --block-cache --ram-mib 64 --hgc --virtio-gpu --disk-ro "$(PM_DESKTOP_OUT)/desktop.ustar"

pm-desktop-check: pm-desktop-image
	@set -e; for program in pmfile pmcpl pmspool; do \
	    set --; if test "$$program" = pmfile; then set -- --arg /tmp; fi; \
	    "$(OUT)/release/os-image" "$(BINS)/microkernel" "$(PM_DESKTOP_BINS)/$$program" "$(BINS)/posix-server-9p" "$(PM_DESKTOP_OUT)/$$program.bin" --archive "$(BINS)/archive-server" --graphics "$(PM_DESKTOP_BINS)/hgc-server" --env PATH=/bin "$$@"; \
	done
	DCPU32_PM_DESKTOP_IMAGES="$(PM_DESKTOP_OUT)" cargo test --locked --release --target-dir "$(OUT)" -p os-image --test pm_desktop -- --ignored

.PHONY: user-window-binaries
user-window-binaries:
	$(GUEST) build $(FLAGS) $(GRAPHICS_CLIENTS) --bin user-demo --bin hgc-server

$(OUT)/user-window.bin: boot-9p-binaries user-window-binaries image-tool
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/user-demo" "$(BINS)/posix-server-9p" "$@" --archive "$(BINS)/archive-server" --graphics "$(BINS)/hgc-server"

USER_WINDOW_ARCHIVE := $(OUT)/shell.ustar
ifneq ($(strip $(USER_OEM_EXE)),)
USER_WINDOW_ARCHIVE := $(OUT)/user-window.ustar
.PHONY: $(USER_WINDOW_ARCHIVE)
$(USER_WINDOW_ARCHIVE): $(OUT)/shell.ustar
	mkdir -p "$(OUT)/user-modules/windows"
	cp "$(USER_OEM_EXE)" "$(OUT)/user-modules/windows/USER.EXE"
	cp "$<" "$@"
	tar --format=ustar --numeric-owner --owner=0 --group=0 --no-recursion -rf "$@" -C "$(OUT)/user-modules" windows windows/USER.EXE
endif

user-window: $(USER_WINDOW_ARCHIVE) $(OUT)/user-window.bin emulator-sdl
	"$(SDL_EMU)" run "$(OUT)/user-window.bin" $(INTERACTIVE_STEPS) --ram-mib $(GRAPHICS_RAM_MIB) --hgc --console --disk-ro "$(USER_WINDOW_ARCHIVE)"

user-window-check: $(USER_WINDOW_ARCHIVE) $(OUT)/user-window.bin
	DCPU32_USER_WINDOW_IMAGE="$(OUT)/user-window.bin" DCPU32_GRAPHICS_ARCHIVE="$(USER_WINDOW_ARCHIVE)" DCPU32_GRAPHICS_RAM_MIB=$(GRAPHICS_RAM_MIB) cargo test --locked --release --target-dir "$(OUT)" -p os-image --test user_window -- --ignored console_event_closes_the_window_and_user_repaints_hercules
ifneq ($(strip $(USER_OEM_EXE)),)
	DCPU32_USER_CREDITS=1 DCPU32_USER_WINDOW_IMAGE="$(OUT)/user-window.bin" DCPU32_GRAPHICS_ARCHIVE="$(USER_WINDOW_ARCHIVE)" DCPU32_GRAPHICS_RAM_MIB=$(GRAPHICS_RAM_MIB) cargo test --locked --release --target-dir "$(OUT)" -p os-image --test user_window -- --ignored console_event_closes_the_window_and_user_repaints_hercules
endif

$(OUT)/user-system-menu.bin: boot-9p-binaries user-window-binaries image-tool
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/user-demo" "$(BINS)/posix-server-9p" "$@" --archive "$(BINS)/archive-server" --graphics "$(BINS)/hgc-server" --arg --system-menu-check

user-system-menu-check: $(USER_WINDOW_ARCHIVE) $(OUT)/user-system-menu.bin
	DCPU32_USER_MENU_IMAGE="$(OUT)/user-system-menu.bin" DCPU32_GRAPHICS_ARCHIVE="$(USER_WINDOW_ARCHIVE)" DCPU32_GRAPHICS_RAM_MIB=$(GRAPHICS_RAM_MIB) cargo test --locked --release --target-dir "$(OUT)" -p os-image --test user_window -- --ignored system_menu_bitmap_survives_posix_publication_and_repaint

$(OUT)/programs.bin: boot-direct-binaries test-binaries image-tool
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/programs-probe" "$(BINS)/posix-server" "$@"

$(OUT)/programs-9p.bin: boot-9p-binaries test-binaries image-tool
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/programs-probe" "$(BINS)/posix-server-9p" "$@" --archive "$(BINS)/archive-server"

.PHONY: virtio-blk-check bench-virtio-blk
virtio-blk-check: boot-9p-binaries image-tool emulator
	$(GUEST) build $(FLAGS) -p dcpu32-user --features exfat --bin exfat-server --bin exfat-probe
	cargo build --locked --target-dir "$(OUT)" --release -p dcpu32-user --features exfat --example exfat-image
	python3 tests/virtio_blk.py "$(EMU)" "$(OUT)/release/os-image" "$(BINS)" "$(OUT)/release/examples/exfat-image"

bench-virtio-blk: WC_BENCH_FLAGS := --compare-virtio-blk
bench-wc bench-virtio-blk: boot-direct-binaries boot-9p-binaries image-tool emulator
	$(GUEST) build $(FLAGS) -p dcpu32-programs --bin programs-probe --bin sh --bin cat --bin wc
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/programs-probe" "$(BINS)/posix-server" "$(OUT)/programs.bin"
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/programs-probe" "$(BINS)/posix-server-9p" "$(OUT)/programs-9p.bin" --archive "$(BINS)/archive-server"
	python3 tests/programs.py "$(EMU)" "$(OUT)/programs.bin" "$(BINS)" --large --programs-9p-image "$(OUT)/programs-9p.bin" $(WC_BENCH_FLAGS)

shell-check: shell-image emulator test-binaries
	python3 tests/shell-quoting.py "$(EMU)" "$(BINS)" "$(OUT)/shell.bin" "$(OUT)/shell-9p.bin"
	python3 tests/shell-root.py "$(EMU)" "$(OUT)/shell.ustar" "$(OUT)/shell.bin" "$(OUT)/shell-9p.bin"
	python3 tests/trap.py "$(EMU)" "$(BINS)" "$(OUT)/shell.bin" "$(OUT)/shell-9p.bin"
	python3 tests/strings-command.py "$(EMU)" "$(OUT)/shell.bin" "$(OUT)/shell-9p.bin" "$(BINS)"
	python3 tests/dd.py "$(EMU)" "$(OUT)/shell.bin" "$(OUT)/shell-9p.bin" "$(BINS)"
	python3 tests/gencat.py "$(EMU)" "$(OUT)/shell.bin" "$(OUT)/shell-9p.bin" "$(BINS)"
	python3 tests/msgfmt.py "$(EMU)" "$(OUT)/shell.bin" "$(OUT)/shell-9p.bin" "$(BINS)"
	python3 tests/xgettext.py "$(EMU)" "$(OUT)/shell.bin" "$(OUT)/shell-9p.bin" "$(BINS)"
	python3 tests/file.py "$(EMU)" "$(OUT)/shell.bin" "$(OUT)/shell-9p.bin" "$(BINS)"
	python3 tests/ar-command.py "$(EMU)" "$(OUT)/shell.bin" "$(OUT)/shell-9p.bin" "$(BINS)"
	python3 tests/nm-command.py "$(EMU)" "$(OUT)/shell.bin" "$(OUT)/shell-9p.bin" "$(BINS)"
	python3 tests/strip-command.py "$(EMU)" "$(OUT)/shell.bin" "$(OUT)/shell-9p.bin" "$(BINS)"
	python3 tests/asa-what.py "$(EMU)" "$(OUT)/shell.bin" "$(OUT)/shell-9p.bin" "$(BINS)"
	python3 tests/pax-command.py "$(EMU)" "$(OUT)/shell.bin" "$(OUT)/shell-9p.bin" "$(BINS)"
	python3 tests/compress-command.py "$(EMU)" "$(OUT)/shell.bin" "$(OUT)/shell-9p.bin" "$(BINS)"
	python3 tests/ipcrm-command.py "$(EMU)" "$(OUT)/shell.bin" "$(OUT)/shell-9p.bin" "$(BINS)"
	python3 tests/ipcs-command.py "$(EMU)" "$(OUT)/shell.bin" "$(OUT)/shell-9p.bin" "$(BINS)"
	python3 tests/who.py "$(EMU)" "$(OUT)/shell.bin" "$(OUT)/shell-9p.bin" "$(BINS)"
	python3 tests/tabs-command.py "$(EMU)" "$(OUT)/shell.bin" "$(OUT)/shell-9p.bin" "$(BINS)"
	python3 tests/tput.py "$(EMU)" "$(OUT)/shell.bin" "$(OUT)/shell-9p.bin" "$(BINS)"
	python3 tests/fuser.py "$(EMU)" "$(OUT)/shell.bin" "$(OUT)/shell-9p.bin" "$(BINS)"
	python3 tests/bc.py "$(EMU)" "$(OUT)/shell.bin" "$(OUT)/shell-9p.bin" "$(BINS)"
	python3 tests/awk.py "$(EMU)" "$(OUT)/shell.bin" "$(OUT)/shell-9p.bin" "$(BINS)"
	python3 tests/m4.py "$(EMU)" "$(OUT)/shell.bin" "$(OUT)/shell-9p.bin" "$(BINS)"
	python3 tests/yacc.py "$(EMU)" "$(OUT)/shell.bin" "$(OUT)/shell-9p.bin" "$(BINS)"
	python3 tests/lex.py "$(EMU)" "$(OUT)/shell.bin" "$(OUT)/shell-9p.bin" "$(BINS)"
	python3 tests/more.py "$(EMU)" "$(OUT)/shell.bin" "$(OUT)/shell-9p.bin" "$(BINS)"
	python3 tests/man.py "$(EMU)" "$(OUT)/shell-9p.bin" "$(BINS)"
	python3 tests/ctags.py "$(EMU)" "$(OUT)/shell.bin" "$(OUT)/shell-9p.bin" "$(BINS)"
	python3 tests/locale-command.py "$(EMU)" "$(OUT)/shell.bin" "$(OUT)/shell-9p.bin" "$(BINS)" "$(OUT)/primary-equivalences.bin"
	python3 tests/localedef.py "$(EMU)" "$(OUT)/shell.bin" "$(OUT)/shell-9p.bin" "$(BINS)"
	python3 tests/libintl.py "$(EMU)" "$(OUT)/shell.bin" "$(OUT)/shell-9p.bin" "$(BINS)"
	python3 tests/errexit.py "$(EMU)" "$(OUT)/shell.bin" "$(OUT)/shell-9p.bin" "$(BINS)"
	python3 tests/nounset.py "$(EMU)" "$(OUT)/shell.bin" "$(OUT)/shell-9p.bin" "$(BINS)"
	python3 tests/allexport.py "$(EMU)" "$(OUT)/shell.bin" "$(OUT)/shell-9p.bin" "$(BINS)"
	python3 tests/shell-trace.py "$(EMU)" "$(OUT)/shell.bin" "$(OUT)/shell-9p.bin" "$(BINS)"
	python3 tests/noexec.py "$(EMU)" "$(OUT)/shell.bin" "$(OUT)/shell-9p.bin" "$(BINS)"
	python3 tests/nohup.py "$(EMU)" "$(OUT)/shell.bin" "$(OUT)/shell-9p.bin" "$(BINS)"
	python3 tests/csplit.py "$(EMU)" "$(OUT)/shell.bin" "$(OUT)/shell-9p.bin" "$(BINS)"
	python3 tests/logger.py "$(EMU)" "$(OUT)/shell.bin" "$(OUT)/shell-9p.bin" "$(BINS)"
	python3 tests/uuencode.py "$(EMU)" "$(OUT)/shell.bin" "$(OUT)/shell-9p.bin" "$(BINS)"
	python3 tests/sed.py "$(EMU)" "$(OUT)/shell.bin" "$(OUT)/shell-9p.bin" "$(BINS)"
	python3 tests/diff.py "$(EMU)" "$(OUT)/shell.bin" "$(OUT)/shell-9p.bin" "$(BINS)"
	python3 tests/patch.py "$(EMU)" "$(OUT)/shell.bin" "$(OUT)/shell-9p.bin" "$(BINS)"
	python3 tests/ed.py "$(EMU)" "$(OUT)/shell.bin" "$(OUT)/shell-9p.bin" "$(BINS)"
	python3 tests/pr.py "$(EMU)" "$(OUT)/shell.bin" "$(OUT)/shell-9p.bin" "$(BINS)"
	python3 tests/expr.py "$(EMU)" "$(OUT)/shell.bin" "$(OUT)/shell-9p.bin" "$(BINS)"
	python3 tests/cal.py "$(EMU)" "$(OUT)/shell.bin" "$(OUT)/shell-9p.bin" "$(BINS)"
	python3 tests/iconv.py "$(EMU)" "$(BINS)" "$(OUT)/shell.bin" "$(OUT)/shell-9p.bin"
	python3 tests/pathchk.py "$(EMU)" "$(OUT)/release/os-image" "$(BINS)"

.PHONY: tcp-check dynamic-loader-check
tcp-check: emulator
	$(GUEST) build $(FLAGS) -p dcpu32-microkernel -p dcpu32-user --bin microkernel --bin init --bin posix-server --bin posix-server-9p --bin archive-server
	$(GUEST) build $(FLAGS) -p dcpu32-net --example tcp-echo
	$(GUEST) build $(FLAGS) -p dcpu32-net --bin network-server --example network-ipc-probe --example network-posix-probe --example network-accept-probe --example network-connect-probe --example network-stream-probe --example network-udp-probe --example network-dns-probe --example network-tcp6-probe
	cargo build --locked --target-dir "$(OUT)" --release --bin os-image
	python3 tests/tcp.py "$(EMU)" "$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/init" "$(BINS)/posix-server" "$(BINS)/examples/tcp-echo"
	python3 tests/network-ipc.py "$(EMU)" "$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/examples/network-ipc-probe" "$(BINS)/network-server"
	python3 tests/network-posix.py "$(EMU)" "$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/examples/network-posix-probe" "$(BINS)/posix-server" "$(BINS)/network-server"
	python3 tests/network-posix.py "$(EMU)" "$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/examples/network-posix-probe" "$(BINS)/posix-server-9p" "$(BINS)/network-server" "$(BINS)/archive-server"
	python3 tests/network-accept.py "$(EMU)" "$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/examples/network-accept-probe" "$(BINS)/posix-server-9p" "$(BINS)/network-server" "$(BINS)/archive-server"
	python3 tests/network-connect.py "$(EMU)" "$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/examples/network-connect-probe" "$(BINS)/posix-server-9p" "$(BINS)/network-server" "$(BINS)/archive-server"
	python3 tests/network-stream.py "$(EMU)" "$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/examples/network-stream-probe" "$(BINS)/posix-server-9p" "$(BINS)/network-server" "$(BINS)/archive-server"
	python3 tests/network-udp.py "$(EMU)" "$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/examples/network-udp-probe" "$(BINS)/posix-server" "$(BINS)/network-server"
	python3 tests/network-udp.py "$(EMU)" "$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/examples/network-udp-probe" "$(BINS)/posix-server-9p" "$(BINS)/network-server" "$(BINS)/archive-server"
	python3 tests/network-dns.py "$(EMU)" "$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/examples/network-dns-probe" "$(BINS)/posix-server" "$(BINS)/network-server"
	python3 tests/network-dns.py "$(EMU)" "$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/examples/network-dns-probe" "$(BINS)/posix-server-9p" "$(BINS)/network-server" "$(BINS)/archive-server"
	python3 tests/network-dns.py --ipv6 "$(EMU)" "$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/examples/network-dns-probe" "$(BINS)/posix-server" "$(BINS)/network-server"
	python3 tests/network-dns.py --ipv6 "$(EMU)" "$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/examples/network-dns-probe" "$(BINS)/posix-server-9p" "$(BINS)/network-server" "$(BINS)/archive-server"
	python3 tests/network-dns.py --link-local "$(EMU)" "$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/examples/network-dns-probe" "$(BINS)/posix-server" "$(BINS)/network-server"
	python3 tests/network-dns.py --link-local "$(EMU)" "$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/examples/network-dns-probe" "$(BINS)/posix-server-9p" "$(BINS)/network-server" "$(BINS)/archive-server"
	python3 tests/network-tcp6.py "$(EMU)" "$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/examples/network-tcp6-probe" "$(BINS)/posix-server" "$(BINS)/network-server"
	python3 tests/network-tcp6.py "$(EMU)" "$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/examples/network-tcp6-probe" "$(BINS)/posix-server-9p" "$(BINS)/network-server" "$(BINS)/archive-server"

dynamic-loader-check: boot-9p-binaries image-tool emulator
	$(GUEST) build $(FLAGS) -p dcpu32-user --bin dynamic-loader-probe
	cargo build --manifest-path ../Cargo.toml --locked --target-dir "$(OUT)" --release -p dcpu32-rust --bin dcpu32-ld
	plugin=$$($(GUEST) --backend) && LD_PRELOAD="$$plugin" "$$("$(LLVM_CONFIG)" --bindir)/llvm-mc" -arch=dcpu32 -triple=$(TARGET) -filetype=obj "$(ROOT)/tools/llvm-dcpu32/tests/shared.s" -o "$(OUT)/dynamic-loader.o"
	"$(OUT)/release/dcpu32-ld" -shared -soname libfixture.so --gc-sections -o "$(OUT)/libfixture.so" "$(OUT)/dynamic-loader.o"
	plugin=$$($(GUEST) --backend) && LD_PRELOAD="$$plugin" "$$("$(LLVM_CONFIG)" --bindir)/llvm-mc" -arch=dcpu32 -triple=$(TARGET) -filetype=obj "$(ROOT)/tools/llvm-dcpu32/tests/shared-provider.s" -o "$(OUT)/dynamic-provider.o"
	"$(OUT)/release/dcpu32-ld" -shared -soname libprovider.so --gc-sections -o "$(OUT)/libprovider.so" "$(OUT)/dynamic-provider.o"
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/dynamic-loader-probe" "$(BINS)/posix-server-9p" "$(OUT)/dynamic-loader.bin" --archive "$(BINS)/archive-server"
	plugin=$$($(GUEST) --backend) && LD_PRELOAD="$$plugin" "$$("$(LLVM_CONFIG)" --bindir)/llvm-mc" -arch=dcpu32 -triple=$(TARGET) -filetype=obj "$(ROOT)/tools/llvm-dcpu32/tests/shared-cycle.s" -o "$(OUT)/dynamic-cycle.o"
	"$(OUT)/release/dcpu32-ld" -shared -soname libcycle.so --needed /libneeded.so --gc-sections -o "$(OUT)/libcycle_link.so" "$(OUT)/dynamic-cycle.o"
	"$(OUT)/release/dcpu32-ld" -shared -soname libneeded.so --gc-sections -o "$(OUT)/libneeded.so" "$(OUT)/dynamic-loader.o" -L "$(OUT)" -lcycle_link
	"$(OUT)/release/dcpu32-ld" -shared --gc-sections -o "$(OUT)/libbroken.so" "$(OUT)/dynamic-loader.o" "$(OUT)/libcycle_link.so" --needed missing.so
	plugin=$$($(GUEST) --backend) && LD_PRELOAD="$$plugin" "$$("$(LLVM_CONFIG)" --bindir)/llvm-mc" -arch=dcpu32 -triple=$(TARGET) -filetype=obj "$(ROOT)/tools/llvm-dcpu32/tests/shared-program.s" -o "$(OUT)/dynamic-program.o"
	"$(OUT)/release/dcpu32-ld" -shared --gc-sections -o "$(OUT)/libprogram.so" "$(OUT)/dynamic-program.o"
	"$(OUT)/release/dcpu32-ld" -shared -Bsymbolic --gc-sections -o "$(OUT)/libprogram-symbolic.so" "$(OUT)/dynamic-program.o"
	python3 tests/dynamic-loader.py "$(EMU)" "$(OUT)/dynamic-loader.bin" "$(OUT)/libfixture.so" "$(OUT)/libprovider.so" "$(OUT)/libneeded.so" "$(OUT)/libcycle_link.so" "$(OUT)/libbroken.so" "$(OUT)/libprogram.so" "$(OUT)/libprogram-symbolic.so"

check: run $(OUT)/programs.bin shell-check dynamic-loader-check tcp-check bpfprof-fixture pthread-emutls-check pthread-capacity-check
	RUST_MIN_STACK="$${RUST_MIN_STACK:-33554432}" cargo test --locked --target-dir "$(OUT)" --workspace --features dcpu32-user/exfat,dcpu32-programs/graphics,dcpu32-programs/text-extras
	python3 tests/boot-arguments.py "$(EMU)" "$(OUT)/release/os-image" "$(BINS)" "$(OUT)/shell.ustar"
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/isolation-probe" "$(BINS)/posix-server" "$(OUT)/isolation.bin"
	python3 tests/boot.py "$(EMU)" "$(OUT)/system.bin" "$(OUT)/isolation.bin"
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/init" "$(BINS)/archive-ipc-probe" "$(OUT)/archive-ipc.bin" --archive "$(BINS)/archive-server"
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/init" "$(BINS)/archive-ipc-probe" "$(OUT)/tmpfs-9p-ipc.bin" --archive "$(BINS)/tmpfs-9p-server"
	python3 tests/archive-ipc.py "$(EMU)" "$(OUT)/archive-ipc.bin" "$(OUT)/tmpfs-9p-ipc.bin"
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/archive-posix-probe" "$(BINS)/posix-server-9p" "$(OUT)/archive-posix.bin" --archive "$(BINS)/archive-server" --arg proc-probe --env PRIVATE=hidden
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/sh" "$(BINS)/posix-server-9p" "$(OUT)/archive-failed.bin" --archive "$(BINS)/init"
	python3 tests/archive-posix.py "$(EMU)" "$(OUT)/shell-9p.bin" "$(OUT)/archive-posix.bin" "$(OUT)/archive-failed.bin" "$(BINS)/cat"
	python3 tests/preemption.py "$(EMU)" "$(OUT)/system.bin"
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/clock-probe" "$(BINS)/posix-server" "$(OUT)/clock.bin"
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/clock-probe" "$(BINS)/posix-server-9p" "$(OUT)/clock-9p.bin" --archive "$(BINS)/archive-server"
	python3 tests/clock.py "$(EMU)" "$(OUT)/clock.bin" "$(OUT)/clock-9p.bin"
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/poll-probe" "$(BINS)/posix-server" "$(OUT)/poll.bin"
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/poll-probe" "$(BINS)/posix-server-9p" "$(OUT)/poll-9p.bin" --archive "$(BINS)/archive-server"
	python3 tests/poll.py "$(EMU)" "$(OUT)/poll.bin" "$(OUT)/poll-9p.bin"
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/socketpair-probe" "$(BINS)/posix-server" "$(OUT)/socketpair.bin"
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/socketpair-probe" "$(BINS)/posix-server-9p" "$(OUT)/socketpair-9p.bin" --archive "$(BINS)/archive-server"
	python3 tests/socketpair.py "$(EMU)" "$(OUT)/socketpair.bin" "$(OUT)/socketpair-9p.bin"
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/uio-probe" "$(BINS)/posix-server" "$(OUT)/uio.bin"
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/uio-probe" "$(BINS)/posix-server-9p" "$(OUT)/uio-9p.bin" --archive "$(BINS)/archive-server"
	python3 tests/uio.py "$(EMU)" "$(OUT)/uio.bin" "$(OUT)/uio-9p.bin"
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/sync-probe" "$(BINS)/posix-server" "$(OUT)/sync.bin"
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/sync-probe" "$(BINS)/posix-server-9p" "$(OUT)/sync-9p.bin" --archive "$(BINS)/archive-server"
	python3 tests/sync.py "$(EMU)" "$(OUT)/sync.bin" "$(OUT)/sync-9p.bin"
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/lock-probe" "$(BINS)/posix-server" "$(OUT)/lock.bin"
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/lock-probe" "$(BINS)/posix-server-9p" "$(OUT)/lock-9p.bin" --archive "$(BINS)/archive-server"
	python3 tests/lock.py "$(EMU)" "$(OUT)/lock.bin" "$(OUT)/lock-9p.bin"
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/signal-wait-probe" "$(BINS)/posix-server" "$(OUT)/signal-wait.bin"
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/signal-wait-probe" "$(BINS)/posix-server-9p" "$(OUT)/signal-wait-9p.bin" --archive "$(BINS)/archive-server"
	python3 tests/signal-wait.py "$(EMU)" "$(OUT)/signal-wait.bin" "$(OUT)/signal-wait-9p.bin"
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/semaphore-probe" "$(BINS)/posix-server" "$(OUT)/semaphore.bin"
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/semaphore-probe" "$(BINS)/posix-server-9p" "$(OUT)/semaphore-9p.bin" --archive "$(BINS)/archive-server"
	python3 tests/semaphore.py "$(EMU)" "$(OUT)/semaphore.bin" "$(OUT)/semaphore-9p.bin"
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/strings-probe" "$(BINS)/posix-server" "$(OUT)/strings.bin"
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/strings-probe" "$(BINS)/posix-server-9p" "$(OUT)/strings-9p.bin" --archive "$(BINS)/archive-server"
	python3 tests/strings.py "$(EMU)" "$(OUT)/strings.bin" "$(OUT)/strings-9p.bin"
	plugin=$$($(GUEST) --backend) && PLUGIN="$$plugin" LLVM_CONFIG="$(LLVM_CONFIG)" GUEST_RUSTC="$(GUEST_RUSTC)" OUT="$(OUT)" EMU="$(EMU)" user/tests/check-c-abi.sh
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/vm-probe" "$(BINS)/posix-server" "$(OUT)/vm.bin"
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/vm-probe" "$(BINS)/posix-server-9p" "$(OUT)/vm-9p.bin" --archive "$(BINS)/archive-server"
	python3 tests/vm.py "$(EMU)" "$(BINS)/vm-probe" "$(OUT)/vm.bin" "$(OUT)/vm-9p.bin"
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/read-probe" "$(BINS)/posix-server" "$(OUT)/console-read.bin"
	python3 tests/console-read.py "$(EMU)" "$(OUT)/console-read.bin"
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/terminal-probe" "$(BINS)/posix-server" "$(OUT)/terminal.bin"
	python3 tests/terminal.py "$(EMU)" "$(OUT)/terminal.bin"
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/terminal-probe" "$(BINS)/posix-server-9p" "$(OUT)/terminal-9p.bin" --archive "$(BINS)/archive-server"
	python3 tests/terminal.py "$(EMU)" "$(OUT)/terminal-9p.bin"
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/terminal-timing-probe" "$(BINS)/posix-server" "$(OUT)/terminal-timing.bin"
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/terminal-timing-probe" "$(BINS)/posix-server-9p" "$(OUT)/terminal-timing-9p.bin" --archive "$(BINS)/archive-server"
	python3 tests/terminal-timing.py "$(EMU)" "$(OUT)/terminal-timing.bin" "$(OUT)/terminal-timing-9p.bin"
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/termios-speed-probe" "$(BINS)/posix-server" "$(OUT)/termios-speed.bin"
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/termios-speed-probe" "$(BINS)/posix-server-9p" "$(OUT)/termios-speed-9p.bin" --archive "$(BINS)/archive-server"
	python3 tests/termios-speed.py "$(EMU)" "$(OUT)/termios-speed.bin" "$(OUT)/termios-speed-9p.bin"
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/foreground-probe" "$(BINS)/posix-server" "$(OUT)/foreground.bin"
	python3 tests/foreground.py "$(EMU)" "$(OUT)/foreground.bin" "$(OUT)/shell.bin"
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/foreground-probe" "$(BINS)/posix-server-9p" "$(OUT)/foreground-9p.bin" --archive "$(BINS)/archive-server"
	python3 tests/foreground.py "$(EMU)" "$(OUT)/foreground-9p.bin" "$(OUT)/shell-9p.bin"
	python3 tests/shell-jobs.py "$(EMU)" "$(OUT)/shell.bin" "$(OUT)/shell-9p.bin" "$(BINS)"
	python3 tests/bpfprof.py "$(EMU)" "$(BINS)" "$(OUT)/shell-9p.bin"
	python3 tests/time.py "$(EMU)" "$(BINS)" "$(OUT)/shell.bin" "$(OUT)/shell-9p.bin"
	python3 tests/timeout.py "$(EMU)" "$(BINS)" "$(OUT)/shell.bin" "$(OUT)/shell-9p.bin"
	python3 tests/sleep.py "$(EMU)" "$(BINS)" "$(OUT)/shell.bin" "$(OUT)/shell-9p.bin"
	python3 tests/kill.py "$(EMU)" "$(BINS)" "$(OUT)/shell.bin" "$(OUT)/shell-9p.bin"
	python3 tests/command.py "$(EMU)" "$(BINS)" "$(OUT)/shell.bin" "$(OUT)/shell-9p.bin"
	python3 tests/env.py "$(EMU)" "$(BINS)" "$(OUT)/shell.bin" "$(OUT)/shell-9p.bin"
	python3 tests/xargs.py "$(EMU)" "$(BINS)" "$(OUT)/shell.bin" "$(OUT)/shell-9p.bin"
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/file-probe" "$(BINS)/posix-server" "$(OUT)/file-io.bin"
	python3 tests/file-io.py "$(EMU)" "$(OUT)/file-io.bin"
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/file-probe" "$(BINS)/posix-server-9p" "$(OUT)/file-io-9p.bin" --archive "$(BINS)/archive-server"
	python3 tests/file-io.py "$(EMU)" "$(OUT)/file-io-9p.bin"
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/tmpfs-probe" "$(BINS)/posix-server" "$(OUT)/tmpfs.bin"
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/tmpfs-probe" "$(BINS)/posix-server-9p" "$(OUT)/tmpfs-posix-9p.bin" --archive "$(BINS)/archive-server"
	python3 tests/tmpfs.py "$(EMU)" "$(OUT)/tmpfs.bin" "$(OUT)/tmpfs-posix-9p.bin"
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/multi-probe" "$(BINS)/posix-server" "$(OUT)/multi-client.bin" "$(BINS)/multi-probe"
	python3 tests/multi-client.py "$(EMU)" "$(OUT)/multi-client.bin"
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/fork-probe" "$(BINS)/posix-server" "$(OUT)/fork.bin"
	python3 tests/fork.py "$(EMU)" "$(OUT)/fork.bin"
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/fork-probe" "$(BINS)/posix-server-9p" "$(OUT)/fork-9p.bin" --archive "$(BINS)/archive-server"
	python3 tests/fork.py "$(EMU)" "$(OUT)/fork-9p.bin"
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/shm-probe" "$(BINS)/posix-server" "$(OUT)/shm.bin"
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/shm-probe" "$(BINS)/posix-server-9p" "$(OUT)/shm-9p.bin" --archive "$(BINS)/archive-server"
	python3 tests/shm.py "$(EMU)" "$(BINS)/shm-probe" "$(OUT)/shm.bin" "$(OUT)/shm-9p.bin"
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/exec-probe" "$(BINS)/posix-server" "$(OUT)/exec.bin"
	python3 tests/exec.py "$(EMU)" "$(OUT)/exec.bin" "$(BINS)/exec-target"
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/exec-probe" "$(BINS)/posix-server-9p" "$(OUT)/exec-9p.bin" --archive "$(BINS)/archive-server"
	python3 tests/exec.py "$(EMU)" "$(OUT)/exec-9p.bin" "$(BINS)/exec-target"
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/exec-search-probe" "$(BINS)/posix-server" "$(OUT)/exec-search.bin"
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/exec-search-probe" "$(BINS)/posix-server-9p" "$(OUT)/exec-search-9p.bin" --archive "$(BINS)/archive-server"
	python3 tests/exec-search.py "$(EMU)" "$(BINS)/exec-search-probe" "$(BINS)/sh" "$(OUT)/exec-search.bin" "$(OUT)/exec-search-9p.bin"
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/spawn-probe" "$(BINS)/posix-server" "$(OUT)/spawn.bin"
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/spawn-probe" "$(BINS)/posix-server-9p" "$(OUT)/spawn-9p.bin" --archive "$(BINS)/archive-server"
	python3 tests/spawn.py "$(EMU)" "$(BINS)/spawn-probe" "$(OUT)/spawn.bin" "$(OUT)/spawn-9p.bin"
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/stdio-probe" "$(BINS)/posix-server" "$(OUT)/stdio.bin"
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/stdio-probe" "$(BINS)/posix-server-9p" "$(OUT)/stdio-9p.bin" --archive "$(BINS)/archive-server"
	python3 tests/stdio.py "$(EMU)" "$(OUT)/shell.ustar" "$(OUT)/stdio.bin" "$(OUT)/stdio-9p.bin"
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/pipe-probe" "$(BINS)/posix-server" "$(OUT)/pipe.bin"
	python3 tests/pipe.py "$(EMU)" "$(OUT)/pipe.bin"
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/pipe-probe" "$(BINS)/posix-server-9p" "$(OUT)/pipe-9p.bin" --archive "$(BINS)/archive-server"
	python3 tests/pipe.py "$(EMU)" "$(OUT)/pipe-9p.bin"
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/fifo-probe" "$(BINS)/posix-server" "$(OUT)/fifo.bin"
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/fifo-probe" "$(BINS)/posix-server-9p" "$(OUT)/fifo-9p.bin" --archive "$(BINS)/archive-server"
	python3 tests/fifo.py "$(EMU)" "$(OUT)/fifo.bin" "$(OUT)/fifo-9p.bin"
	python3 tests/ls.py "$(EMU)" "$(OUT)/shell.bin" "$(OUT)/shell-9p.bin" "$(BINS)/ls"
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/df" "$(BINS)/posix-server-9p" "$(OUT)/df-recovery.bin" --archive "$(BINS)/init" --arg -P
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/df" "$(BINS)/posix-server-9p" "$(OUT)/df-device.bin" --archive "$(BINS)/init" --arg -P --arg /dev/null
	python3 tests/df.py "$(EMU)" "$(OUT)/shell.bin" "$(OUT)/shell-9p.bin" "$(BINS)/df" "$(BINS)/echo" "$(OUT)/df-recovery.bin" "$(OUT)/df-device.bin"
	python3 tests/du.py "$(EMU)" "$(OUT)/shell.bin" "$(OUT)/shell-9p.bin" "$(BINS)/du" "$(BINS)/echo" "$(BINS)/ln" "$(BINS)/mkdir"
	python3 tests/cksum.py "$(EMU)" "$(OUT)/shell.bin" "$(OUT)/shell-9p.bin" "$(BINS)/cksum" "$(BINS)/cat" "$(BINS)/echo"
	python3 tests/make.py "$(EMU)" "$(OUT)/shell.bin" "$(OUT)/shell-9p.bin" "$(BINS)/make" "$(BINS)/sh" "$(BINS)/cat" "$(BINS)/touch" "$(BINS)/echo" "$(BINS)/cp" "$(BINS)/chmod" "$(BINS)/ar" "$(BINS)/printf" "$(BINS)/mkdir" "$(BINS)/sccs" "$(BINS)/cmp" "$(BINS)/pr" "$(BINS)/mkfifo"
	python3 tests/cmp.py "$(EMU)" "$(OUT)/shell.bin" "$(OUT)/shell-9p.bin" "$(BINS)"
	python3 tests/realpath.py "$(EMU)" "$(OUT)/shell.bin" "$(OUT)/shell-9p.bin" "$(BINS)/realpath" "$(BINS)/echo" "$(BINS)/ln" "$(BINS)/mkdir"
	python3 tests/readlink.py "$(EMU)" "$(OUT)/shell.bin" "$(OUT)/shell-9p.bin" "$(BINS)/readlink" "$(BINS)/echo" "$(BINS)/ln" "$(BINS)/mkdir"
	python3 tests/ownership.py "$(EMU)" "$(BINS)" "$(OUT)/shell.bin" "$(OUT)/shell-9p.bin"
	python3 tests/chmod.py "$(EMU)" "$(BINS)" "$(OUT)/shell.bin" "$(OUT)/shell-9p.bin"
	python3 tests/tee.py "$(EMU)" "$(OUT)/shell.bin" "$(OUT)/shell-9p.bin" "$(BINS)"
	python3 tests/wc.py "$(EMU)" "$(OUT)/shell.bin" "$(OUT)/shell-9p.bin" "$(BINS)"
	python3 tests/head.py "$(EMU)" "$(OUT)/shell.bin" "$(OUT)/shell-9p.bin" "$(BINS)"
	python3 tests/cut.py "$(EMU)" "$(OUT)/shell.bin" "$(OUT)/shell-9p.bin" "$(BINS)"
	python3 tests/tsort.py "$(EMU)" "$(OUT)/shell.bin" "$(OUT)/shell-9p.bin" "$(BINS)"
	python3 tests/uniq.py "$(EMU)" "$(OUT)/shell.bin" "$(OUT)/shell-9p.bin" "$(BINS)"
	python3 tests/sort.py "$(EMU)" "$(OUT)/shell.bin" "$(OUT)/shell-9p.bin" "$(BINS)"
	python3 tests/tail.py "$(EMU)" "$(OUT)/shell.bin" "$(OUT)/shell-9p.bin" "$(BINS)/tail" "$(BINS)"
	python3 tests/find.py "$(EMU)" "$(OUT)/shell.bin" "$(OUT)/shell-9p.bin" "$(BINS)/find"
	python3 tests/cp-link.py "$(EMU)" "$(OUT)/shell.bin" "$(OUT)/shell-9p.bin" "$(BINS)"
	python3 tests/programs.py "$(EMU)" "$(OUT)/programs.bin" "$(BINS)" --shell-image "$(OUT)/shell.bin" --shell-9p-image "$(OUT)/shell-9p.bin"

c-runtime:
	$(GUEST) build $(FLAGS) -p dcpu32-user --example dcpu32crt --example dcpu32c

$(OUT)/guest-c/pthread-capacity.o: user/tests/pthread-capacity.c $(GUEST_C_TOOLCHAIN) Makefile arch/dcpu32/build.mk
	$(compile-guest-c)

-include $(OUT)/guest-c/pthread-capacity.o.d

.PHONY: pthread-capacity-check
pthread-capacity-check: $(OUT)/guest-c/pthread-capacity.o c-runtime boot-direct-binaries boot-9p-binaries image-tool emulator
	"$$(sed -n '3p' "$(GUEST_C_TOOLCHAIN)")" --gc-sections -o "$(OUT)/pthread-capacity.elf" "$<" "$(BINS)/examples/libdcpu32c.a"
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(OUT)/pthread-capacity.elf" "$(BINS)/posix-server" "$(OUT)/pthread-capacity.bin"
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(OUT)/pthread-capacity.elf" "$(BINS)/posix-server-9p" "$(OUT)/pthread-capacity-9p.bin" --archive "$(BINS)/archive-server"
	@set -e; for image in "$(OUT)/pthread-capacity.bin" "$(OUT)/pthread-capacity-9p.bin"; do \
	    "$(EMU)" run "$$image" 125000000 --ram-mib 32 >"$$image.out" 2>"$$image.status"; \
	    cat "$$image.out" "$$image.status"; \
	    grep -qx 'pthread-capacity: 64 threads ok' "$$image.out"; \
	    grep -q '^Halted .*cause=0x1 ' "$$image.status"; \
	done

$(OUT)/guest-c/pthread-emutls.o $(OUT)/guest-c/pthread-emutls-dynamic.o: $(OUT)/guest-c/%.o: user/tests/%.c $(GUEST_C_TOOLCHAIN) Makefile arch/dcpu32/build.mk
	$(call compile-guest-c,-emulated-tls)

$(OUT)/guest-c/pthread-emutls-module.o: user/tests/pthread-emutls-module.c $(GUEST_C_TOOLCHAIN) Makefile arch/dcpu32/build.mk
	$(call compile-guest-c,-emulated-tls -code-model=large)

$(OUT)/guest-c/pthread-emutls-rust.o: user/tests/pthread-emutls-rust.rs $(GUEST_RUSTC) $(GUEST_C_TOOLCHAIN) Makefile arch/dcpu32/build.mk
	DCPU32_LLVM_PLUGIN="$$(sed -n '2p' "$(GUEST_C_TOOLCHAIN)")" "$(GUEST_RUSTC)" \
	    --target $(TARGET) --edition 2021 --crate-type lib -C opt-level=2 --emit=obj "$<" -o "$@"

-include $(addprefix $(OUT)/guest-c/,$(addsuffix .o.d,pthread-emutls pthread-emutls-dynamic pthread-emutls-module))

.PHONY: pthread-emutls-check
pthread-emutls-check: $(addprefix $(OUT)/guest-c/,$(addsuffix .o,pthread-emutls pthread-emutls-rust pthread-emutls-dynamic pthread-emutls-module)) c-runtime boot-direct-binaries boot-9p-binaries image-tool emulator
	"$$(sed -n '3p' "$(GUEST_C_TOOLCHAIN)")" --gc-sections -o "$(OUT)/pthread-emutls.elf" "$<" "$(OUT)/guest-c/pthread-emutls-rust.o" "$(BINS)/examples/libdcpu32c.a"
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(OUT)/pthread-emutls.elf" "$(BINS)/posix-server" "$(OUT)/pthread-emutls.bin"
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(OUT)/pthread-emutls.elf" "$(BINS)/posix-server-9p" "$(OUT)/pthread-emutls-9p.bin" --archive "$(BINS)/archive-server"
	@set -e; for image in "$(OUT)/pthread-emutls.bin" "$(OUT)/pthread-emutls-9p.bin"; do \
	    "$(EMU)" run "$$image" 10000000 --ram-mib 32 >"$$image.out" 2>"$$image.status"; \
	    cat "$$image.out" "$$image.status"; \
	    grep -qx 'pthread-emutls: ok' "$$image.out"; \
	    grep -q '^Halted .*cause=0x1 ' "$$image.status"; \
	done
	"$$(sed -n '3p' "$(GUEST_C_TOOLCHAIN)")" -shared -soname libemutls.so --gc-sections -o "$(OUT)/libemutls.so" "$(OUT)/guest-c/pthread-emutls-module.o"
	"$$(sed -n '3p' "$(GUEST_C_TOOLCHAIN)")" --export-dynamic-symbol=__emutls_v.shared_value --gc-sections -o "$(OUT)/pthread-emutls-dynamic.elf" "$(OUT)/guest-c/pthread-emutls-dynamic.o" "$(BINS)/examples/libdcpu32c.a"
	tar --format=ustar --numeric-owner --owner=0 --group=0 -cf "$(OUT)/pthread-emutls.ustar" -C "$(OUT)" libemutls.so
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(OUT)/pthread-emutls-dynamic.elf" "$(BINS)/posix-server-9p" "$(OUT)/pthread-emutls-dynamic.bin" --archive "$(BINS)/archive-server"
	"$(EMU)" run "$(OUT)/pthread-emutls-dynamic.bin" 15000000 --ram-mib 32 --disk-ro "$(OUT)/pthread-emutls.ustar" >"$(OUT)/pthread-emutls-dynamic.out" 2>"$(OUT)/pthread-emutls-dynamic.status"
	cat "$(OUT)/pthread-emutls-dynamic.out" "$(OUT)/pthread-emutls-dynamic.status"
	grep -qx 'pthread-emutls-dynamic: ok' "$(OUT)/pthread-emutls-dynamic.out"
	grep -q '^Halted .*cause=0x1 ' "$(OUT)/pthread-emutls-dynamic.status"

.PHONY: curses-check
curses-check: c-runtime boot-9p-binaries image-tool emulator
	@set -e; \
	    llvm_bin=$$("$(LLVM_CONFIG)" --bindir); \
	    plugin=$$($(GUEST) --backend); \
	    linker=$$("$(GUEST_RUSTC)" --print sysroot)/lib/rustlib/$$("$(GUEST_RUSTC)" -vV | sed -n 's/^host: //p')/bin/dcpu32-ld; \
	    "$$llvm_bin/clang" -target armv7-unknown-none-eabi -ffreestanding -fno-builtin -nostdinc -Iuser/include -std=c17 -Wall -Werror -O1 -S -emit-llvm user/tests/curses.c -o "$(OUT)/curses-frontend.ll"; \
	    sed -E 's/^target datalayout = .*/target datalayout = "e-m:e-p:32:32-i64:64-n32-S128"/; s/ "target-(cpu|features)"="[^"]*"//g' "$(OUT)/curses-frontend.ll" > "$(OUT)/curses.ll"; \
	    LD_PRELOAD="$$plugin" "$$llvm_bin/llc" -march=dcpu32 -mtriple=$(TARGET) -filetype=obj "$(OUT)/curses.ll" -o "$(OUT)/curses.o"; \
	    "$$linker" --gc-sections -o "$(OUT)/curses-probe" "$(OUT)/curses.o" "$(BINS)/examples/libdcpu32c.a"
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(OUT)/curses-probe" "$(BINS)/posix-server-9p" "$(OUT)/curses.bin" --archive "$(BINS)/archive-server"
	python3 tests/curses.py "$(EMU)" "$(OUT)/curses.bin"

.PHONY: virtio-media-image virtio-media-check virtio-media-sdl-check
virtio-media-image: boot-9p-binaries image-tool
	$(GUEST) build $(FLAGS) -p dcpu32-user --features graphics --bin hgc-server --bin virtio-media-probe
	tar --format=ustar --numeric-owner --owner=0 --group=0 -C rootfs -cf "$(OUT)/virtio-media.ustar" etc
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/virtio-media-probe" "$(BINS)/posix-server-9p" "$(OUT)/virtio-media.bin" --archive "$(BINS)/archive-server" --graphics "$(BINS)/hgc-server"

virtio-media-check: virtio-media-image
	DCPU32_MEDIA_IMAGE="$(OUT)/virtio-media.bin" DCPU32_MEDIA_ARCHIVE="$(OUT)/virtio-media.ustar" cargo test --release --locked --target-dir "$(OUT)" -p os-image --test virtio_media -- --ignored --nocapture

virtio-media-sdl-check: virtio-media-image
	SDL_VIDEO_DRIVER=dummy SDL_RENDER_DRIVER=software SDL_AUDIO_DRIVER=dummy DCPU32_MEDIA_IMAGE="$(OUT)/virtio-media.bin" DCPU32_MEDIA_ARCHIVE="$(OUT)/virtio-media.ustar" cargo test --manifest-path ../Cargo.toml --release --locked --target-dir "$(SDL_OUT)" -p dcpu32 --features sdl3 --bin dcpu32 sdl_window_input_and_audio_stream_with_real_guest -- --ignored

.PHONY: virtio-gpu-image virtio-gpu-check virtio-gpu
virtio-gpu-image: boot-9p-binaries image-tool
	$(GUEST) build $(FLAGS) -p dcpu32-user --features graphics --bin hgc-server --bin virtio-gpu-demo
	tar --format=ustar --numeric-owner --owner=0 --group=0 -C rootfs -cf "$(OUT)/virtio-gpu.ustar" etc
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/virtio-gpu-demo" "$(BINS)/posix-server-9p" "$(OUT)/virtio-gpu.bin" --archive "$(BINS)/archive-server" --graphics "$(BINS)/hgc-server"

virtio-gpu-check: virtio-gpu-image
	DCPU32_GPU_IMAGE="$(OUT)/virtio-gpu.bin" DCPU32_GPU_ARCHIVE="$(OUT)/virtio-gpu.ustar" cargo test --release --locked --target-dir "$(OUT)" -p os-image --test virtio_gpu -- --ignored --nocapture

virtio-gpu: virtio-gpu-image emulator-sdl
	"$(SDL_EMU)" run "$(OUT)/virtio-gpu.bin" $(INTERACTIVE_STEPS) --ram-mib 64 --virtio-gpu --disk-ro "$(OUT)/virtio-gpu.ustar"

.PHONY: virtio-net-check
virtio-net-check: boot-9p-binaries image-tool emulator
	$(GUEST) build $(FLAGS) -p dcpu32-net --bin network-server --example network-udp-probe
	python3 tests/network-udp.py "$(EMU)" "$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/examples/network-udp-probe" "$(BINS)/posix-server-9p" "$(BINS)/network-server" "$(BINS)/archive-server" --virtio-net

.PHONY: virtio-9p-check
virtio-9p-check: boot-9p-binaries image-tool emulator
	$(GUEST) build $(FLAGS) -p dcpu32-user --bin virtio-9p-probe
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/virtio-9p-probe" "$(BINS)/posix-server-9p" "$(OUT)/virtio-9p.bin" --archive "$(BINS)/archive-server"
	tar --format=ustar --numeric-owner --owner=0 --group=0 -C rootfs -cf "$(OUT)/virtio-9p.ustar" etc
	python3 tests/virtio-9p.py "$(EMU)" "$(OUT)/virtio-9p.bin" "$(OUT)/virtio-9p.ustar"

LINUX_PROBES := bpf events file process inotify capability seccomp uring cgroup
LINUX_CHECKS := $(addprefix linux-,$(addsuffix -check,$(LINUX_PROBES)))
.PHONY: bpfprof-check bpfprof-fixture
bpfprof-fixture:
	cargo build --manifest-path ../Cargo.toml --release --locked -p dcpu32-rust --bin dcpu32-ld
	DCPU32_RUNTIME="$$("$(GUEST_RUSTC)" --print target-libdir)/../bin/dcpu32-runtime.o" \
		$(GUEST) rustc $(FLAGS) -p dcpu32-programs --example profile-hot -- -C linker="$(ROOT)/target/release/dcpu32-ld" -C strip=none -C link-arg=--profile-symbols
	DCPU32_RUNTIME="$$("$(GUEST_RUSTC)" --print target-libdir)/../bin/dcpu32-runtime.o" \
		$(GUEST) rustc $(FLAGS) -p dcpu32-programs --example profile-latency -- -C linker="$(ROOT)/target/release/dcpu32-ld" -C strip=none -C link-arg=--profile-symbols

.PHONY: bpfprof-symbols-fixture
bpfprof-symbols-fixture:
	cargo build --manifest-path ../Cargo.toml --release --locked -p dcpu32-rust --bin dcpu32-ld
	DCPU32_LLVM_PLUGIN="$$($(GUEST) --backend)" "$(GUEST_RUSTC)" --target $(TARGET) --edition 2021 --crate-type lib --emit=obj -C panic=abort -C opt-level=s -C debuginfo=2 -C force-frame-pointers=yes tests/profile-library.rs -o "$(OUT)/profile-library.o"
	"$(ROOT)/target/release/dcpu32-ld" --shared --gc-sections --profile-symbols -o "$(OUT)/libhot.so" "$(OUT)/profile-library.o"
	DCPU32_RUNTIME="$$("$(GUEST_RUSTC)" --print target-libdir)/../bin/dcpu32-runtime.o" \
		$(GUEST) rustc $(FLAGS) -p dcpu32-programs --example profile-library -- -C linker="$(ROOT)/target/release/dcpu32-ld" -C strip=none -C link-arg=--profile-symbols

bpfprof-check: boot-9p-binaries image-tool emulator bpfprof-fixture bpfprof-symbols-fixture
	rustc --edition 2021 --test tests/bpfprof-options.rs -o "$(OUT)/bpfprof-options-test"
	"$(OUT)/bpfprof-options-test"
	rustc --edition 2021 --test tests/bpfprof-unwind.rs -o "$(OUT)/bpfprof-unwind-test"
	"$(OUT)/bpfprof-unwind-test"
	$(GUEST) build $(FLAGS) -p dcpu32-programs --bin bpfprof --bin sh --bin cat --bin echo
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/sh" "$(BINS)/posix-server-9p" "$(OUT)/bpfprof.bin" --archive "$(BINS)/archive-server" --env HOME=/root
	python3 tests/bpfprof.py "$(EMU)" "$(BINS)" "$(OUT)/bpfprof.bin"
	python3 tests/bpfprof-symbols.py "$(EMU)" "$(BINS)" "$(OUT)/bpfprof.bin" "$(OUT)/libhot.so"

linux-bpf-check: marker := Linux eBPF ok
linux-seccomp-check: marker := Linux seccomp ok
linux-capability-check: marker := Linux capabilities ok
linux-events-check: marker := linux events ok
linux-inotify-check: marker := Linux inotify ok
linux-uring-check: marker := Linux io_uring ok
linux-cgroup-check: marker := Linux cgroups ok
linux-file-check: marker := Linux file interfaces ok
linux-process-check: marker := Linux futex clone pidfd ok

.PHONY: linux-check $(LINUX_CHECKS)
linux-check: $(LINUX_CHECKS)

$(LINUX_CHECKS): linux-%-check: boot-9p-binaries image-tool emulator
	$(GUEST) build $(FLAGS) -p dcpu32-user --bin linux-$*-probe
	tar --format=ustar --numeric-owner --owner=0 --group=0 -C rootfs -cf "$(OUT)/linux-$*.ustar" etc
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/linux-$*-probe" "$(BINS)/posix-server-9p" "$(OUT)/linux-$*.bin" --archive "$(BINS)/archive-server"
	"$(EMU)" run "$(OUT)/linux-$*.bin" 90000000 --ram-mib 64 --console --disk-ro "$(OUT)/linux-$*.ustar" < /dev/null > "$(OUT)/linux-$*.log"
	grep -Fx '$(marker)' "$(OUT)/linux-$*.log"
	$(if $(filter seccomp,$*),grep -Ex 'seccomp audit tid=[0-9]+ syscall=36 dropped=0' "$(OUT)/linux-$*.log")

.PHONY: linux-netlink-check
linux-check: linux-netlink-check
linux-netlink-check: boot-9p-binaries image-tool emulator
	$(GUEST) build $(FLAGS) -p dcpu32-net --bin network-server --example network-route-probe
	tar --format=ustar --numeric-owner --owner=0 --group=0 -C rootfs -cf "$(OUT)/linux-route.ustar" etc
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/examples/network-route-probe" "$(BINS)/posix-server-9p" "$(OUT)/linux-route.bin" --archive "$(BINS)/archive-server" --network-service "$(BINS)/network-server"
	"$(EMU)" run "$(OUT)/linux-route.bin" 90000000 --ram-mib 64 --console --disk-ro "$(OUT)/linux-route.ustar" --ethernet 127.0.0.1:0 127.0.0.1:9 < /dev/null > "$(OUT)/linux-route.log"
	grep -Fx 'Linux route netlink ok' "$(OUT)/linux-route.log"

.PHONY: linux-proc-check
linux-check: linux-proc-check
linux-proc-check: boot-9p-binaries image-tool emulator
	$(GUEST) build $(FLAGS) -p dcpu32-user --bin linux-proc-probe
	tar --format=ustar --mode=0755 --numeric-owner --owner=0 --group=0 -cf "$(OUT)/linux-proc.ustar" -C "$(BINS)" linux-proc-probe
	tar --format=ustar --mode=6755 --numeric-owner --owner=1234 --group=2345 --transform='s/linux-proc-probe/setid-probe/' -rf "$(OUT)/linux-proc.ustar" -C "$(BINS)" linux-proc-probe
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/linux-proc-probe" "$(BINS)/posix-server-9p" "$(OUT)/linux-proc.bin" --archive "$(BINS)/archive-server"
	"$(EMU)" run "$(OUT)/linux-proc.bin" 90000000 --ram-mib 64 --console --disk-ro "$(OUT)/linux-proc.ustar" < /dev/null > "$(OUT)/linux-proc.log"
	grep -Fx 'Linux proc fd and exe ok' "$(OUT)/linux-proc.log"

.PHONY: check-std
STD_OUT := $(ROOT)/target/guest-std
check-std: boot-9p-binaries image-tool emulator
	tar --format=ustar --numeric-owner --owner=0 --group=0 -C rootfs -cf "$(STD_OUT)/std.ustar" etc
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(STD_OUT)/$(TARGET)-probe" "$(BINS)/posix-server-9p" "$(STD_OUT)/std.bin" --archive "$(BINS)/archive-server"
	"$(EMU)" run "$(STD_OUT)/std.bin" 40000000 --ram-mib 40 --console --disk-ro "$(STD_OUT)/std.ustar" </dev/null >"$(STD_OUT)/uart" 2>&1
	grep -Fx 'guest std ok' "$(STD_OUT)/uart"

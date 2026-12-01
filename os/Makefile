ROOT := $(abspath ..)
OUT := $(ROOT)/target/os
TARGET := dcpu32-unknown-none-elf
BINS := $(OUT)/$(TARGET)/release
GUEST_RUSTC ?= $(ROOT)/target/rustc-dcpu32/x86_64-unknown-linux-gnu/stage1/bin/rustc
LLVM_CONFIG ?= llvm-config
EMU := $(ROOT)/target/release/dcpu32
GUEST = RUSTC="$(GUEST_RUSTC)" LLVM_CONFIG="$(LLVM_CONFIG)" cargo
FLAGS := --locked --target-dir "$(OUT)" --release --target $(TARGET)
GRAPHICS_RAM_MIB := 40
INTERACTIVE_STEPS := 18446744073709551615

.PHONY: image run check shell-image shell shell-9p shell-direct exfat-image exfat-check graphics graphics-check user-window user-window-check bench-wc c-runtime
image:
	$(GUEST) build $(FLAGS) -p dcpu32-microkernel -p dcpu32-user --bins
	$(GUEST) build $(FLAGS) -p dcpu32-programs --bins
	cargo build --locked --target-dir "$(OUT)" --release --bin os-image
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/init" "$(BINS)/posix-server" "$(OUT)/system.bin"

run: image
	cargo build --manifest-path ../Cargo.toml --release --locked -p dcpu32
	"$(EMU)" run "$(OUT)/system.bin" 500000 --ram-mib 16

$(OUT)/shell.bin: image
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/sh" "$(BINS)/posix-server" "$@"

$(OUT)/shell-9p.bin: image
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/sh" "$(BINS)/posix-server-9p" "$@" --archive "$(BINS)/archive-server"

shell-image: $(OUT)/shell-9p.bin $(OUT)/shell.bin $(OUT)/shell.ustar

$(OUT)/shell.ustar: image
	install -d "$(OUT)/shell-root/bin"
	install -m 755 "$(BINS)/sh" "$(BINS)/cat" "$(BINS)/wc" "$(BINS)/unlink" "$(BINS)/touch" "$(BINS)/date" "$(BINS)/time" "$(BINS)/nice" "$(BINS)/renice" "$(BINS)/id" "$(BINS)/ps" "$(BINS)/getconf" "$(BINS)/tty" "$(BINS)/stty" "$(BINS)/chmod" "$(OUT)/shell-root/bin"
	install -m 755 "$(BINS)/test" "$(OUT)/shell-root/bin/test"
	install -m 755 "$(BINS)/test" "$(OUT)/shell-root/bin/["
	install -m 755 "$(BINS)/mkdir" "$(BINS)/rmdir" "$(BINS)/ln" "$(BINS)/rm" "$(BINS)/cp" "$(BINS)/mv" "$(BINS)/printf" "$(BINS)/mkfifo" "$(OUT)/shell-root/bin"
	install -m 755 "$(BINS)/ls" "$(BINS)/find" "$(OUT)/shell-root/bin"
	tar --format=ustar --no-recursion -C "$(OUT)/shell-root" -cf "$@" bin bin/sh bin/cat bin/wc bin/unlink bin/touch bin/date bin/time bin/nice bin/renice bin/id bin/ps bin/getconf bin/tty bin/stty bin/test "bin/[" bin/chmod bin/mkdir bin/rmdir bin/ln bin/rm bin/cp bin/mv bin/printf bin/mkfifo bin/ls bin/find

shell: $(OUT)/shell-9p.bin $(OUT)/shell.ustar
	cargo build --manifest-path ../Cargo.toml --release --locked -p dcpu32
	"$(EMU)" run "$(OUT)/shell-9p.bin" $(INTERACTIVE_STEPS) --ram-mib 16 --console --disk-ro "$(OUT)/shell.ustar"

shell-9p: shell

shell-direct: $(OUT)/shell.bin $(OUT)/shell.ustar
	cargo build --manifest-path ../Cargo.toml --release --locked -p dcpu32
	"$(EMU)" run "$(OUT)/shell.bin" $(INTERACTIVE_STEPS) --ram-mib 16 --console --disk-ro "$(OUT)/shell.ustar"

exfat-image:
	$(GUEST) build $(FLAGS) -p dcpu32-microkernel -p dcpu32-user -p dcpu32-programs \
		--bin microkernel --bin posix-server-9p --bin exfat-server --bin exfat-probe --bin sh --bin cat
	cargo build --locked --target-dir "$(OUT)" --release --bin os-image
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/sh" "$(BINS)/posix-server-9p" "$(OUT)/shell-exfat.bin" --archive "$(BINS)/exfat-server"

exfat-check: exfat-image
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/sh" "$(BINS)/posix-server-9p" "$(OUT)/shell-exfat-mount.bin" --archive "$(BINS)/exfat-server" --mount-at /storage/data
	cargo build --manifest-path ../Cargo.toml --release --locked -p dcpu32
	cargo build --locked --target-dir "$(OUT)" --release -p dcpu32-user --example exfat-image
	python3 tests/exfat.py "$(EMU)" "$(OUT)/shell-exfat.bin" "$(BINS)/cat" "$(BINS)/exfat-probe" "$(OUT)/shell-exfat-mount.bin" "$(OUT)/release/examples/exfat-image"

$(OUT)/graphics.bin: image
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/gdi-demo" "$(BINS)/posix-server-9p" "$@" --archive "$(BINS)/archive-server" --graphics "$(BINS)/hgc-server"

graphics: $(OUT)/shell.ustar $(OUT)/graphics.bin
	cargo build --manifest-path ../Cargo.toml --release --locked -p dcpu32 --features sdl3
	"$(EMU)" run "$(OUT)/graphics.bin" 46000000 --ram-mib $(GRAPHICS_RAM_MIB) --hgc --disk-ro "$(OUT)/shell.ustar"

graphics-check: $(OUT)/shell.ustar $(OUT)/graphics.bin
	DCPU32_GRAPHICS_IMAGE="$(OUT)/graphics.bin" DCPU32_GRAPHICS_ARCHIVE="$(OUT)/shell.ustar" DCPU32_GRAPHICS_RAM_MIB=$(GRAPHICS_RAM_MIB) cargo test --locked --target-dir "$(OUT)" -p os-image --test graphics -- --ignored

$(OUT)/user-window.bin: image
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/user-demo" "$(BINS)/posix-server-9p" "$@" --archive "$(BINS)/archive-server" --graphics "$(BINS)/hgc-server"

user-window: $(OUT)/shell.ustar $(OUT)/user-window.bin
	cargo build --manifest-path ../Cargo.toml --release --locked -p dcpu32 --features sdl3
	"$(EMU)" run "$(OUT)/user-window.bin" $(INTERACTIVE_STEPS) --ram-mib $(GRAPHICS_RAM_MIB) --hgc --console --disk-ro "$(OUT)/shell.ustar"

user-window-check: $(OUT)/shell.ustar $(OUT)/user-window.bin
	DCPU32_USER_WINDOW_IMAGE="$(OUT)/user-window.bin" DCPU32_GRAPHICS_ARCHIVE="$(OUT)/shell.ustar" DCPU32_GRAPHICS_RAM_MIB=$(GRAPHICS_RAM_MIB) cargo test --locked --release --target-dir "$(OUT)" -p os-image --test user_window -- --ignored

$(OUT)/programs.bin: image
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/programs-probe" "$(BINS)/posix-server" "$@"

$(OUT)/programs-9p.bin: image
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/programs-probe" "$(BINS)/posix-server-9p" "$@" --archive "$(BINS)/archive-server"

bench-wc: $(OUT)/programs.bin $(OUT)/programs-9p.bin
	cargo build --manifest-path ../Cargo.toml --release --locked -p dcpu32
	python3 tests/programs.py "$(EMU)" "$(OUT)/programs.bin" "$(BINS)" --large --programs-9p-image "$(OUT)/programs-9p.bin"

check: run $(OUT)/programs.bin $(OUT)/shell.bin $(OUT)/shell-9p.bin
	RUST_MIN_STACK="$${RUST_MIN_STACK:-8388608}" cargo test --locked --target-dir "$(OUT)" --workspace
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/isolation-probe" "$(BINS)/posix-server" "$(OUT)/isolation.bin"
	python3 tests/boot.py "$(EMU)" "$(OUT)/system.bin" "$(OUT)/isolation.bin"
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/init" "$(BINS)/archive-ipc-probe" "$(OUT)/archive-ipc.bin" --archive "$(BINS)/archive-server"
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/init" "$(BINS)/archive-ipc-probe" "$(OUT)/tmpfs-9p-ipc.bin" --archive "$(BINS)/tmpfs-9p-server"
	python3 tests/archive-ipc.py "$(EMU)" "$(OUT)/archive-ipc.bin" "$(OUT)/tmpfs-9p-ipc.bin"
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/archive-posix-probe" "$(BINS)/posix-server-9p" "$(OUT)/archive-posix.bin" --archive "$(BINS)/archive-server"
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
	LLVM_CONFIG="$(LLVM_CONFIG)" GUEST_RUSTC="$(GUEST_RUSTC)" OUT="$(OUT)" EMU="$(EMU)" user/tests/check-c-abi.sh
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
	python3 tests/time.py "$(EMU)" "$(BINS)" "$(OUT)/shell.bin" "$(OUT)/shell-9p.bin"
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/file-probe" "$(BINS)/posix-server" "$(OUT)/file-io.bin"
	python3 tests/file-io.py "$(EMU)" "$(OUT)/file-io.bin"
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/file-probe" "$(BINS)/posix-server-9p" "$(OUT)/file-io-9p.bin" --archive "$(BINS)/archive-server"
	python3 tests/file-io.py "$(EMU)" "$(OUT)/file-io-9p.bin" 30000000
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/tmpfs-probe" "$(BINS)/posix-server" "$(OUT)/tmpfs.bin"
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/tmpfs-probe" "$(BINS)/posix-server-9p" "$(OUT)/tmpfs-posix-9p.bin" --archive "$(BINS)/archive-server"
	python3 tests/tmpfs.py "$(EMU)" "$(OUT)/tmpfs.bin" "$(OUT)/tmpfs-posix-9p.bin"
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/multi-probe" "$(BINS)/posix-server" "$(OUT)/multi-client.bin" "$(BINS)/multi-probe"
	python3 tests/multi-client.py "$(EMU)" "$(OUT)/multi-client.bin"
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/fork-probe" "$(BINS)/posix-server" "$(OUT)/fork.bin"
	python3 tests/fork.py "$(EMU)" "$(OUT)/fork.bin"
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/fork-probe" "$(BINS)/posix-server-9p" "$(OUT)/fork-9p.bin" --archive "$(BINS)/archive-server"
	python3 tests/fork.py "$(EMU)" "$(OUT)/fork-9p.bin"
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
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/pipe-probe" "$(BINS)/posix-server" "$(OUT)/pipe.bin"
	python3 tests/pipe.py "$(EMU)" "$(OUT)/pipe.bin"
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/pipe-probe" "$(BINS)/posix-server-9p" "$(OUT)/pipe-9p.bin" --archive "$(BINS)/archive-server"
	python3 tests/pipe.py "$(EMU)" "$(OUT)/pipe-9p.bin"
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/fifo-probe" "$(BINS)/posix-server" "$(OUT)/fifo.bin"
	"$(OUT)/release/os-image" "$(BINS)/microkernel" "$(BINS)/fifo-probe" "$(BINS)/posix-server-9p" "$(OUT)/fifo-9p.bin" --archive "$(BINS)/archive-server"
	python3 tests/fifo.py "$(EMU)" "$(OUT)/fifo.bin" "$(OUT)/fifo-9p.bin"
	python3 tests/ls.py "$(EMU)" "$(OUT)/shell.bin" "$(OUT)/shell-9p.bin" "$(BINS)/ls"
	python3 tests/find.py "$(EMU)" "$(OUT)/shell.bin" "$(OUT)/shell-9p.bin" "$(BINS)/find"
	python3 tests/programs.py "$(EMU)" "$(OUT)/programs.bin" "$(BINS)" --shell-image "$(OUT)/shell.bin" --shell-9p-image "$(OUT)/shell-9p.bin"

c-runtime:
	$(GUEST) build $(FLAGS) -p dcpu32-user --example dcpu32crt --example dcpu32c

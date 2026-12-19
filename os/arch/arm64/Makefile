TARGET := aarch64-unknown-none-softfloat
OUT := $(abspath ../../../target/arm64)
OBJCOPY ?= objcopy
QEMU ?= qemu-system-aarch64

FEATURE := arm64-virt
.PHONY: build check tablet check-tablet
build:
	cargo rustc --manifest-path Cargo.toml --locked --release --target $(TARGET) --target-dir $(OUT) --features $(FEATURE) --bin arm64-virt -- -C link-arg=-T$(CURDIR)/virt.ld
	$(OBJCOPY) -I elf64-little -O binary $(OUT)/$(TARGET)/release/arm64-virt $(OUT)/Image

check: build
	@set -e; for gic in 2 3; do \
		log=$(OUT)/uart-gic$$gic.log; \
		timeout 10 $(QEMU) -machine virt,gic-version=$$gic -cpu cortex-a53 -smp 1 -m 128M -nodefaults -display none -serial stdio -semihosting-config enable=on,target=native -kernel $(OUT)/Image >$$log; \
		grep -Fx 'ARM64 EL0 IPC 41 -> 42 OK' $$log; \
	done
	! grep -F 'GICv3 scheduler timer' $(OUT)/uart-gic2.log
	grep -Fx 'GICv3 scheduler timer OK' $(OUT)/uart-gic3.log

ifeq ($(WORKER_PROBE),1)
TABLET_FEATURE := worker-probe
CONSOLE_FLAGS := --cfg worker_probe
else
TABLET_FEATURE := tablet-smp
endif
tablet: console
	ARM64_USER=$(USER)/console.bin $(MAKE) build FEATURE=$(TABLET_FEATURE) OUT=$(OUT)/tablet
	python3 pairing.py $(OUT) --check-image

check-tablet: tablet
	cargo test --locked --manifest-path ../../Cargo.toml -p dcpu32-khaje
	rustc --test --edition 2021 ../../user/arm64/test_debug.rs -o $(OUT)/test-controls
	$(OUT)/test-controls
	$(MAKE) tablet WORKER_PROBE=0 OUT=$(OUT)/scripted CONSOLE_FLAGS="--cfg scripted_keys"
	python3 -B apps.py fixture $(OUT)/scripted
	python3 check_tablet.py $(QEMU) $(OUT)/scripted/tablet/Image --scripted
	python3 check_tablet.py $(QEMU) $(OUT)/tablet/Image

# Separate output tree. This virtual GIC profile must never be packaged
# into the physical tablet boot image.
.PHONY: check-process
check-process:
	$(MAKE) console OUT=$(OUT)/process CONSOLE_FLAGS="--cfg scripted_keys --cfg scripted_preempt"
	ARM64_USER=$(OUT)/process/user/$(TARGET)/release/console.bin $(MAKE) build FEATURE=virt-process OUT=$(OUT)/process/tablet
	python3 pairing.py $(OUT)/process --check-image
	python3 -B apps.py fixture $(OUT)/process
	python3 check_tablet.py $(QEMU) $(OUT)/process/tablet/Image --process
	python3 check_tablet.py $(QEMU) $(OUT)/process/tablet/Image --process-smp
	python3 check_tablet.py $(QEMU) $(OUT)/process/tablet/Image --process-eight
	ARM64_USER=$(OUT)/process/user/$(TARGET)/release/console.bin $(MAKE) build FEATURE=warm-reject-probe OUT=$(OUT)/process/reject
	python3 check_tablet.py $(QEMU) $(OUT)/process/reject/Image --process-smp
	@set -e; for mode in panic fault vector irq-fault; do \
		ARM64_USER=$(OUT)/process/user/$(TARGET)/release/console.bin $(MAKE) build FEATURE=$$mode-probe OUT=$(OUT)/process/$$mode; \
		python3 check_tablet.py $(QEMU) $(OUT)/process/$$mode/Image --$$mode; \
	done

.PHONY: boot-test
boot-test: tablet
	python3 $(OUT)/tools/mkbootimg.py --header_version 2 --pagesize 4096 --base 0x40000000 --kernel_offset 0x80000 --dtb_offset 0x1f00000 --kernel $(OUT)/tablet/Image --dtb $(OUT)/../../local-hardware/ZUI-15-reference/from-boot/base.dtb --output $(OUT)/tablet/boot-test.img

.PHONY: console apps libraries
COMMANDS ?= libtable.so libcrc.so libtls.so dltest proctest execprobe $(shell cat commands.txt)
USER := $(OUT)/user/$(TARGET)/release
libraries:
	mkdir -p $(OUT) && chmod 700 $(OUT)
	python3 pairing.py $(OUT) --key-only
	cargo build --manifest-path ../../Cargo.toml --target-dir $(OUT)/user --locked --release --target $(TARGET) -p dcpu32-user -p dcpu32-gpi -p dcpu32-collation -p dcpu32-programs -p miniz_oxide -p num-bigint --features dcpu32-user/exfat,dcpu32-programs/text-extras,dcpu32-programs/printer --lib
apps: libraries
	python3 -B apps.py build $(OUT) $(COMMANDS)
	rustc --edition 2021 ../../user/arm64/check_elf.rs -o $(OUT)/check-elf
	$(OUT)/check-elf $(OUT)/bin $(COMMANDS)

.PHONY: install-apps
install-apps: apps
	python3 -B apps.py install $(COMMANDS)

console: libraries
	python3 pairing.py $(OUT)
	python3 himax_firmware.py $(OUT)
	ARM64_PAIR=$(OUT) rustc --cfg tablet_storage $(CONSOLE_FLAGS) -C debuginfo=1 -C force-frame-pointers=yes --edition 2021 --target $(TARGET) -C opt-level=3 -C panic=abort --extern dcpu32_programs=$(USER)/libdcpu32_programs.rlib --extern dcpu32_gpi=$(USER)/libdcpu32_gpi.rlib -L dependency=$(OUT)/user/release/deps --extern dcpu32_user=$(USER)/libdcpu32_user.rlib -L dependency=$(USER)/deps -C link-arg=-T$(CURDIR)/../../user/arm64/console.ld ../../user/arm64/console.rs -o $(USER)/console
	$(OBJCOPY) -I elf64-little -O binary $(USER)/console $(USER)/console.bin

.PHONY: monitor update
monitor: check-tablet boot-test
	python3 -B -c "import check_tablet as c; c.run('$(QEMU)', '$(OUT)/tablet/Image', '$(OUT)/../../local-hardware/ZUI-15-reference/from-boot/candidate-17.dtb', True, board=True)"
	python3 -B test_usb_debug.py
	python3 -B tablet_update.py seal

update: monitor
	python3 -B usb_debug.py update

.PHONY: check-adreno
ADRENO_DIR ?= $(abspath ../../../local-hardware/ZUI-15-reference/adreno)
check-adreno:
	cd "$(ADRENO_DIR)" && sha256sum -c "$(CURDIR)/adreno.sha256"
	mkdir -p "$(OUT)"
	rustc --test --edition 2021 ../../user/arm64/adreno_firmware.rs -o "$(OUT)/test-adreno"
	ADRENO_DIR="$(ADRENO_DIR)" "$(OUT)/test-adreno"

# The optional std application goes through the normal signed ELF loader.
.PHONY: adreno-app
adreno-app: libraries check-adreno
	ADRENO_DIR="$(abspath $(ADRENO_DIR))" python3 -B apps.py build-adreno
	rustc --edition 2021 ../../user/arm64/check_elf.rs -o $(OUT)/check-elf
	$(OUT)/check-elf $(OUT)/bin adrenofw

.PHONY: std-app
STD_SOURCE ?= ../../user/guest-std/stdprobe.rs
std-app: libraries
	python3 -B apps.py build-std $(STD_SOURCE)
	rustc --edition 2021 ../../user/arm64/check_elf.rs -o $(OUT)/check-elf
	$(OUT)/check-elf $(OUT)/bin stdprobe

.PHONY: check-std-app
check-std-app: libraries
	python3 -B apps.py fixture-std
	$(MAKE) check-std STD_OUT=$(STD_OUT)/applications

# Keep the single-threaded std experiment separate from the USB payload.
.PHONY: check-std
STD_OUT := $(abspath ../../../target/guest-std)
check-std:
	$(OBJCOPY) -I elf64-little -O binary $(STD_OUT)/$(TARGET)-probe $(STD_OUT)/probe.bin
	ARM64_USER=$(STD_OUT)/probe.bin $(MAKE) build FEATURE=tb128fu OUT=$(STD_OUT)/tablet
	python3 -B check_std.py $(STD_OUT)/tablet/Image

.PHONY: check-volume
check-volume:
	cargo build --manifest-path ../../Cargo.toml --locked --target-dir $(OUT)/host -p dcpu32-user --features exfat --lib
	rustc -C panic=abort --edition 2021 ../../user/arm64/test_volume.rs --extern dcpu32_user=$(OUT)/host/debug/libdcpu32_user.rlib -L dependency=$(OUT)/host/debug/deps -o $(OUT)/test-volume
	$(OUT)/test-volume

.PHONY: check-irq
check-irq:
	$(MAKE) build FEATURE=irq-test OUT=$(OUT)/irq
	# QEMU can interleave lines from several CPUs. Count vector entries
	# independently of the per-CPU exception headers.
	@set -e; vectors=$$(nm $(OUT)/irq/$(TARGET)/release/arm64-virt | awk '$$3 == "vectors" {print "0x" $$1}'); \
	test -n "$$vectors"; \
	el0=$$(printf '0x%x' $$((vectors + 9 * 128))); el1=$$(printf '0x%x' $$((vectors + 5 * 128))); \
	for n in 1 4 8; do \
		log=$(OUT)/irq/uart-$$n.log; \
		timeout 15 $(QEMU) -machine virt,gic-version=3 -cpu cortex-a53 -smp $$n -m 128M -nodefaults -display none -serial stdio -semihosting-config enable=on,target=native -d int -D $(OUT)/irq/irq-$$n.log -kernel $(OUT)/irq/Image >$$log; \
		extra=$$((n > 1)); \
		test "$$(grep -Fc "...to EL1 PC $$el0 " $(OUT)/irq/irq-$$n.log)" = "$$((n + extra * (2 * n + 7) + 6))"; \
		test "$$(grep -Fc "...to EL1 PC $$el1 " $(OUT)/irq/irq-$$n.log)" = "$$((3 * n + extra + 7))"; \
		for cpu in $$(seq 0 $$((n - 1))); do \
			expected=$$((4 + 2 * extra + (cpu == 2) + 13 * (cpu == 0) + 4 * (cpu == 1) + 3 * (extra && cpu == n - 1))); \
			test "$$(grep -Fc "[IRQ] on CPU $$cpu" $(OUT)/irq/irq-$$n.log)" = "$$expected"; \
			test "$$(grep -Fc "[Data Abort] on CPU $$cpu" $(OUT)/irq/irq-$$n.log)" = 10; \
			expected=$$((6 + 2 * (cpu != 0) + 17 * (cpu == 0) + 10 * (cpu == 1) + 6 * (cpu == 2) + 8 * (extra && cpu == n - 1))); \
			test "$$(grep -Fc "[SVC] on CPU $$cpu" $(OUT)/irq/irq-$$n.log)" = "$$expected"; \
			if [ $$cpu = 1 ] || [ $$cpu = $$((n - 1)) -a $$n -gt 1 ]; then \
				awk -v cpu=$$cpu '/Taking exception/ && $$NF == cpu { \
					if ($$4 == "[SVC]" && irqs == 2) found++; \
					irqs = $$4 == "[IRQ]" ? irqs + 1 : 0 \
				} END { exit found != 1 }' $(OUT)/irq/irq-$$n.log; \
			fi; \
		done; \
		if [ $$n -gt 1 ]; then \
			grep -Fx 'EL0 resident group abort, mixed IRQ/SVC and migration OK' $$log; \
			grep -Fx 'EL0 reschedule SGI worker -> CPU 0 -> workers OK' $$log; \
			grep -Fx 'EL0 SGI and timer both pending, both priorities OK' $$log; \
		fi; \
		grep -Fx "GICv3 timer x3 CPU=$$n PSCI SMP EL0 x5 OK" $$log; \
		grep -Fx 'EL0 scheduler timer x5 + IPC deadline OK' $$log; \
		grep -Fx 'Cold boot CPU IRQ timeout + delivery + replay refusal OK' $$log; \
		grep -Fx 'Pending reschedule SGI preserved' $$log; \
		grep -Fx 'Boot CPU refused enabled and active SPI' $$log; \
		grep -Fx 'Modeled ARE=0 + CPU 0 timer x3 OK' $$log; \
		grep -Fx 'Boot CPU GIC EL1 permissions restored' $$log; \
		grep -Fx 'Boot CPU IRQ timeout + delivery restored' $$log; \
		grep -Fx 'Masked boot timer deadline OK' $$log; \
		grep -Fx 'Scheduler GIC forwarding stopped' $$log; \
		grep -Fx 'Expired boot timer restored' $$log; \
		grep -Fx 'EL1 idle WFI + deferred IPC OK' $$log; \
		grep -Fx 'ARM64 EL0 IPC 41 -> 42 OK' $$log; \
	done

.PHONY: check-resources
BOARD_DTB ?= ../../../local-hardware/ZUI-15-reference/from-boot/candidate-17.dtb
check-resources:
	mkdir -p $(OUT)
	rustc --edition 2021 --crate-name dcpu32_khaje --crate-type lib ../../drivers/khaje/src/lib.rs -o $(OUT)/libdcpu32_khaje.rlib
	rustc --edition 2021 --extern dcpu32_khaje=$(OUT)/libdcpu32_khaje.rlib check_resources.rs -o $(OUT)/check-resources
	# The loader fills the empty RAM range. Use the same RAM window as check_tablet.py.
	cp "$(BOARD_DTB)" $(OUT)/resources.dtb
	fdtput -t x $(OUT)/resources.dtb /memory reg 0 40000000 0 20000000
	$(OUT)/check-resources $(OUT)/resources.dtb

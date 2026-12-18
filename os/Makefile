# Default to the ARM64 virt image. Hardware updates remain explicit.
.DEFAULT_GOAL := arm64
.PHONY: arm64 arm64-check kernel-check tablet tablet-check dcpu32

# Use the locally provisioned SDK when present. Keep the emulator toolchain
# and the host environment independent of the ARM cross compiler.
ARM_TOOLS := $(abspath ../target/arm64/tools)
ARM_GOALS := irq-check arm64 arm64-check tablet tablet-check
ifneq ($(wildcard $(ARM_TOOLS)/rust/lib/rustlib/aarch64-unknown-none-softfloat/lib/libcore-*.rlib),)
$(ARM_GOALS): export PATH := $(ARM_TOOLS)/rust/bin:$(ARM_TOOLS)/qemu/bin:$(ARM_TOOLS)/dtc/usr/bin:$(PATH)
$(ARM_GOALS): export LD_LIBRARY_PATH := $(ARM_TOOLS)/qemu/lib/x86_64-linux-gnu$(if $(LD_LIBRARY_PATH),:$(LD_LIBRARY_PATH))
endif

arm64:
	$(MAKE) -C arch/arm64 build

kernel-check:
	RUST_MIN_STACK=16777216 cargo test --locked -p dcpu32-microkernel -p dcpu32-arm64 -p dcpu32-supervisor -- --test-threads=2

arm64-check: kernel-check
	$(MAKE) -C arch/arm64 check

tablet:
	$(MAKE) -C arch/arm64 tablet

tablet-check: kernel-check
	$(MAKE) -C arch/arm64 check-tablet

dcpu32: image

include arch/dcpu32/build.mk

.PHONY: irq-check
irq-check:
	$(MAKE) -C arch/arm64 check-irq

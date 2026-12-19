# DCPU-32 ARM64 v0.1.0-alpha.1

This experimental source release boots in QEMU. It includes the Rust
microkernel, EL0 IPC, the POSIX and 9P services, applications and the GPI
console. Preemptive POSIX SMP is exercised in QEMU only. The Lenovo TB128FU
uses the cooperative path. This release has no ready-to-flash image.

## Run from the repository root

Use Linux with Rust and Cargo (tested with 1.97.0), GNU Make, GNU binutils,
Python 3, the device tree compiler and QEMU with AArch64 system emulation.
Allow Cargo to fetch locked dependencies on the first build.

```sh
rustup target add aarch64-unknown-none-softfloat
make -C os/arch/arm64 check
make -C os kernel-check irq-check
make -C os/arch/arm64 check-process
(cd os/arch/arm64 && python3 -B test_usb_debug.py)
```

The first check prints `ARM64 EL0 IPC 41 -> 42 OK` for both interrupt
controllers and `GICv3 scheduler timer OK` for GICv3. The process tests
exercise one, four and eight virtual CPUs, the GPI file panel and intentional
faults. The USB tests simulate installation and rollback without a tablet.

## Keep your pairing key

The build automatically creates a random key per output directory. The
process tests use `target/arm64/process/monitor.key`. A tablet build uses
`target/arm64/monitor.key`. Keep using the same tablet key for USB commands
and application packages. Anyone with a copy can authenticate commands and
packages. The image embeds the key. Keep both the image and the build
directory private. USB authentication does not encrypt the traffic.

Before cleaning or rebuilding, privately back up the working source revision,
the entire matching `target/arm64` directory and the board inputs. Losing the
key can require a bootloader recovery to pair again.

## Existing TB128FU development setup only

Read the [board guide](../os/arch/arm64/README.md) first. Bring your own
compatible `base.dtb` and `candidate-17.dtb` under
`local-hardware/ZUI-15-reference/from-boot/`, the original firmware for
Himax touch support, AOSP `target/arm64/tools/mkbootimg.py` and platform-tools
`fastboot`. These inputs are outside this release.

1. Build, test and seal the local image with `make -C os/arch/arm64 monitor`.
2. From `os/arch/arm64`, check the paired device with
   `python3 -B usb_debug.py status`. To write the sealed build, run
   `python3 -B usb_debug.py update`. Wait for `Verified new USB monitor`.
3. Use `make install-apps` in that directory only if you intend to update
   the [applications](../os/arch/arm64/applications.md) on the data volume.

For rollback, restore the matching backup in a separate tree. Skip the build
step to preserve its sealed image and build ID. Use the same USB update
command if the monitor responds. If it cannot respond, enter fastboot or
fastbootd manually and run `python3 -B tablet_update.py bootstrap` from the
restored `os/arch/arm64` directory. This also supports initial installation
on an already prepared development tablet.

Both paths require an unlocked device with slot B active and slot A marked
successful and bootable. They flash only `boot_b` and reactivate B. Stop if
any check fails. Restoring the boot image does not restore user data,
installed applications or Android. Slot flags alone cannot guarantee recovery.

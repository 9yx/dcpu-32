# Shared microkernel

[lib.rs](src/lib.rs) is the architecture-independent entry point. The kernel
uses fixed-capacity state and forbids unsafe code. CPU 0 serializes task
transitions. The hardware adapter joins worker traps before changing tasks.

| Owner | Responsibility |
| --- | --- |
| [scheduler](src/scheduler.rs) | Task lifecycle, admission, register frames, dispatch and service wakeups |
| [ipc](src/ipc.rs) | Pending call order and ownership of outstanding replies, including nested calls |
| [memory](src/memory.rs) | Buffer and mapping requests, coalescing released leases and writes, cancelling a release after remap |
| [smp](src/smp.rs) | CPU assignment under hard masks, per-CPU ready queues and work stealing within a dispatch |
| [time](src/time.rs) | Deadline calculation from a clock sample, wall delay and CPU budget |

The four policy modules below the scheduler have no access to the task
table, MMIO or architecture entry points. The scheduler re-exports public
adapter types for existing callers. The [ARM64 adapter](../arch/arm64/main.rs)
owns exception entry and return. Its [timer](../arch/arm64/preemption.rs)
programs the deadline. The [round adapter](../arch/arm64/monitor.rs) uses
CPU placement to dispatch independent address spaces.

## Follow one synchronous call

1. Follow ARM64 `trap_once` into `Kernel::syscall_trap` and `call` in
   [scheduler.rs](src/scheduler.rs). A waiting receiver gets the request
   immediately. Otherwise the caller blocks and `Calls::enqueue` records its slot.
2. On receive the scheduler checks deadlines and supplies a preferred caller
   when required. [Calls::receive](src/ipc.rs) otherwise selects the first
   matching slot. The scheduler's `deliver` hides private pointers and binds
   the reply to its caller.
3. `reply` checks the caller and completes the waiting task. On exit,
   `close_calls` disconnects outstanding replies and wakes affected callers.
   A server can be both a caller and a receiver in this sequence.

From the repository root run the isolated queue tests and then the full suite.

```sh
mkdir -p target
rustc --edition 2021 --test os/kernel/src/ipc.rs -o target/ipc-test
target/ipc-test
RUST_MIN_STACK=33554432 cargo test --locked --manifest-path os/Cargo.toml -p dcpu32-microkernel --lib -- --test-threads=1
make -C os irq-check
```

See the [ARM64 integration checks](../arch/arm64/README.md) for QEMU and
the paired Lenovo workload.

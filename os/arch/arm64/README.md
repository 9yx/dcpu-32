# ARM64 microkernel

[System architecture](../../architecture.md) · [Русский](../../architecture.ru.md)

## Interrupt and sensor checks

The ordinary virt image uses the [boot CPU timer](preemption.rs) when
the device tree matches the GICv3, timer, PSCI and CPU topology. Run
`make -C os arm64-check` to check this path and the GICv2 polling
fallback. Each dispatch arms a one-shot timer. Synchronous traps stop
it before handling IPC, while the IRQ vector stops it before EOI. Only
a real IPC reply may change the server's client bank. The timer adapter
also handles idle waits. The Lenovo build keeps its separate interrupt
policy until the boot CPU routing is validated.

The [distributor sequence](routing.rs) separates affinity routing from
Group 1 forwarding. With the distributor quiet, the scheduler and cold
CPU 1 probe may enable ARE until reset. The reversible CPU 0 probe
requires ARE already set. Each transition waits for RWP to clear and
checks the entire control word, preserving DS. If forwarding cannot be
confirmed, rollback writes only after the controller settles and reports
the exact Group 1 configuration that the kernel requested. An unresolved
timeout or unexpected group state precludes assuming a clean shutdown.

On virt, before enabling interrupt forwarding, CPU 0 saves CNTV_CTL
and CNTV_CVAL. A disabled timer or an expired, unmasked timer can be
claimed with IRQs masked and the level PPI disabled and inactive.
Stopping the source must clear its pending level without a GIC clear.
The ordinary virt image falls back to cooperative dispatch on refusal.
The scheduler requires an enabled GIC system register interface before
claiming the timer. It retains the distributor route until all workers
have stopped. At shutdown it disables the PPI and Group 1 forwarding,
preserving ARE and DS as in Zircon's `gicd_ctlr_disable_value`. It waits
for the redistributor to settle, restores the timer PPI group and priority,
CPU interface control, priority mask and Group 1 enable, then restores
the saved deadline and control bits. The redistributor remains awake.

The IRQ fixture rejects a future deadline and a masked expired timer,
then starts with a pending, expired level like the enabled timer seen
on Lenovo. It checks GICD_CTLR=0x50 before and after scheduling and uses
non-default EOI mode, PMR=0x40 and PPI priority 0x60 to catch lost state.
It also checks the expired timer's pending level and original deadline.
The fixture also sets SPI 32 enabled and active in separate trials.
Each must leave the SPI and inherited timer untouched and reject takeover.
Both scheduler admission and the one-shot probe inspect the visible
standard SPI enable and active bitmaps, skipping local and reserved IDs.

The [IRQ fixture](irq.rs) presents a modeled reset value of zero to the
same [routing code](routing.rs) used by the scheduler. Reversible mode
must refuse without writes. The until-reset sequence must write 0x10,
0x12 and 0x10 in order. QEMU retains its real DS and ARE bits throughout.
Group 1 forwarding, three CPU 0 timer interrupts and shutdown use the
emulated hardware. The ordinary multicore timer rounds follow separately.
This checks sequencing without demonstrating an ARE transition on Lenovo.
The physical tablet image does not run this takeover sequence.

Before starting secondary CPUs, the QEMU IRQ fixture exercises the
[boot CPU interrupt path](gic.rs) with the redistributor already awake
and affinity routing and the system register interface already enabled.
It rejects a future deadline and a conflicting handoff. With a masked
source it waits for a 50 ms timeout, then repeats with delivery enabled
for one EL1 interrupt. After each attempt it checks the saved deadline,
pending level, group, priority, vector base, interrupt masks and CPU
interface, including a non-default EOI mode. The controller must return
to its initial forwarding state before the scheduler takes ownership.

Both attempts run with stage 1 translation enabled. The [MMU adapter](mmu.rs)
shares the idle kernel mappings between two roots. The diagnostic root
maps four GIC pages read-only. The control root permits EL1 writes to
the distributor, redistributor and SGI/PPI control pages while keeping
the identification page read-only. Each switch passes through the idle
root with no GIC mappings and invalidates local translations. ARM address
translation instructions check EL1 permissions and denial of EL0 reads
and writes before, during and after each attempt. The Lenovo
boot and service roots keep the diagnostic pages read-only. Only the
explicit `bootwindow` check enters the temporary control root on Lenovo.

Run `make -C os/arch/arm64 check-process` for preemption of signed ELF
applications on one, four and eight QEMU CPUs. This uses the tablet user environment,
the normal process page tables and a synthetic virt GICv3 device tree.
The `virt-process` image and its exception trace stay under
`target/arm64/process`. This image is for QEMU only. The boot console and
POSIX service remain cooperative. The kernel arms the timer for each
child and checks the active TTBR0 and ASID after address space switches.

In [proctest preempt](../../user/arm64/proctest.rs) the parent and child
write different markers at the same virtual address. Each checks its
marker against a stack value for 80 ms using the architectural clock.
They exchange timestamps through a pipe afterwards. Overlap on one CPU
requires a scheduling switch during the computation. The host checks
for EL0 timer interrupts in application code. On four and eight CPUs the same
image automatically dispatches eligible processes to secondary CPUs.
CPU 0 owns the scheduler and consumes their traps after all workers
detach. A pending return prevents a new batch. A remote IRQ stops the
worker timer, so CPU 0 cancels its own fallback timer when consuming
that return. This path is restricted to virtual hardware. The synthetic
eight-CPU topology keeps physical Lenovo probes disabled.

`proctest workers` forks eight children. After the last pipe writer
closes, each child reads EOF, yields to its siblings, then checks its
own private marker for 80 ms without making a syscall. The parent
checks all exit statuses in reverse order. The host requires timer IRQs
from EL0 application code on every secondary in `process-smp-4.log`
and `process-smp-8.log`. These per-CPU counts do not measure simultaneous
execution. All three runs cover exec, shared libraries, slot reuse and GPI.

The kernel and applications still build with the soft-float ABI. Explicit
FP and Advanced SIMD instructions in EL0 have per-task state. The common
[exception entry](entry.S) saves Q0–Q31, FPCR and FPSR on every synchronous
trap and user IRQ. Before entering EL0, restore leaves the destination on
the privileged stack. The vector saves directly into that 800-byte
[frame](main.rs), using just 32 stack bytes for the pointer and scratch
registers. A spurious IRQ pops only the scratch pair. The USB monitor uses
its own frame while the client is stopped. A secondary CPU writes into its
private frame and the boot CPU imports the result after joining the worker. Fork copies it and successful exec
starts with a clean register bank. The USB register snapshot remains the
original 34 words. SVE and SME are outside this context format.

Run `python3 -B usb_debug.py run fptest` on a paired tablet to compare all
32 vectors and both control registers across a POSIX call. In QEMU,
`make check-process` also tests fork inheritance, child isolation, failed
exec preservation and successful exec reset. The IRQ test uses distinct
vector and rounding markers in the two preempted tasks.

From the repository root, `make -C os irq-check` builds an isolated image under
`target/arm64/irq`. The [topology reader](topology.rs) checks PSCI, CPU affinities,
GICv3 ranges and the virtual timer PPI. [Early boot](irq.rs) starts the other
CPUs with private stacks. Each CPU takes three EL1 timer interrupts and
one timer interrupt while running a bounded EL0 loop without a syscall.
On 4 and 8 CPUs, a preceding [reschedule round](user_round.rs) waits
for each CPU to enable its local interrupt interface. After CPU 0's
task signals entry from EL0, CPU 1 sends it SGI 1. CPU 0 waits for all
workers to signal EL0 entry before sending SGI 1 back to them. Every
CPU starts a local one-shot timer and must return through the SGI
vector with that timer already stopped.

In a second round every CPU sends one SGI to its successor, wrapping
back to CPU 0. With IRQs masked, each CPU verifies both its SGI and
its expired timer are pending before ERET. SGI has higher priority on
even CPUs and the timer on odd CPUs. Both must save the original PC
and return only once. The timer winner consumes the known outstanding
reschedule request, while the SGI winner stops the timer level before
EOI. Both sources must be inactive and clear before migration.
Each CPU restores the original SGI group and priority after delivery.
An existing pending SGI prevents takeover and stays pending.
The [target calculation](topology.rs) excludes the sender and inactive
CPUs and groups targets by affinity. The two Lenovo clusters are
covered by host tests only. SGI delivery here is QEMU-only. The scheduler
rotates the interrupted tasks before the timed round. The
[vector](entry.S) saves the interrupted PC and status, with a separate
IRQ result because ESR may describe an earlier synchronous exception.
In the timed round CPU 0 takes its IRQ at the entry PC of its slice. Timer
arming follows the dispatch, so returning to that PC cannot rearm it.
CPU 0 releases the loops after joining all workers. The next round
resumes each interrupted frame on the next assignment, checking progress
and the loop counter invariant. With multiple CPUs each task changes CPU.
The test counts IRQs by CPU and vector across QEMU traces for 1, 4 and
8 CPUs. Trace lines from different cores may interleave. Each CPU runs
five more [cooperative EL0 rounds](user_round.rs) and issues one SVC
per round. Each secondary also issues one SVC in an individual handoff
test. On 4 and 8 CPUs the trace counts the additional calls from paired
workers, the isolated timer probe, code publication and migration
separately for each CPU in [check-irq](Makefile).

In the QEMU irq-test build, CPU 0 then takes six timer IRQs through the
normal [trap and dispatch path](main.rs). The IPC client and server
compute for five alternating quanta. Each resumes with native registers
and thread pointer intact, bypassing the 32-bit IPC reply conversion.
The server submits RECEIVE_EVENT for 5 ms while the client keeps
computing. The [scheduler](../../kernel/src/scheduler/clock.rs) reports
the earlier of the client quantum and the receive deadline. The quantum
starts at the same dispatch timestamp as CPU accounting. The receive
deadline stays anchored to the clock sample that established the wait,
even when kernel work consumes the whole interval. The adapter
rounds up to the first counter tick at or after that absolute deadline
and verifies the compare register. The sixth IRQ wakes the server,
which checks EVENT_DEADLINE. When the interrupt arrives before the
client exhausts its quantum, the test also checks that only the time
actually run was deducted. Ordinary tasks retain this balance across
preemption. A synchronous scheduler call ends their slice, and a fork
starts the child with a fresh nice-adjusted interval.

Next the server defers a client reply and uses RECEIVE_PROCESS_EVENT
to wait for 25 ms. Both tasks are blocked. The [idle path](irq.rs) programs the nearest deadline
without a dispatch quantum, then executes DSB and WFI with IRQs masked.
It unmasks IRQs after waking and checks that the EL1 handler stopped
the timer. The server receives EVENT_DEADLINE and completes the deferred
reply before the ordinary four-SVC IPC exchange. The trace must include
three extra EL1 IRQs on CPU 0, one for the boot CPU delivery check,
one for an already pending timer at startup and one for the entire
25 ms wait. The tablet retains its masked
interrupt policy and polling fallback.

The [shared scheduler](../../kernel/src/scheduler/round.rs) assigns distinct
address-space roots, joins all CPUs before dispatching again and rotates
the first task. The same CPU placement rule handles tablet pairs and
full QEMU rounds. It first finds distinct active CPUs that meet all hard
masks, then honors preferences in queue order while preserving a complete
assignment. An impossible request fails before dispatch. The fourth
cooperative round pins the last task to CPU 0, forcing a chain of moves.
The fifth uses each task's previous CPU as a preference even as queue
order rotates. The scheduler collects results in the original task order.

On 4 and 8 CPUs a single [worker session](smp.rs) covers the three
interrupt rounds and five cooperative rounds. Secondaries wait in WFE
between assignments.
CPU 0 publishes a new generation and wakes them with SEV only after
collecting the previous results. Each round checks that every secondary
is still on. Normal exit and an injected early return both require
shutdown and a successful join before another launch. The tablet uses the same loop for the bounded EL1 test. The guest checks the resume PC, stack, registers and thread
pointer across migrations. Each CPU installs its own [stage 1 translation tree](mmu.rs) before entering
EL0. All tasks use the same virtual stack address. A distinct marker follows
each task across CPUs. Every round checks that EL0 cannot read a stack via
its kernel identity mapping or write to the read-only code page. The handler
checks ESR, ELR and FAR before resuming. QEMU must report ten data aborts
per CPU across five rounds. Only the rendezvous page is shared writable
between these tasks. Ordinary builds omit this fixture. On the tablet the POSIX server
and process scheduler still use CPU 0. [Process roots](applications.md)
are switched on that CPU before returning to EL0.

The [tablet server](../../user/arm64/posix.rs) receives the calling
endpoint and process ID through the same RECEIVE_PROCESS_EVENT trap
as the DCPU-32 POSIX server. Only the server can issue this receive.
The endpoint selects the caller's IPC pages and reply destination.
The process ID selects process resources in `request_for_process`.
A timeout returns zero for both IDs. An explicit monotonic deadline
of zero expires immediately even at boot. Omitting the deadline leaves
the receive untimed.

On a running TB128FU use `python3 -B os/arch/arm64/usb_debug.py run irqinfo`.
After topology validation, CPU 1 reads its physical GICv3 registers and
timer before enabling the MMU, then powers off. This command does not
enable interrupts or write GIC registers. The [snapshot](gic.rs) shows
the virtual timer PPI (P), counter frequency in Hz (F), distributor
control (D), redistributor affinity (A), WAKER (W), enabled local
interrupts (E), virtual timer control (T) and GIC system register feature
field (G), all in hex. E is FFFFFFFF when asleep or unavailable.
An all-FFFFFFFF reply indicates unavailable topology or launch failure.

Use `python3 -B os/arch/arm64/usb_debug.py run bootirq` for the same
snapshot on CPU 0 under the MMU. The validated Lenovo topology permits
EL1 read-only mappings of the diagnostic GIC pages. The kernel checks
their translations and denies EL0 access. All boot probes require
masked IRQs on CPU 0. Run
`python3 -B os/arch/arm64/check_apps.py --core-probe boottimer`
to compare bootirq before and after a masked one-millisecond deadline.
This leaves the GIC configuration unchanged and rejects an enabled timer.
On TB128FU the observed CPU 0 state after boot was T=5 (enabled,
unmasked output, deadline passed), D=W=E=0. In that state use
`python3 -B os/arch/arm64/check_apps.py --core-probe bootbusy`.
It requires refusal (R=2), no programmed interval, no enabled or active
SPIs and identical snapshots. This does not demonstrate IRQ delivery.

Use `python3 -B os/arch/arm64/usb_debug.py run bootroute` to read the
CPU 0 interrupt interface without enabling routing or acknowledging IRQs.
D, S and I report GICD_CTLR, ICC_SRE_EL1 and DAIF. C, P and G report
ICC_CTLR_EL1, ICC_PMR_EL1 and ICC_IGRPEN1_EL1, or FFFFFFFF when SRE
is off. V is 1 when VBAR matches the kernel vector table. B is a bitmap
of conditions preventing the reversible QEMU probe. Bits 0 through 4
mean affinity routing off, system register interface off, forwarding
enabled or distributor busy, IRQs unmasked, and wrong vector base.
A zero bitmap still requires separate timer, PPI and handoff checks.
`python3 -B os/arch/arm64/check_apps.py --core-probe bootroute` verifies
two identical readings on Lenovo with distributor forwarding disabled.
On TB128FU the measured values were B=1, D=0, S=1, I=3C0, C=440,
P=F0, G=0 and V=1 before and after the mixed CPU workload. Enabling
affinity routing here would persist until reset. The probe leaves it off.

Run `python3 -B os/arch/arm64/check_apps.py --core-probe bootwindow`
to compare two temporary CPU 0 mapping switches with ordinary `bootroute`
readings before and after. On an idle TB128FU with B=1, D=G=0 and the
redistributor awake, the kernel checks access with AT instructions,
checks the known distributor type, requires no enabled or active standard
SPIs and a quiet local frame, then reads the interface in isolation and
restores TTBR0 including the ASID.
The console page must disappear from EL0 during the switch and be readable
again on return. IRQs stay masked. No GIC register is written.

**One-shot hardware test.** Only with explicit permission for CPU 0, run
`python3 -B os/arch/arm64/check_apps.py --core-probe bootonce`. This
enables affinity routing until reset and can interrupt USB service.
The host checks the idle profile, then sends `bootonce` exactly once.
The kernel requires the other seven CPUs offline, the expired timer,
the expected controller and a quiet local frame. Inside the isolated
root it claims the [boot timer](boot_timer.rs), enables ARE, rechecks
SPI and PPI ownership, and waits up to 50 ms for one EL1 timer IRQ.
The CPU 0 attempt is latched before takeover. Never retry a lost reply.
Use `usb_debug.py run bootroute` and `usb_debug.py run bootppi` to inspect
the resulting state. The original cold-profile checks require a reset.

Success requires R=0, distributor B=0, C=12 during forwarding, I=13
(PPI 19), D in [19200, 960000) counter ticks, E=00080000, T=0 and
A=10 after shutdown. All output fields are hexadecimal. The saved
deadline and CPU interface must be restored. The expired level can
reassert PPI 19 while forwarding remains off. The QEMU fixture checks
timeout, delivery and replay refusal under the modeled cold profile.

Use `python3 -B os/arch/arm64/usb_debug.py run bootppi` to inspect the
awake CPU 0 redistributor without acknowledging any interrupt. P is
the virtual timer interrupt ID. E, N, A and G are the enabled, pending,
active and group bitmaps for local interrupts. C is GICR_ICFGR1, R is
the timer priority byte and T is CNTV_CTL. All values reflect only
what EL1 can read. A sleeping redistributor returns all FFFFFFFF.
`python3 -B os/arch/arm64/check_apps.py --core-probe bootppi` checks
the observed boot profile, level configuration, and repeatability of
both snapshots. On TB128FU with distributor forwarding disabled,
E=N=A=C=G=R=0 and T=5 were stable across mixed CPU workloads. The
QEMU expired-timer fixture sees a pending bit before stopping CNTV.
Do not infer that the physical timer is idle from a zero pending bit,
or that a nonzero bit by itself establishes the interrupt source.

Run `python3 -B os/arch/arm64/check_apps.py --core-probe bootborrow`
to exercise a masked one-millisecond deadline on CPU 0 with the
expired Lenovo boot timer. The console command `bootborrow` requires
T=5, disabled forwarding, an awake redistributor and the observed idle
local and SPI state. The kernel stops CNTV without writing GIC registers,
runs the masked interval and restores the original 64-bit compare and
control even on timeout. It reads both back and checks the pending mask.
R=0 denotes success, 1 an unrecognized GIC, 2 refusal, 3 a timing failure,
4 a timer restoration failure and 5 a pending-state mismatch. The host
also compares bootirq and bootppi snapshots across the operation.
The ordinary `boottimer` command still refuses any enabled timer.
This probe does not unmask IRQs or enable preemption on the tablet.

Use `python3 -B os/arch/arm64/check_apps.py --core-probe timertest` to
check a one-millisecond deadline on CPU 1 with the timer output masked.
The check compares irqinfo before and after the test. The timer must be
idle. The worker restores its old deadline and control before CPU_OFF.
N and D are requested and elapsed ticks, T is the masked timer status
(7 on expiry), P and Y are GICD_PIDR2 and GICD_TYPER, E and A count
visible enabled and active standard SPIs. No interrupt is delivered by
this test. R is zero for success, 1 for an unknown controller, 2 for an
unavailable timer, 3 for a missed deadline and 4 for a restore failure.

The explicit `irqonce` console diagnostic changes global GIC routing
until reset. It is never invoked by tablet startup or the mixed USB
suite. CPU 0 consumes the single attempt for this boot before starting
CPU 1. The [worker](gic.rs) checks the board identity, masked timer,
idle local interrupts and visible SPI state. With forwarding disabled,
it enables affinity routing, enables only the timer PPI locally, then
allows Group 1 delivery during a bounded EL1 wait. It disables forwarding
and leaves affinity routing set. Do not clear ARE with a reverse write.
The local PPI configuration and timer are checked after restoration.

The eight hex fields report R (result), B (initial distributor control),
C (during delivery), I (acknowledged INTID), D (elapsed ticks), E (enabled
local interrupt mask), T (timer control after delivery) and A (final
distributor control). R codes 1–6 identify failed preconditions, routing,
local setup, forwarding, delivery and cleanup. An all-FFFFFFFF reply
means no attempt was available. For the Lenovo profile success requires
I=13, E=00080000, T=0 and A=10 in hex. This does not enable EL0 preemption
on the tablet. QEMU verifies the single extra IRQ on CPU 1 and rejection
of a second request.

The separate `irqel0` diagnostic arms CPU 1's timer only for a bounded
register loop on a read-only fixture page. The probe root maps no devices
or user stack. A valid return must have a PC in that loop and consistent
counters, then resume with IRQ masked and reach SVC 7. P replaces B with
the saved PC, N replaces E with loop progress, and R=7 indicates an
invalid interruption or resume. It shares the EL1 diagnostic's GIC
preconditions and cleanup. On Lenovo either diagnostic leaves ARE set
until reset, so run only one on a fresh boot. Neither is in the normal
application dispatch or automatic USB checks. QEMU checks both paths
and rejects a repeated request for each.

The Lenovo IRQ test uses SMC and two clusters. Keep it separate from the
normal tablet image. A failed early boot can stop before USB is available.
Use `make -C os/arch/arm64 check-resources` with `fdtput` on PATH and a local
`BOARD_DTB` to check the reference tree and corrupted variants offline.

### TB128FU application scheduling

The standard `make monitor` build selects `tablet-smp`. After validating the
eight-CPU topology, the first ordinary application dispatch
attempts to enable Group 1 delivery. A rejected route leaves the system
cooperative until reboot. CPU 0 owns scheduling, USB and synchronous services.
A single runnable application runs on CPU 0 with the scheduler timer armed.
Fast SVC returns retain its original deadline. A scheduling trap masks the
saved frame and stops the timer before another task can run. With two to seven eligible
processes, CPUs 1–7 execute timed application slices. With eight, CPU 0 also
runs the selected application on its current translation root. When all
requested workers are parked, CPU 0 validates the selected frame against
its current root even if the whole group will run remotely. Each worker
can then enter EL0 after its own mapping and timer checks pass. If the
selected worker rejects the frame before entry, CPU 0 runs the original
frame locally. Other rejected tasks stay ready. Completed traps are never
replayed. Cold launches still wait for every lane to pass.
`smpstart` counts independent batches (FAST) and rejected remote frames
in those batches (SKIP). The QEMU `warm-reject-probe` changes the expected
physical page twice, first for a peer and then for the selected remote
task. The process suite checks both rejections and continues through IPC.
CPU 0 saves its first trap and checks the ready queues before joining the
remote CPUs and handling traps. Each secondary detaches from its process
before waiting for the next batch. A smaller batch can reuse a subset of
these workers. On return to the console the coordinator stops them one by
one, retaining the distributor route across launches.

The scheduler can admit up to nine consecutive independent applications.
When they outnumber execution lanes, CPU 0 places the excess in
[per-CPU queues](../../kernel/src/smp.rs) before releasing the first lanes.
Each participating CPU takes the oldest local job or steals a peer's newest
job. It validates each mapping before EL0. CPU 0 temporarily switches to the
queued address space, records a delayed trap and restores the first root,
TLS and fault address. `smplocal` reports extra jobs completed by CPU 0
(CPU0) and all CPUs (RUN), excluding the initial tasks.
The atomic job masks live in cacheable kernel memory. Each timed application
owns a trap frame and a private [WorkerRun](../../kernel/src/scheduler/round.rs).
The executing CPU updates the demand estimate and consumed quantum on exit
from EL0, before offering a frame for migration. Both intervals travel with
the frame, excluding time spent waiting for a peer. Workers never borrow
the task table. On each return CPU 0 checks the PID, root and dispatch
generation, accepts each completed result once and adds the combined time
to thread, process and group clocks. A replacement dispatch invalidates
any uncommitted result of a cancelled launch.

The scheduler places extra jobs on the lane with the least predicted CPU
time, breaking ties by affinity. A new task starts at its nominal quantum.
The [per-thread estimate](../../kernel/src/smp.rs) adds interrupted slices
until a synchronous trap or a full quantum. It follows peaks immediately
and decays by a quarter of the gap scaled by the sample length, with a
minimum scale of 1/16. Estimates use elapsed microseconds without adjusting
for core speed. They affect placement only. `smptime` reports cumulative
timed batch microseconds per CPU, including the first tasks but excluding
solo execution. `smpload` counts placements away from an available preferred
CPU due to higher estimated demand, before any steals. Both use wrapping
32-bit hexadecimal counters.

When multiple tasks share a worker, the scheduler divides the longest
nominal quantum on that worker in proportion to each task's nice-derived
quantum. Two default tasks receive at most 5 ms each. Remaining CPU budgets
and wall deadlines can shorten either grant. A stolen task keeps its grant,
so this bounds individual slices, not the total elapsed time of a round.
`smpbudget` reports cumulative extra slices completed (RUN) and grants
shortened by sharing (CAP). A task may yield before using its grant.

Timed application slices complete an unsupported SVC locally if both
application group states produce the same error in [admission](paired.rs).
The CPU re-enters the same frame with the original timer deadline. Calls
that require scheduler state still return to the coordinator.
`proctest denials` exercises two processes issuing an unsupported
64-bit alias of CALL. `smpdeny` counts local rejections (DENY) and slices
that ended on a timer IRQ after one or more such rejections (IRQ).

An unfiltered ordinary task that calls `sched_yield` can resume once before
the join. A CPU that ran a queued task can resume its own first task.
Otherwise a secondary can offer its first task to other secondaries after
detaching the root. The [yield queue](../../kernel/src/smp.rs) records
offers and claims separately. Neither bit can be reused during a dispatch.
After running its first task a secondary can claim one other frame, validate
the mapping and resume it. Additional queue jobs can also yield once
their root has been detached, including jobs run by CPU 0. Workers try
these offers before mailbox offers and skip every job they ran themselves.
Each worker can take several distinct offers in a dispatch. It publishes
the detached frame or the original expired trap before claiming another.
Each offer can be claimed only once until all workers join, so draining
terminates even when a resumed process yields again. `smprepeat` counts
successful migrations beyond the first per destination CPU per dispatch.
`smpextra` counts migrations from the backlog by destination CPU.
In an independent full batch CPU 0 can take a detached worker yield while
waiting for other CPUs. Like each worker, it tries backlog jobs before
mailboxes and excludes every job it already ran. It claims at most one
frame per progress check and never offers the selected task. It checks
the borrowed mapping before consuming the yield, then restores the selected
root, thread pointer, fault address and any live fallback timer before
publishing the result. A failed mapping check leaves the original trap
intact. The CPU 0 field of `smpsteal` counts successful resumptions here.
Run `proctest refill` to keep nine processes runnable across successive
yields and explicit process-group queries. Over several runs, the CPU 0
increase in `smpextra` must not exceed the number of jobs started elsewhere
(the increase in RUN minus the increase in CPU0 from `smplocal`).
During independent launches and after GO in gated process batches,
CPU 0 can account and queue completed peers while other tasks run.
It polls the return bits independently of worker completion. The last
owner publishes each bit after detaching the root and saving the frame.
A worker can publish its first result before draining the queue. A yield
offered to other CPUs stays private until the claimant releases it or all
workers join. `smpdetach` counts mailbox results copied while the source
CPU still had not reported FINISHED, including the selected task when
it ran remotely. Queue jobs and CPU 0's own frame have no worker mailbox.
When CPU 0 ran the selected task it tries one claim before waking a
sleeping worker. While another worker is outstanding, CPU 0 can wake a finished worker
whose original frame has been released. It checks yielded queue jobs
before peer mailboxes and excludes the CPU that ran the first interval.
The search starts after the last destination, even across groups. CPU 0
claims the frame in the same queue used by active workers, adds the
destination back to the pending mask and sends the source kind and index
via the worker command and SGI. The destination publishes the result and
reports FINISHED again. `smpredis` counts resumed tasks by destination CPU
within `smpsteal`. Its queue job subset, `smprejob`, also counts toward
`smpextra`. Compare deltas for each CPU across repeated `proctest refill`
runs with `python3 check_workers.py --seconds 60`.
The original time grant and one-resume limit still apply. The coordinator
joins every outstanding CPU before reusing roots or starting a new group.
After a worker detaches, CPU 0 can retire an ordinary peer's timer IRQ
directly. It commits the CPU charge and PC against the task's dispatch
epoch, saves the full frame and thread pointer, and suppresses syscall
reply injection on re-entry. Other pending exceptions retain their slots.
A new group can start before all saved exceptions have been consumed.
Preview stops at the first pending PID and root and reserves space for
every new peer. `smppipe` shows such launches (RUN), the sum of occupied
slots at those launches (HELD), and directly retired interrupts (IRQ).
An expired claim publishes the original trap. `smpfinish` counts early
peer results (EARLY) and all timed peer results (ALL), excluding the
selected task. `smpearly` reports the overlapping subsets of early
migrations (MOVE) and early queue jobs (QUEUE). Unclaimed
frames return to the scheduler with their original SVC intact. The CPU subtracts
time already used from the original grant and retains the wall deadline.
If either limit has expired, the coordinator handles the yield. Each
execution interval is charged separately. The overlap diagnostic uses
the last interval of a resumed task so time spent waiting never counts as
execution. `smpyield` counts local resumptions and `smpsteal` counts
migrated resumptions by destination CPU. Further yields
return to the coordinator until a timer preemption or another centrally
handled syscall ends the sequence. This prevents a spinning task on the
fastest lane from repeatedly gaining an extra turn.

In either case CPU 0 can also submit the selected process's
register-only CALL to the POSIX server while a peer is still running.
The scheduler checks ownership, pending work, filters and deadlines in
`can_submit_worker_call`. The usual syscall handler delivers or queues the
message in FIFO order. The saved frame records submission so the coordinator
cannot replay the trap. Selecting the receiver and switching address spaces
still wait for all workers to finish. Run `proctest calls` with nine
processes or `proctest duo` with just two. Compare `smpcall` before and
after to count early submissions. With at least two workers, both tasks
in the latter test run remotely when scheduled together. In a gated launch,
a partial start or rejected mapping before GO cancels the group without
submitting IPC. In an independent launch only frames that ran can submit.

For each unfiltered application the coordinator also snapshots the group
and session IDs as visible in its PID namespace. These identities stay frozen
until all workers join. During this interval `getpgid(0)` and `getsid(0)`
can use that snapshot on the executing CPU without renewing its deadline.
Filtered calls and nonzero PIDs still go through the scheduler. `proctest
queries` compares both paths in two processes with different groups.
For process and thread CPU clocks the worker adds the current running
interval and any pre-yield interval to the snapshot. Waiting to resume
on another CPU adds nothing. `proctest clocks` checks both clocks across
yields and compares the process clock against an explicit PID lookup.
`smpquery` reports local replies (READ) and slices ending on IRQ after a
local reply. Elapsed time in these slices is charged as application time.

On the normal tablet and QEMU process profiles, each resident worker
tries to claim Group 1 SGI 1 before enabling translation. CPU 0 publishes
the next command to each mailbox, then [targets the workers](ipi.rs) using
the board affinity map. Independent launches send one SGI per cluster.
`smpipi` counts target CPUs, so each send can be matched against the
individual acknowledgements. The detached worker waits in WFI with IRQs masked.
It acknowledges and completes the SGI before reading NEXT or STOP, even
when the command was already visible. STOP restores the saved group and
priority before power-off. If the SGI was already enabled, pending, active
or unavailable, the worker keeps the WFE/SEV path. The QEMU process check
compares SGI targets with acknowledgements and completions per CPU.

Use the matching installed `proctest` with the `workers` and `queues` operands. From this
directory, `python3 -B check_workers.py --seconds 60` runs the workload over
paired USB without flashing. It first runs `proctest cputimer` alone and
requires two or more application IRQs on CPU 0 without starting workers.
The test alternates eight children with the same children plus a runnable
parent. `smpqueue` reports the worker mask and cumulative extra slices
completed. Each nine-process invocation must advance that count.
Each invocation must return zero, overlap all
eight applications, interrupt application code on every CPU and finish with
all seven secondary CPUs offline. The `smpstat` command reports batches with
at least seven overlapping slices (O) and per-worker IRQ counts. `smpfull`
reports eight-way overlap (ALL) and CPU 0 application timer IRQs in full
batches (I0). `smpsolo` reports CPU 0 application IRQs outside batches (LOCAL).
`smppower` reports cumulative resident worker starts and stops. `smpipi`
reports targeted commands sent (TX) and completed by workers (RX).
The stress check requires matching counts and more than seven deliveries
per run so shutdown alone cannot pass. All counters are hexadecimal.

### TB128FU two-worker preemption experiment

Back up the [sealed working build](../../../docs/alpha.md) before building.
From this directory run `make apps COMMANDS=proctest` and then
`make monitor WORKER_PROBE=1` in the same private build tree. This embeds
the signed test program so the experiment leaves the installed utilities
alone. Only this diagnostic console provides `smpirq`. It disables automatic
dispatch to the seven workers.

After updating the development tablet, use a fresh boot with all secondary
CPUs offline. Run `python3 -B usb_debug.py run smpirq` once. The privileged
console requests Group 1 delivery, runs `proctest preempt`, stops workers
and disables forwarding. CPU 0 keeps IRQs masked. ARE stays set until reset.
The test can hang if a worker fails. Keep fastboot recovery available.

Expect positive hexadecimal application timer IRQ counts I1 and I2 on CPUs
1 and 2, a positive batch count N and at least one overlapping batch O.
R reports distributor cleanup and E reports the program exit status. Both
must be zero. Check `cores`, `bootroute` and USB status afterwards, then
restore the backed-up image. This checks two timed workers for one command.
It does not establish sustained preemption across all cores.

The first successful TB128FU run returned `I1=7 I2=7 N=8 O=8 R=0 E=0`.
On this device enabling affinity routing exposed pending bits `0x08280000`
on CPU 0 even with no enabled or active local sources. The probe leaves
those bits alone and rejects other nonzero pending masks.

After loading an ordinary tablet build, the authenticated USB console accepts

```sh
python3 -B os/arch/arm64/usb_debug.py run health
python3 -B os/arch/arm64/usb_debug.py run battery
python3 -B os/arch/arm64/usb_debug.py run powerdiag
python3 -B os/arch/arm64/usb_debug.py run busdiag
python3 -B os/arch/arm64/usb_debug.py run battfifo
python3 -B os/arch/arm64/usb_debug.py run chgdiag
python3 -B os/arch/arm64/usb_debug.py run cores
```

[Health](../../drivers/khaje/src/health.rs) reports the hottest valid TSENS
channel in Celsius and the two requested CPU rates in kHz. `off` means the frequency controller
is disabled, `alt` means its alternate clock rate is unknown, and `n/a`
means no valid sample. EL1 maps these pages read-only.
The optional `battfifo` diagnostic needs idle, clocked, firmware-configured
GENI I²C FIFO engines. It queries BQ27541 and checks the BQ25890 part number
before reading its charge phase. It does not configure charge limits or OTG.
The [board adapter](tb128fu/battery.rs) limits these transfers to two buses.
These commands are diagnostics. They do not implement thermal or charge control.

Use `powerdiag` to see TSENS control and readiness, then enable, requested
index and LUT entry for each CPU domain. `busdiag` reports GENI firmware,
clock, activity and TLMM state for the gauge and charger in that order.
Each IO half-word holds the pin configuration in bits 0–9 and the sampled
level in bit 15, with SDA first. Missing resources report FFFFFFFF.

The `battery` command uses [fixed register selectors](../../drivers/khaje/src/battery.rs)
through [open-drain I²C](../../drivers/khaje/src/i2c.rs) on the validated
[TLMM pin groups](tb128fu/wires.rs). It checks the pinctrl handles, refuses
busy sequencers, waits for both lines to rise, and restores mux and latch
state when the probe exits. If the BQ25890 address does not acknowledge,
the adapter checks for a DTB-declared SGM41513 at 0x6b before reading its phase. No GPIO numbers or device addresses come from USB.

### Charger and CPU diagnostics

`chgdiag` returns a result, part register and status register for each
DTB-authorized address. All fields are hexadecimal. `--` means no
sample. A successful read has result 0. Results 1 through 7 indicate an
unavailable controller, busy bus, transfer failure, timeout, unrecognized
part, address NACK or unavailable pins respectively. Only an initial write
address NACK at 0x6a permits the fallback to 0x6b. The register selector byte
selects a read. No charge settings are written. The observed REG14 values
0x0c and 0x4c match the [BQ25898C](https://www.ti.com/lit/ds/symlink/bq25898c.pdf)
part field (001). The driver reads REG0B bits 4:3 for the charging phase.

`cores` queries [PSCI](psci.rs) AFFINITY_INFO at level zero. Values 0, 1
and 2 mean on, off and pending. CPU frequency controller enable bits are
independent of these states. For an explicit wake-up test use
`python3 -B os/arch/arm64/usb_debug.py run coretest`. The client checks
CPU 0, starts one offline secondary at a time, verifies the returned
affinity and waits for CPU_OFF. The results are MIDR values on success.
The loop stops at the first failure. FFFFFFFF means untested or unsupported.
The test requires the validated eight-core board topology. Secondary code
uses a dedicated EL1 mailbox and has no access to the scheduler through
this interface. The QEMU IRQ test repeats this cycle twice.

### Parallel CPU batch

Run `python3 -B os/arch/arm64/usb_debug.py run smptest`. The [coordinator](smp.rs)
starts all admitted secondary CPUs once with private EL1 stacks. CPU 0
participates in all five rounds. Each round must pass the checksum and
CPU power checks before another assignment. The last result is reported.
Each CPU runs its [share of 32 integer jobs](batch.rs) and waits for every
other CPU at the midpoint before finishing. This checks concurrent participation,
not throughput. IRQs stay masked on the workers. Normal process scheduling
and IPC remain on CPU 0. No user address or executable is accepted.

`CPU` is the completed CPU mask (FF on this tablet), `SUM` is the combined
checksum and `RC` is zero only after all secondaries power off and the sum
matches a serial calculation. Codes 1–5 indicate failed admission, incomplete
startup, round or shutdown timeout, incomplete work or a checksum mismatch. The QEMU
IRQ check simulates a delayed completion and 32 failed last launches on
4 and 8 CPUs before two full runs. CPU 0 keeps the previous batch's stacks
and mailboxes reserved until every accepted CPU publishes a final result
and PSCI reports it off. This includes workers from a timed-out batch.

### Isolating a cold CPU handoff

Run `python3 -B os/arch/arm64/check_apps.py --core-probe mmutest` first.
Each secondary starts alone under the boot console's TTBR0, checks SCTLR.M,
translates the fixed fixture as an EL0 read, checks that EL0 writes are
denied, and powers off. Then use `--core-probe el0test`. It repeats the
translation check on the same CPU launch before executing the four instructions
used by the QEMU IRQ test. The console supplies neither code nor addresses.

The USB commands `mmutest` and `el0test` report the pass mask in field 0
(expected FE), then results for CPUs 1 through 7. Zero means success and
FFFFFFFF means skipped. The first failure stops the sequence. Codes 1–4
mean launch refused, MMU disabled, wrong read translation or unexpected
write permission. An unexpected exception returns ESR (minimum 5). Codes
6–8 indicate wrong return PC, register/TLS mismatch or missing stack write.
Code 9 means the writable scratch translation failed or pointed to a
different physical page. These two probes use the console mapping.

With signed `proctest` and `execprobe` installed, run
`python3 -B os/arch/arm64/check_apps.py --core-probe childtest`.
The [monitor](monitor.rs) stops the direct child just after publication.
[Memory checks](tb128fu/memory.rs) require the active slot and TTBR0
including its ASID to match that child (code 10 on mismatch). Each
secondary checks the first published code page for EL0 read access and
write denial, then checks the private staging page for write access.
The same short fixture uses the first staging word, which CPU 0 saves
and restores before resuming the child. Only CPU 0 runs the application
in this test. Expect `fork exec waitpid OK`, mask FE, slot at least 2,
RC zero and exit status zero. On failure the first missing bit starting
at bit 1 identifies the failing CPU unless the slot check failed.

### Parallel return from fork

Run `python3 -B os/arch/arm64/check_apps.py --core-probe forkrun` with
signed `proctest` and `execprobe` installed. Once the service commits
the fork, the [scheduler](../../kernel/src/scheduler/round.rs) checks
that both process leaders are ready at the same return site with separate
roots. The peer must be next in the ordinary run queue. Real-time
scheduling and timed groups retain serial dispatch. [CPU 0](monitor.rs)
prepares the two different syscall replies.
CPUs 1 and 4 check their own translations and wait for a common release.
A failed launch or translation aborts both before user execution.

Each CPU resumes its actual application frame until its first synchronous
exception. CPU 0 dispatches each trap once when its process is selected.
The second trap is tied to a generation-tagged PID. P and C are parent
and child return PCs. DT measures overlap of the two dispatch windows
in virtual counter ticks, including entry and exception overhead. T is
the TLS base. D must reach 3 for both returns. RC 15 means admission
failed, 16 a saved context mismatch and 17 an unexpected return.
The ordinary scheduler remains serial outside this opt-in round.

If a worker fails to join, CPU 0 keeps its stack and root reserved until
reset. During the five-second countdown an already authorized USB log
reader can receive a terminal `DCHF` packet with the CPU, stage and PSCI
affinity state. Other requests stall. Stage 0 precedes worker admission,
1 precedes MMU activation, 2 begins mapping checks, 5 and 6 indicate
ready and rejected, 3 means the result was published and 4 indicates a
translation root mismatch. Stage 7 means the worker could still read a
user address after detaching, 8 requests the next assignment and 9 requests
shutdown. The report is best effort if USB is offline.

### Multiple POSIX processes on Lenovo

Run `python3 -B os/arch/arm64/check_apps.py --core-probe slotrun`.
The console runs the installed `proctest ready` with eight children.
It extends `proctest slots` with eight calls to `sched_yield` per child
before closing the writer. This keeps siblings runnable during later forks.
Only the published leader and its direct children can participate.
Exec, republication and slot reuse remove membership. CPU 0 checks
the eligible queue in order and dispatches at most 64 groups of two
to seven tasks to their next exception. A service, nonmember, shared
root or pending user action ends the prefix. CPU 0 takes the first
trap directly and saves up to six peer returns. A pending return
blocks another group. The scheduler matches both the full PID and
the address-space root before deferring signal handling. Processes
can resume in a different order if a peer is stopped. Replacing a
root discards its pending return. If that syscall blocks, a signal that arrived while its
result was queued can interrupt the wait.

When the leader runs, it retains CPU 1. Siblings prefer their previous
worker after a wait. A flexible task leaves its peer's sole preferred
CPU free when it has an equally good alternative. A new task starts
without a placement hint, including after reuse of a process slot.

Each worker records its counter interval around EL0 entry and return.
CPU 0 charges all intervals to their respective processes at join, before
handling the first trap. Processing a queued return adds only kernel time.
Waiting for the other CPU or the POSIX server adds no client user time.

Workers stay online while the CPU mask is unchanged. Before changing
the mask CPU 0 stops the previous group and waits for PSCI OFF.
After saving the trap and TLS, each worker switches to an EL1-only identity map on reserved ASID 255,
clears TPIDR_EL0 and invalidates the previous ASID locally. It checks
that the former PC and stack are inaccessible to EL0 before reporting
completion. Only then can CPU 0 reuse the process root. The next
assignment installs its TTBR0 and synchronizes instruction execution
with ISB. CPU 0 synchronizes instruction caches across the inner-shareable
domain when it publishes executable bytes. Cold startup still invalidates
the local instruction cache. RC 18 means
the parked group was lost. RC 19 means the delivered trap count differs
from the sum of all group sizes. Replacing the leader or collecting the result
stops all workers and waits for PSCI OFF. The QEMU check swaps the two
roots at the same virtual stack address while both workers remain on.

M is the participating slot mask, N the group count, X counts groups
with distinct starting PCs, S counts groups containing only siblings
and D counts delivered exceptions. Success requires all nine participants,
a siblings-only group, different PCs in at least one group, D greater
than twice N (at least one group wider than a pair), RC zero
and a successful pipe, private memory and waitpid check in the application.

After a successful run, use `python3 -B os/arch/arm64/usb_debug.py run slotstat`.
The console saves the last two ProcessResult words until the next slotrun
attempt or reboot. WIDTH is the largest group dispatched. PEAK is the
largest number of overlapping worker intervals within any one group.
The maxima can come from different groups. Both values are hexadecimal.
The host probe checks the two values against the group and delivery counts.

Workers read CNTVCT around round_enter. The overlap calculation assumes
the same counter offset on each CPU and counts intervals as [start, end).
It includes exception entry and return overhead. It cannot establish how
many user instructions ran simultaneously or the resulting speedup.

### Independent processes in QEMU

The [handoff adapter](handoff.rs) can start two to seven secondaries.
In the 4- and 8-CPU QEMU tests CPU 0 asks the scheduler for three or
seven consecutive eligible tasks. A service, shared address space or
pending user action prevents a batch. All workers must validate their
mappings before any enters EL0. The test rejects duplicate roots even
with different ASIDs, simulates a refusal to start the last CPU and
supplies a wrong stack mapping on the last lane. In both abort cases
the private markers must remain unchanged and all started CPUs must
power off before retry.

Two successful rounds keep the same workers online and migrate every
task. CPU 0 accounts for all slices before dispatching traps in queue
order. In the first round CPU 2 takes a timer IRQ while its peers yield.
Only the interrupted PC crosses the scheduler ABI. The task resumes on
CPU 3 with live 64-bit x0–x4 and x8, checks their upper bits, reads TLS
again and yields. Applying a syscall reply on resume would destroy the
register markers. The trace requires one IRQ and one SVC on CPU 2 for
these rounds and two SVCs on each other secondary. The test also checks
the private stack marker on each return. The same return buffer used by slotrun receives peers in reverse
order. The test rejects a stale PID and checks each trap is consumed once.

In QEMU the coordinator sends a one-use DispatchTimer for each unmasked
worker. A missing budget aborts the whole group before user entry.
The worker starts its CPU budget after the launch gate opens. The
absolute deadline for pending waits still runs during startup. The
earlier deadline goes through the boot CPU's compare-register helper.
The mixed test models 3 ms of work on CPU 1, checks the remaining 7 ms
on CPU 2 and rejects an early timer return. Tablet workers remain masked.

On 4 and 8 CPUs, `make -C os irq-check` also exercises two unrelated
processes chosen by the ordinary queue. The [test](user_round.rs)
starts separate addition and multiplication routines on CPU 1 and the
last CPU. Both enter with the timer armed and exchange 12 and 35
through a bounded handshake. The addition task reaches its sched_yield
SVC first. The timer interrupts the multiplication loop on the last CPU,
adding one more EL0 IRQ there. CPU 0 dispatches the syscall, saves the
interrupted frame and checks both after one queue rotation. Only the
product resumes. The [scheduler](../../kernel/src/scheduler/round.rs)
intersects the hard CPU mask with available CPUs and honors preferences
when possible. With both original CPUs withdrawn, the product migrates
to CPU 2. Its own sched_yield must complete once, with both
replies visible on the next rotation. The kernel checks the private
stacks, register values and TLS.

A second pair stays in EL0 for two timer expiries per task. CPU 0
rotates the queue, reselects both tasks and swaps the worker assignments
after each expiry round. Each task must make progress in both slices,
read back its own TPIDR_EL0 and yield exactly once on the final masked
resume before entering the IPC test. This adds four EL0 IRQs and two SVCs to the 4- and 8-CPU traces.
The QEMU IRQ test keeps the second pair online between slices. Each
worker configures its timer PPI before enabling translation, cancels
the deadline before parking on the idle root, and masks the PPI at
shutdown. No GIC MMIO is needed in the process or idle mappings.
The trace must show two consecutive IRQs followed by an SVC on each
worker without an intervening PSCI call. The mixed pair still tests
cold dispatch. Timed resident dispatch is unavailable on TB128FU.

On CPU 0 the IRQ check also switches between ASIDs 0 and 2 at one
virtual stack address, then reuses ASID 2 for a third root. After
parking it reassigns ASID 0 to the second root without an extra flush.
Eight EL0 read-modify-write operations must leave the backing words at
4, 103 and 201. See [process mappings](applications.md) for the boot
root checks and the separate worker invalidation rules.

On four and eight CPUs the test also keeps two workers online while
CPU 0 replaces code through a writable alias. Both must execute at the
same read-only virtual address and return 41, then 42, without restarting.
QEMU checks the handoff and results. It does not model physical cache
coherence on the tablet.

A timer return preserves the full AArch64 register frame. Only the PC
is recorded in the scheduler on interruption. Both the single migrated
loop and the paired loops check the upper bits of x0–x4 and x8 in EL0
before issuing a syscall. Syscall admission checks native-width arguments
before copying them into the 32-bit IPC ABI.

The same clients then call PID 2 with their saved results. An EL0
server on CPU 2 receives PID 3 followed by PID 4. Before each reply it
tries the other PID and checks for rejection. The scheduler must keep
the request pending for the original caller. Both clients migrate
before calling, return to their issuing CPUs after the wait, verify their private stack and the incremented reply (13 or 36), then
read their own CPU usage and yield. The reported user time must match
the sum of each client's own counter intervals, including both timer
slices. The trace counts six extra client SVCs and six server SVCs.
This exercises the kernel register IPC contract without a filesystem.

### Concurrent EL0 check after fork

Run `python3 -B os/arch/arm64/check_apps.py --core-probe pairtest` with
signed `proctest` and `execprobe` installed. The [monitor](monitor.rs)
waits for the published process to fork and for its child to be selected.
The [adapter](tb128fu/memory.rs) checks the private staging translations
and starts a bounded [EL0 routine](handoff.rs) on CPUs 1 and 4 under the
parent and child page tables respectively. Both store their CPU number
at the same virtual address, signal arrival and wait for the other CPU.
Success requires two SVC 7 returns, distinct private values in physical
memory, matching TLS markers and both CPUs offline. CPU 0 restores the
two staging words before resuming the original process frames. The
application itself continues under the serial scheduler.

PARENT and CHILD are distinct root slots, not PIDs. Expect RC zero,
`fork exec waitpid OK` and status zero. RC 1–5 indicate invalid roots,
launch failure, rendezvous failure, private data mismatch or TLS mismatch.
RC 24 indicates a paired preflight abort. The IRQ test also checks
that duplicate roots are rejected and both initial words are restored.

Run `python3 -B os/arch/arm64/check_apps.py --mixed-cores` for the
regression sequence on a fresh boot. Start with a parallel fork before
the ascending MMU sweep. Starting CPU 5 before CPU 4 on a fresh tablet
left CPU 4 in PSCI ON_PENDING at stage 0 on a later sweep. Both paired
commands therefore start the second cluster on CPU 4. After the sweep
the test alternates 20 paired checks and parallel fork returns with serial migrations
and checks both clusters. Each secondary uses its own aligned mailbox.
Translation checks run on the same activation as the corresponding EL0
slice. A failed check prevents entry into EL0.

### Switching one POSIX process between CPUs

Run `python3 -B os/arch/arm64/check_apps.py --core-probe migrtest` with
signed `proctest` and `execprobe` installed. This starts one direct child.
After publication, [trap return](main.rs) hands it to CPU 1. After each
SVC 0 the boot CPU handles the request and runs the normal scheduler.
Only when that same child is selected does the next CPU resume it.
The [handoff policy](entry_policy.rs) stops after CPU 7, on a failed
slice, slot reuse, exec replacement, republication or result collection.
CPU 0 alone owns scheduling and IPC. There is no concurrent user execution.

The reply shows CPU mask M (FE), number of returns N (7), final PC,
ESR E (56000000), TLS pointer TP and diagnostic R (zero). Code 12 means
TLS changed across a continuation and 13 means a return PC outside
application text or misaligned. Other codes follow `apptest`. A preflight
failure leaves the selected frame on CPU 0. An accepted slice is never
replayed. Check the process exit status as well as the mask and count.

### POSIX process handoff

With the signed `proctest` and `execprobe` installed, run
`python3 -B os/arch/arm64/usb_debug.py run cpuprobe`, then run `status`.
For two rotations run `python3 -B os/arch/arm64/check_apps.py --cpuprobe`.
Each invocation selects one secondary in order from 1 through 3.
CPU 4 completed one handoff, but the next attempt on CPU 5 ended in a
kernel fault. The second cluster remains excluded from this command.
The separate `python3 -B os/arch/arm64/check_apps.py --core-probe apptest`
runs one diagnostic launch on CPU 4 through 7 in rotation. First it
checks the published entry page and the current private stack translation
on the selected CPU. That same launch resumes the original loader frame
and runs the signed application to its first synchronous exception.
The console checks that the saved PC lies in application text, the
exception is SVC 0 and TP matches the loader's TLS address. RC 11 means
the saved SP was misaligned or outside the private stack. Other nonzero
preflight codes follow the child test. CPU zero means no transfer.
Check the exit status too. A successful preflight alone cannot pass.

A failed kernel check (`KERNEL FAULT`) and a Rust panic (`KERNEL PANIC`)
show the last 24 bytes of the source path and decimal line when available.
Registers under `LAST EXCEPTION` can refer to an earlier syscall.

`KERNEL VECTOR` shows the decimal VBAR slot and exception type, MPIDR and
ELR. IRQ/FIQ show SPSR and, for rejected IRQs already acknowledged by the
GIC handler, INTID. Other vectors show ESR and FAR. Interpret FAR only
when the exception provides a valid fault address. The QEMU-only probes
in `make check-process` compare the framebuffer for a panic, a failed
check, an EL1 breakpoint and a synthetic rejected IRQ with INTID 57.

The EL1 batch still uses both clusters. The
[monitor](monitor.rs) binds the request to the console's direct child.
After successful code publication the [handoff](handoff.rs) resumes that
child with the same TTBR0, registers, stack and TLS until its first synchronous
exception. CPU 0 waits for CPU_OFF, then handles the exception through the
ordinary trap path. The POSIX service stays on CPU 0.

The report shows the CPU number, saved PC and ESR in hex. CPU zero means
no handoff. A normal syscall returns ESR 56000000. Check both the report
and the application exit status. The command is diagnostic only. There is
no timer preemption. If the secondary accepts the frame and fails to
return it or power off within two seconds, the kernel displays the CPU
and last stage for five seconds and requests a normal PSCI reset. Stages
0–4 indicate waiting for entry, enabling translation, running EL0,
waiting for power-off or an unexpected TTBR0. A power cycle may still
be required if firmware does not reset or a different fault occurs.

## QEMU virt IPC check

Install Rust with the `aarch64-unknown-none-softfloat` target, Cargo, GNU
objcopy, make, timeout and qemu-system-aarch64. From the repository root run

```sh
make -C os arm64-check
```

The check boots `target/arm64/Image` and expects
`ARM64 EL0 IPC 41 -> 42 OK` on the PL011 UART and a successful semihosting exit.

Follow [_start and the two EL0 tasks](entry.S), [the EL1 adapter](main.rs)
and [Kernel::syscall_trap](../../kernel/src/scheduler.rs). The client sends 41 to
PID 2. The server receives it and replies with 42. The client also checks that
its saved x19 survived the context switch. The adapter keeps full integer frames
and translates the five message words and operation into the existing 32-bit ABI.

The [Image header](https://docs.kernel.org/arch/arm64/booting.html), linker
addresses and FDT bounds assume [QEMU virt](https://www.qemu.org/docs/master/system/arm/virt.html)
with 128 MiB of RAM, one CPU and EL1 entry. The test only checks the FDT header.
Both trusted tasks share memory with the kernel. Interrupts stay masked.
There is no MMU isolation, timer preemption, POSIX server or device discovery yet.
This image uses QEMU-specific addresses and semihosting. Do not flash it or
pass it to fastboot on a tablet.

## TB128FU hardware reference

Use Python 3 and the device-tree-compiler tools `fdtget` and `fdtoverlay`.
The [offline checker](tb128fu.py) reads a [v2 Android boot image](https://source.android.com/docs/core/architecture/bootloader/boot-image-header)
and a [v0 overlay table](https://source.android.com/docs/core/architecture/dto/partitions).
It accepts the observed 4096-byte page layout without a recovery overlay.
Run from the repository root with a new output directory.

```sh
python3 -B os/arch/arm64/test_tb128fu.py
python3 -B os/arch/arm64/tb128fu.py boot.img dtbo.img snapshot output
```

The snapshot consists of `board.txt` (model, physical size, SoC ID and DTB
index), `buses.txt` (sysfs driver symlinks) and `interrupts.txt` (Linux IRQ
table). See `observed()` for the expected fields. The tool checks the base
SoC ID and looks for Himax overlays with matching SPI address, chip select,
GPIO line, display bounds, UFS and DSI addresses. A different firmware may
reorder both tables. An incompatible base index stops the check. The tool
scans all overlay indices instead of carrying the running overlay index across
builds. It does not check PMIC variants, panel wiring, reserved memory or
firmware authenticity. Use the resulting trees only as driver references.
Keep vendor images and device captures out of Git.

## TB128FU console

Run `make -C os/arch/arm64 check-tablet` with the same toolchain and dtc.
The separate `target/arm64/tablet/Image` uses the same EL0 IPC exchange.
[Startup](entry.S) requires load address 0x40080000 and EL1 or EL2.
The [tablet adapter](tb128fu/mod.rs) checks the loader's FDT for Khaje 518,
the Himax 1200×2000 coordinate range, RAM and the 15 MiB continuous splash
reservation at 0x5c000000. It assumes the loader kept the panel active with
packed 32-bit pixels and a 4800-byte stride. It extends the
[MDA bitmap](../../../crates/hgc/assets/FONT.md) under CC BY-SA 4.0 with Russian glyphs.
After the IPC test the two tasks enter a separately linked [EL0 console](../../user/arm64/console.rs)
at 0x40500000. PID 1 uses the existing POSIX protocol over synchronous IPC.
PID 2 runs [Server::request](../../user/src/server.rs) with the boot descriptors
from [ArchiveMount](../../user/src/ninep/mount.rs). Its local
[TerminalConnection](../../user/src/ninep/terminal.rs) carries terminal data
through the 9P client and server. [The file adapter](../../user/arm64/storage/files.rs)
connects the same POSIX service to an ArchiveMount with tmpfs. A local
9P session dispatches requests to BootTrees with a fixed RAM buffer for
/tmp and an optional [UFS volume](#persistent-storage) at /data. The
[non-interactive shell](applications.md#shell-and-recipes) runs from /data/bin.
Scheduling remains cooperative and the two trusted tasks share memory.

After FDT validation the [tablet memory map](tb128fu/memory.rs) enables the MMU
and caches on one core. EL0 shares a single identity mapping with separate
privileged kernel pages. Code and working buffers use write-back RAM.
The splash framebuffer and dedicated DWC3 DMA page at 0x40800000 stay
uncached, as do the three UFS DMA pages at 0x40801000. Peripheral registers use Device mappings.

Volume buttons cycle through seven built-ins. A short power press runs the
selection. Release all keys between presses. UP measures elapsed time.
RTC, if available, shows the raw hardware clock modulo one day. The
[PM6125 adapter](tb128fu/pm6125.rs) uses SPMI observer reads for buttons and RTC, following the
[Linux v5 arbiter layout](https://github.com/torvalds/linux/blob/v6.12/drivers/spmi/spmi-pmic-arb.c).
The adapter checks the board mapping before using the captured APIDs.
Input is polled on one core during a blocking terminal read. This is a
short hardware test with active polling and no power management.

[The check](check_tablet.py) compares the full reserved area in QEMU guest RAM
against the console at seconds 0 and 1 at both entry levels. It checks a
wrong address too. A separate scripted image feeds volume and power levels
and checks the resulting uname and help output. QEMU does not model the
physical PMIC or its permissions. To include locally extracted trees, run from this directory

```sh
python3 check_tablet.py qemu-system-aarch64 ../../../target/arm64/tablet/Image \
  ../../../local-hardware/ZUI-15-reference/from-boot/candidate-*.dtb
```

QEMU supplies RAM and patches the memory node. This cannot verify physical
display scanout, the loader's placement or the panel stride.

The optional `boot-test` make target uses [AOSP mkbootimg](https://android.googlesource.com/platform/system/tools/mkbootimg/+/refs/tags/android-12.0.0_r1/mkbootimg.py)
in `target/arm64/tools/` and the public ZUI base tree at
`local-hardware/ZUI-15-reference/from-boot/base.dtb`. It builds a v2
container without a ramdisk. On P89990GA1 with S000020 ROW the bootloader
accepted the download but rejected the boot command with `unknown command`.
The same bootloader rejected a direct write to `boot_b`. Userspace fastbootd
accepted the write. On 2026-12-17, after selecting B and rebooting, the
operator saw both lines on the physical TB128FU display:

```text
DCPU-32   ARM64
EL0 IPC 41 -> 42 OK
```

The first IPC-only host image SHA-256 was
`e34b8fda5b5bfa1e9d6af4639b6a2094cc9e701952c3d3cfd8b411f1fcc90dc7`.
Partition readback was unavailable. Slot A was still marked successful
immediately before reboot. The experiment does not mark B successful,
so repeated boots may exhaust its retry count. This was a single IPC
test on one unit. It did not establish reliable cold boot or recovery.


## Persistent storage

On the provisioned TB128FU, try these commands in the USB shell.

```text
put /data/a HELLO
sync
ls /data
data
usb
cksum /data/a
```

Select `data` with the volume buttons or run `files /data` over USB.
The panel displays up to 16 entries and previews the first 40 bytes of
short text files. Use `ls /data` for the whole directory. After a reboot,
repeat the checksum before changing the file. The temporary directory
stays separate and is cleared by reboot.

[UFSHCI](../../user/arm64/storage/ufs.rs) uses the idle firmware-initialized
controller, LUN 0, one synchronous transfer slot and 4096-byte pages.
`ufs` reads controller registers. `ufspt` verifies both GPT copies and
reports the start and length of userdata in hexadecimal pages. The driver
requires the measured capacity and partition bounds of this specific unit.
It refuses writes outside that range. A timeout disables transfers until
reboot. [The volume adapter](../../user/arm64/storage/volume.rs) translates
512-byte sectors with read-modify-write and issues SYNCHRONIZE CACHE on flush.
Run `make check-volume` here to check the boundary blocks and remount a
formatted in-memory volume.

[PID 2](../../user/arm64/storage/files.rs) mounts the existing Rust exFAT filesystem
through ExfatExport and PlacedTree. If verification or mounting fails, the
RAM session stays available. Normal images never format storage. The separate
installer built with `make monitor CONSOLE_FLAGS="--cfg provision"` disables
mounting and includes a destructive `format userdata` command for initial
setup only. It refuses existing exFAT signatures. Formatting replaces
filesystem metadata and does not securely erase the medium. Never use the
installer as the daily image.

## GPI file panel

Select `gpi` and press power, or run `python3 -B usb_debug.py run gpi`.
The panel occupies the diagnostic area below the console. Try
`put notes.txt hello` and `rm notes.txt` in the USB shell. The panel
refreshes after each change. Select `usb` to restore controller diagnostics.
For interactive browsing, select `files` or run `python3 -B usb_debug.py run files`.
Volume buttons move through the entries and `Close`. Power opens the selected
file read-only and another press returns to the same entry. Select `Close`
and press power to return to the console. An empty directory starts on
`Close`. USB commands stay available. A `put` or `rm` command returns focus
to the start of the list. The preview uses the same POSIX reads as `cat`.

[The panel](../../user/arm64/terminal/panel.rs) lists /tmp or /data with the same POSIX
directory reader as `ls`. PID 1 uses the existing GPI presentation space,
device rectangle fills and Hercules image font on a 540×300 indexed surface.
GPI uses [Vello CPU](../../gpi/src/coverage.rs) for coverage. On first
use PID 1 [opens and maps](../../user/arm64/requests.rs) a single XRGB8888
collection through POSIX, `/dev/sysmem` and `/dev/sysmem-buffers/ID`.
PID 2 [hosts StandardDevices](../../user/arm64/storage/files.rs) over local 9P.
The mapping pins 651264 bytes from the 1 MiB heap for the rest of the boot.
The two trusted tasks share the identity map. Only a whole, page-aligned,
writable grant from PID 2 is accepted. This is a RAM collection, independent
of the emulator's fixed-size `/dev/sysmem-gpu` DMA aperture.

PID 1 expands the palette into the mapping and records one changed span
per row. A synchronous DC4 terminal write blocks PID 1 while PID 2 presents
those spans through ColorScanout at 2× scale, checking the upper pixel
pair in each 2×2 block. Hiding the panel or failing verification forces
a full repaint. Scanout still uses the loader's framebuffer. Run
`python3 -B usb_debug.py run sysmem` before and after `run files` to see
`unmapped` change to `XRGB8888 540x300`.

With an empty tablet directory, run `python3 -B usb_debug.py run 'put tap.txt HELLO'`
then `python3 -B bench_panel.py`. The [benchmark](bench_panel.py) expects
only that fixture and leaves it intact. It reports five USB command-to-prompt
times after one warm-up round. These include IPC and USB latency and do
not measure physical touch or display refresh.

[The page source](../../user/arm64/pages.rs) backs the guest allocator
with a fixed 1 MiB pool. This allocator assumes single-core execution
without preemption. The panel is a console view without a window manager.

## Adreno 610 diagnostics

Run `python3 -B usb_debug.py run gpu`. The [board probe](tb128fu/adreno.rs) reports
properties from the loader FDT. In `GPU FDT 7FFF CPU GPI`, bits 0–3 match
the chip ID, register range, compatible string and status, bits 4–5 GPUCC,
6–8 the SMMU, 9–10 the ZAP name and PAS ID, and 11–12 the no-map reservation
at 0x55615000. Bit 13 checks the eight clock names and the five GPUCC
references against the local controller phandle and Khaje clock indices.
Bit 14 checks the KGSL IOMMU register range, user offset and two context
links against the SMMU phandle. The [two-cell SMMU format](https://github.com/torvalds/linux/blob/master/Documentation/devicetree/bindings/iommu/arm%2Csmmu.yaml)
uses a stream ID and mask. The reference has user (0, 1) and secure (2, 0).
Bit 15 flags repeated matches and suppresses both link checks. These are
passive diagnostics. They grant no MMIO or DMA access, and CPU GPI still
renders the display.

### GPUCC on the tablet

From this directory use the paired USB monitor. Only the trusted console
can request these operations. The page at 0x05991000 stays inaccessible
to EL0. The boot path checks the CX and GX domain ranges and status,
the CX hardware-status link and the board's clock-disable wait value.
It performs no GPU register transactions during boot.

* `python3 -B usb_debug.py run gpucc` reads seven hexadecimal words.
  CX and GX are GDSCRs, HW is the CX hardware status, AHB, GFX and GMU
  are branch registers, and CFG is the GFX clock source configuration.
  Check bit 31 of HW for CX power and bit 0 of each GDSCR for a
  software collapse request. CFG alone cannot establish the running rate.
* `python3 -B usb_debug.py run gpuset` explicitly applies the idle timing
  fields from the [Khaje clock driver](https://github.com/mi-sdm680/android_kernel_xiaomi_sm6225/blob/HEAD/drivers/clk/qcom/gpucc-khaje.c)
  and [GDSC driver](https://github.com/mi-sdm680/android_kernel_xiaomi_sm6225/blob/HEAD/drivers/clk/qcom/gdsc-regulator.c).
  Both domains must be collapsed, with graphics and GMU branches stopped.
  Check with `gpucc` again. CX bits 15–12 should be 8 and GMU bits 11–4
  should be 0xff. The monitor verifies writes and attempts rollback on
  mismatch while the domains remain idle. Stop on a restore failure.
* `python3 -B usb_debug.py run gpurpm` checks the read-only
  [RPM GLINK directory](https://github.com/torvalds/linux/blob/master/drivers/rpmsg/qcom_glink_rpm.c)
  and reports TX and RX offsets and lengths in hexadecimal. The command
  leaves FIFO cursors untouched. No voltage vote is sent.

### PM6125 S3 request

The [RPM transport](../../drivers/khaje/src/rpm.rs) is the sole APPS GLINK client in this
experimental boot. The kernel checks the RPM queue layout and the
Bengal APCS mailbox link, the CX parent and the S3 resource before
enabling the two commands below. Neither command runs during startup.

1. `python3 -B usb_debug.py run gpulink` negotiates version 1 without
   intents and opens `rpm_requests` in both directions. It does not
   reset either ring or request power.
2. `python3 -B usb_debug.py run gpuvote` requests the active-set S3 floor
   on `rwcx` resource zero. The [regulator driver](https://github.com/mi-sdm680/android_kernel_xiaomi_sm6225/blob/HEAD/drivers/regulator/rpm-smd-regulator.c)
   distinguishes `vfl` from the ordinary `vlvl` key. The only allowed
   [level](https://github.com/mi-sdm680/android_kernel_xiaomi_sm6225/blob/HEAD/include/dt-bindings/regulator/qcom%2Crpm-smd-regulator.h)
   is LOW_SVS (64). This is a shared rail. Do not use this standalone
   client alongside another APPS floor voter.

For diagnosis, `python3 -B usb_debug.py run rpmhdr` returns the last four
received [GLINK](https://github.com/torvalds/linux/blob/master/drivers/rpmsg/qcom_glink_native.c)
header pairs, oldest first. Each pair holds command and channel/version
in the low and high halves of the first word, followed by the parameter.
For OPEN, only its low 16 bits encode the channel name length. The
diagnostic does not include message bodies or advance the RX ring.

The [RPM reply](https://github.com/torvalds/linux/blob/master/drivers/soc/qcom/smd-rpm.c)
must match the negotiated remote channel and the request ID. A successful
response confirms acceptance only. It does not measure the S3 voltage
or establish that CX or GX is powered. Repeating the commands returns
the cached result for this boot. The code never sends a release or a
sleep-set vote. A timeout leaves the request outcome unknown and blocks
further transactions until reboot. No PLL, GPU core or DMA access is
enabled by either command.

### Adreno power domains

After a successful `gpuvote`, use the following USB commands in order.
The monitor never runs these transitions at startup.

1. `python3 -B usb_debug.py run gpucx` prepares idle timings and requests
   CX power. It polls the separate HW register for up to 500 iterations.
   Check `gpucc` for HW bit 31 set and CX bit 0 clear.
2. `python3 -B usb_debug.py run gpugx` requires confirmed CX, idle clocks
   and a clamped GX domain. It pulses the GX block reset, releases the
   clamp and requests GX power. Check `gpucc` for GX bit 31 set and
   bit 0 clear. The GX poll limit is 100 iterations.

Each poll waits at least one microsecond. A successful repeat checks
status without another reset. The requests stay active until reboot.
On a power timeout the monitor attempts to withdraw the affected request
and blocks retries. Reboot after a timeout or restore failure. These
commands leave PLLs, graphics clocks, core registers and DMA untouched.

### XO bring-up and core readback

After `gpugx`, use the paired monitor in this order.

1. `python3 -B usb_debug.py run gputree` reads the [GCC configuration
   bus](https://github.com/mi-sdm680/android_kernel_xiaomi_sm6225/blob/HEAD/drivers/clk/qcom/gcc-khaje.c)
   branch, GX XO, CXO, GMU source and GMU/GFX command registers.
   The GFX source is CFG in `gpucc`.
2. `python3 -B usb_debug.py run gpuclk` requests the configuration bus,
   GX XO, CXO, GMU and GFX branches only with both muxes on XO. Check
   RC=00000001 and verify bit 0 set and bit 31 clear for each branch
   using `gputree` and `gpucc`. RC 0 indicates missing RPM approval,
   2 a refused state, 4 a failed restore and 5 a failed start. Reboot
   after a failed start or restore. No PLL or mux is programmed.
3. `python3 -B usb_debug.py run gpuread` rechecks the domains and clocks
   before reading [A6xx registers](https://github.com/torvalds/linux/blob/master/drivers/gpu/drm/msm/registers/adreno/a6xx.xml)
   from two EL1-only pages. RBBM is RBBM_STATUS. T0 and T1 sample
   the low word of CP_ALWAYS_ON_COUNTER at least 100 microseconds apart.
   An advancing counter demonstrates register access, not command execution.

### SMMU handoff and firmware staging

After `gpuclk`, run `python3 -B usb_debug.py run gpusmmu`. The monitor
checks the four clock links, requests MEMNOC, SNOC and the HLOS SMMU
clock vote, and leaves these requests active on success. AHB must
already be running. The Lenovo tree specifies `qcom,skip-init`.
This command only reads GR0. It performs no reset, fault clear,
context programming or DMA.

I0–I2 are [ARM SMMUv2 ID registers](https://github.com/torvalds/linux/blob/master/drivers/iommu/arm/arm-smmu/arm-smmu.h),
CR is sCR0 and FS is sGFSR. S0 and S1 describe stream IDs 0 and 1.
The high byte gives the matching SMR index or FD for unsupported layout,
FE for multiple matches and FF for no match. The remaining bits contain
the low 24 bits of S2CR for a unique match. A match alone does not grant
ownership of the corresponding context bank.

For the optional firmware test, place the six files named in
[adreno.sha256](adreno.sha256) from the
[ZUI 15 reference](https://github.com/lenovo-sm6225-devs/lenovo_tb128fu_dump/tree/901ef08a03c8399b7ba909eb2a31e68fd66eb512/vendor/firmware)
in `local-hardware/ZUI-15-reference/adreno/` and run
`make -C os/arch/arm64 check-adreno`. The [Rust check](../../user/arm64/adreno_firmware.rs)
compares split ZAP segments with the ELF and checks the SQE payload after
the four-byte header. These files stay outside the boot image.

With the guest std toolchain installed, run the following from this directory.

```sh
make adreno-app
python3 -B apps.py install adrenofw
python3 -B usb_debug.py run adrenofw
```

The local signed ELF in `/data/bin/adrenofw` contains the pinned MDT,
ZAP segment and SQE file. Keep that binary private. It builds a page-aligned
image with a [CP_ME_INIT packet](https://github.com/torvalds/linux/blob/master/drivers/gpu/drm/msm/adreno/a6xx_gpu.c)
in process memory, checks its contents and exits. The buffers disappear
on exit. The monitor separately loads authenticated inputs from this ELF.

After `gpuclk`, use `python3 -B usb_debug.py run gpubank` to inspect
[the Adreno context bank](https://github.com/torvalds/linux/blob/master/drivers/iommu/arm/arm-smmu/arm-smmu-qcom.c).
F bits 0–3 identify valid stream entries. Bit 8 means a translating
entry references bank zero. Bit 9 indicates a global fault or a user
route already present. CB, VA, S, A, T and FS are CBAR0, CBA2R0,
SCTLR, ACTLR, TCR and FSR. Bits 10–9 of CB_FSR report the translation
format. A value of 0x400 alone does not indicate a fault.
Avoid overwriting any inherited context.

With the signed app installed, `python3 -B usb_debug.py run gpumap`
reads the ELF through the console loader, verifies its authentication
tag and the pinned SQE digest, then copies the code to a persistent
EL1 buffer for this boot. The [stage-1 image](../../drivers/khaje/src/gpu_memory.rs) has three
private table pages. Only the eight read-only SQE pages at 0x10001000
allow instruction fetch, following the [KGSL microcode flag](https://github.com/mi-sdm680/android_kernel_xiaomi_sm6225/blob/HEAD/drivers/gpu/msm/kgsl_iommu.c).
It also maps a read-only command page at 0x1000a000 and one writable result page at
0x1000c000. Holes separate the ranges. A repeat checks the existing image.
This step leaves the tables offline. No TTBR or stream entry is changed.

Use `python3 -B usb_debug.py run gpubind` to configure the disconnected
bank after `gpumap`. Only GR1 and CB0 are written by
this step. It requires disabled translation, unassigned CBAR and CBA2R,
idle TLB synchronization, no valid SMR and no fault. The [context setup](https://github.com/torvalds/linux/blob/master/drivers/iommu/arm/arm-smmu/arm-smmu.c)
uses a 39-bit input, 32-bit physical output and 4 KiB pages. It checks
the configuration and root address, invalidates ASID 0 and waits for
TLB synchronization before enabling translation. Repeat `gpubind` for
readback. Reboot after a failed write or sync. No stream is connected
to CB0, so register readback cannot establish that GPU DMA works.

### A610 command processor

Use the paired USB monitor after `gpubind`. The monitor maps GR0 and
the RBBM, CP and GBIF pages writable only at EL1. The commands accept
no addresses, register values or packet contents from USB.

1. `gpucp` reads SQE control, ring read and write pointers, RBBM status,
   interrupt status, CP interrupt status and CP fault. RC is the result
   of the requested operation.
2. `gpuroute` requires all SMRs invalid, unmatched streams configured to
   fault, and verified CB0. It writes S2CR0 before enabling SMR0 with
   mask 1 and ID 0. Check `gpusmmu` for S0 and S1 both zero. SID 2 stays
   outside the match. Use `gpubank` for routed status.
3. `gpustart` programs the [A610 command processor](../../drivers/khaje/src/adreno_cp.rs)
   and submits only the nine words of CP_ME_INIT. RC 1 requires R and W
   both 9, idle status and no observed CP or SMMU fault. Repeats only
   recheck completion. On failure, `gpufault` reports CB0 FSR, the low
   and high address words, FSYNR0/1, SID and global fault status without
   clearing a fault. Reboot after an unsuccessful submission.
4. `gpuzap` checks the pinned MDT and ZAP segment in the signed ELF.
   The ZUI reference differs from ROW. Only [Qualcomm PAS](https://github.com/torvalds/linux/blob/master/drivers/firmware/qcom/qcom_scm.c)
   can authenticate the segment. ZAP 0 indicates missing prerequisites,
   1 success, 2–5 the support, initialization, memory setup or authentication
   step that failed. A PAS attempt is cached until reboot. No fallback
   switches security mode. The monitor uses one 4 KiB page of the validated
   GPU reserved region and a separate EL1 metadata buffer.
5. Run `python3 -B usb_debug.py run gpuwrite`. After PAS success the
   monitor publishes the [PM4](https://github.com/torvalds/linux/blob/master/drivers/gpu/drm/msm/registers/adreno/adreno_pm4.xml)
   CP_SET_SECURE_MODE(0) packet and waits for idle at word 11 before
   submitting CP_MEM_WRITE to 0x1000c004. The CPU invalidates its cache
   line and checks the marker and the two adjacent zero words. Expect
   `RC=00000001 DATA=A610DC32 R=0000000F W=0000000F`. RC 9 means the
   queue advanced but the guarded write was not verified. Repeats only
   inspect the result. Reboot after a failed submission. This checks DMA
   to private memory without touching the display.
6. After `gpuwrite`, run `python3 -B usb_debug.py run gpufill`. A fixed
   [A6xx 2D clear](https://github.com/chaotic-cx/mesa-mirror/blob/main/src/gallium/drivers/freedreno/a6xx/fd6_blitter.cc)
   uses CP_BLIT on a 64×15 linear RGBA8 surface at 0x1000c100. The
   rectangle starts at (11, 3) and spans 32×8 pixels. The two flush events
   write completion values to 0x1000c040 and 0x1000c044. RC 1 requires
   both values, the original marker, all 256 colored pixels and zeroes
   everywhere else in the page. DATA reports the first rectangle pixel
   (FFE08020). Repeat calls verify the page without submitting more work.
   The console and GPI continue to use CPU rendering.

Operating frequency selection, drawing commands and a Vello GPU backend
remain outstanding.

An isolated Cargo check for `aarch64-unknown-none-softfloat` with
`vello_gpu` 0.4.0 or 0.5.0, default features disabled and only `wgpu`
enabled, fails with E0463. The target dependency through `wgpu-core` and
`naga` pulls in `naga-types` 30.0.2 with `std`. Both versions also enable
`vello_common/std`. A native port must address those dependencies in
addition to supplying a hardware backend.

## Himax input

On a matching TB128FU the sensor starts automatically. To inspect its status
and open the browser from USB, run these commands from this directory.

```sh
python3 -B usb_debug.py run touch
python3 -B usb_debug.py run files
python3 -B usb_debug.py run tstat
```

The first probe borrows GPIO 0–3 and 80 for software SPI and active-low
interrupt sampling. The console reads the event stack once per input
tick (nominally 100 Hz) even when the interrupt pin is high. GPIO 86 is sampled only. An unrecognized chip ID restores
the pins. The driver leaves the physical reset pin alone. For ICID 83102E00,
the loader's chosen boot arguments must identify the BOE or BOE TG
panel. [The build helper](himax_firmware.py) extracts the two SHA-256
pinned 128 KiB payloads from the private ZUI boot reference. Without that
reference QEMU can still build, but hardware startup is unavailable.
The adapter transfers only the matching firmware to volatile controller
SRAM, reads it back and waits for the algorithm overlay request and
reload acknowledgement. Keep the resulting image local.
The Khaje WEST register layout follows the
[Khaje pin controller](https://github.com/mi-sdm680/android_kernel_xiaomi_sm6225/blob/spes-r-oss/drivers/pinctrl/qcom/pinctrl-khaje.c).
The [SPI adapter](tb128fu/himax.rs) runs in PID 2. The [contact decoder](../../user/arm64/terminal/touch.rs)
checks ten slots. A single contact generates a tap on release. Sliding two
fingers vertically by 96 physical pixels steps through the selection. A second
finger cancels the tap. Both use the same POSIX and 9P input as the buttons. PID 1 maps the
physical coordinates into the doubled GPI surface. In the console a tap
opens the browser. Tap a file, then Back to return, or Close to exit.
Volume and power remain usable.

`touch` prints the hexadecimal ICID, reset and IRQ levels, then the last
accepted X and Y as two 16-bit hexadecimal values. Before the first contact
the last field retains the first four raw bytes of a possible contact. On a startup failure
both commands instead return ICID, pin levels and a word containing panel
variant, failure stage and the low 16 bits of MCU status. Stages 01–02
mean missing panel identity or firmware, 03–04 indicate safe mode or layout
failure, 10–1A indicate a readback mismatch and 05–08 cover handshake,
overlay and reload failures. Stage 09 means resume notification failed.
Values are hexadecimal.

`tstat` shows the IRQ-low sample count and total reads (16 bits each),
the same pin levels, then the point status byte,
checksums over 56 and 68 bytes and byte 55. A frame count alone does
not establish working input.

The following read-only diagnostics each return two register values with
the same pin levels between them. Use `tinfo` for the firmware version
and contact configuration, `tmode` for the MCU state and AP suspend flag,
`tfwst` for reload and firmware status, and `tdiag` for the firmware debug
word and overlay handshake.

## USB monitor

Keep a trusted Linux host connected during boot. The first terminal read
starts USB automatically. Select `usb` to see status.
The screen shows the probe result above the command history. A waiting
controller still needs host enumeration. Online means SET_CONFIGURATION
was received. From this directory on Linux with usbfs access, run

```sh
python3 -B usb_debug.py --follow
python3 -B usb_debug.py --key down --key power
python3 -B usb_debug.py run "echo hello"
python3 -B usb_debug.py run "put note hello"
python3 -B usb_debug.py run ls
python3 -B usb_debug.py run "cat /tmp/note"
python3 -B usb_debug.py run "rm note"
python3 -B usb_debug.py shell
python3 -B usb_debug.py screenshot
python3 -B usb_debug.py status
python3 -B usb_debug.py regs
python3 -B usb_debug.py break
python3 -B usb_debug.py step
python3 -B usb_debug.py continue
python3 -B test_usb_debug.py
```

Use `run` for one command or `shell` for a prompt. Type `exit` or press
Ctrl-D to leave the host prompt. The tablet accepts `uname`, `uptime`,
`help`, `usb`, `gpi`, `files`, `echo TEXT`, `ls`, `put NAME TEXT`, `cat NAME` and `rm NAME`.
Bare filenames use volatile /tmp. Use an absolute /data path to persist a file. The put command replaces the file.
Commands accept up to 96 UTF-8 bytes. The screen shows the first 23 cells per row
with ASCII and Russian letters. USB returns the full line within the log buffer. The host submits indexed bytes followed by a
newline. Disconnecting or pairing again discards unfinished input.
[PID 1](../../user/arm64/console.rs) reads the line via POSIX and 9P
and dispatches the same built-ins as the buttons. The prefix on typed
lines keeps a literal `p` or `b` distinct from power and break events.
Type `apps` to list the [installed ELF programs](applications.md).
Use `status` for the last program exit code. See [application coverage](applications.md).
For example, try `put a HELLO`, `cksum /tmp/a`, `head /tmp/a` and `unlink /tmp/a`.
The original Rust entry functions receive a StartBlock with space-separated
arguments and a session locale environment. Try these commands in order.

```text
locale -a
LANG=ru_RU.UTF-8
locale decimal_point
LC_NUMERIC=C
locale decimal_point
LC_NUMERIC=
put /tmp/r Привет мир
wc -m /tmp/r
cut -c1-3 /tmp/r
```

The decimal point changes from comma to period. Clearing an override restores
the inherited setting. The default after reboot is `LANG=C.UTF-8` with
`LOCPATH=/data/locale`. Use `LC_ALL` to override every category.
Legacy locale encodings affect guest programs. The console expects UTF-8.
Commands use their own heap and share PID 1 descriptors. File inputs for streaming tools use a single
component under /tmp or /data. The console retains stdin for events. The prompt
loads individual executables by name. Shell quoting, pipes and redirection are unavailable.

Follow [the common client](../../user/src/client.rs) through
[POSIX IPC](../../user/src/posix_ipc.rs) to the [guest trap](../../../guest/sdk/src/lib.rs).
Both CPUs use the same request encoding, server endpoint and reply decoder.
ARM64 stages bounded transfers between the two trusted tasks in
[requests.rs](../../user/arm64/requests.rs). Native DCPU-32 still uses
kernel grants, pthread cancellation and vector I/O. See also the separate
[std test image](../../user/guest-std/README.md).

The [host tool](usb_debug.py) checks the complete device and configuration
descriptors. The test ID 1209:0001 is shared and only intended for the lab.
The [control protocol](../../user/arm64/terminal/debug.rs) returns the latest 1024
terminal bytes by cursor and accepts up, down and power as short key events.
The paired host can also install authenticated ELF files as described in the [application guide](applications.md).
The host answers a challenge with a truncated HMAC-SHA256 using
`target/arm64/monitor.key`. Keep that file and every image and ELF
containing it private. This lab protocol provides no encryption or device
authentication. Use [the udev rule](70-dcpu32.rules) for a local active
session and provide separate access to both Fastboot modes.

[The EL1 monitor](monitor.rs) snapshots PID 1 at a blocking terminal read.
`break` delivers a console event over the existing POSIX and 9P path to
a fixed BRK instruction. The monitor reports integer registers, PC, SP,
PSTATE, ESR, FAR and the last 12 IPC requests. PC and LR resolve through
addr2line when the local build ID matches. Step within the client up to
the next IPC boundary. A fault permits inspection and reboot only.
Early boot, kernel hangs and server hangs still require physical recovery.

### USB screenshots

Run `python3 -B usb_debug.py screenshot [file.png]` from this directory
with Pillow installed. Without a filename it prints the path to a new
private PNG under `target/arm64`. Existing files are never overwritten.
Capture works while the console waits for input or the client is stopped.
The USB monitor must still be responsive.

After host authentication, request 0x5a reads the visible 1200×2000
[framebuffer](tb128fu/display.rs) once and returns the dimensions, frame number
and run count. The [monitor](../../user/arm64/terminal/debug.rs) keeps up to
131072 RGB runs of 1–255 pixels in 512 KiB. A more complex frame fails
explicitly. Request 0x5b returns numbered pages of 14 runs from that
snapshot. A new capture, pairing or disconnect invalidates the previous
snapshot. The host checks frame and page numbers and decoded length
before saving. Pixels use the GPI framebuffer convention 0xAARRGGBB.
This shows the contents of video memory, including diagnostics, without
measuring the physical panel's color order, backlight or orientation.

### Updating the tablet

Use the board files and tools above, including `candidate-17.dtb`, plus
Android platform-tools fastboot on PATH or set FASTBOOT to its absolute path.
For initial setup, use an unlocked TB128FU already on B with a successful A.
Enter Fastboot manually, then run from this directory

```sh
make monitor
python3 -B tablet_update.py bootstrap
```

For later builds run `make update`. [The updater](tablet_update.py) checks
the tested payload, requests a reboot, follows the same physical USB port
through Fastboot and fastbootd, checks the slot and snapshot state, writes
only boot_b, selects B again and checks the returning build ID and client.
Avoid concurrent builds or debug commands during an update. On failure,
inspect the current mode before retrying. A manual Fastboot entry followed
by bootstrap can recover a missing monitor while B remains bootable.

The board tree must declare storage of the hard reset reason. Linux maps
[PM6125 bootloader mode](https://github.com/torvalds/linux/blob/master/arch/arm64/boot/dts/qcom/pm6125.dtsi)
to 2 and uses [Gen2 reboot reason bits](https://github.com/torvalds/linux/blob/v6.12/drivers/power/reset/qcom-pon.c).
Only an authenticated bootloader request writes this byte. The adapter
checks EE0 ownership and reads it back before requesting a PSCI reset.

The [DWC3 adapter](tb128fu/dwc3.rs) runs inside the trusted EL0 terminal service.
It polls EP0 while waiting for input. Its register and TRB layout follows
[Linux DWC3](https://github.com/torvalds/linux/tree/v6.12/drivers/usb/dwc3).
It assumes the loader left a powered, clocked, halted device controller
with the USB2 PHY ready and identity DMA. The clock offsets are inferred
from the [related GCC layout](https://github.com/torvalds/linux/blob/master/drivers/clk/qcom/gcc-sm6115.c).
On the high-speed-only TB128FU it disables internal DWC3 clock gating
as requested by the device tree and selects the UTMI clock in
[Qualcomm QSCRATCH](https://github.com/torvalds/linux/blob/v6.12/drivers/usb/dwc3/dwc3-qcom.c#L517-L532)
after reset. It leaves external clocks, regulators and the SMMU alone.
When the loader selects software session validity, USB startup
sets UTMI_OTG_VBUS_VALID before RUN. Connect a trusted host first and
leave it attached for the test. This build has no automatic cable detection.
The initial rows show core ID and clock selection. After startup those
three rows track event count, last event and the first four SETUP bytes as
a little-endian word. The remaining rows show GCTL, USB2 PHY configuration,
HS control and live device status. A missing
prerequisite may leave USB unavailable. A failed probe requires a restart
for another attempt. The test suite uses simulated register events and
checks the absent-device path in QEMU. Physical enumeration and a console
round trip are separate hardware checks.

Timeout diagnostics show the stage and the last 32-bit register value in
hex. `pre-reset` and `post-reset` wait for DSTS bit 29 to clear, `reset`
waits for DCTL bit 30, and `run` waits for DSTS bit 22. `EP0 OUT` and
`EP0 IN` show DEPCMD for physical endpoints 0 and 1. Bit 10 indicates a
pending command and bits 15:12 give the completion status. Selecting
`usb` again preserves the first failure until reboot.

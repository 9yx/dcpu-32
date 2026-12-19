//! QEMU only. Exercise EL0 migration with one translation tree per CPU.
//! CPU 0 owns Kernel. Each worker touches only its assigned ARM64 frame.
//! The normal trap and restore paths save the full register set.
use super::{Frame, KERNEL};
use crate::mmu::{self, Tables, PAGE, RAM, USER, RO, XN, PXN, UXN};
use core::arch::{asm, global_asm};
use core::sync::atomic::{AtomicU64, Ordering};
use super::handoff::{ROUND_ACTIVE, round_enter};

static TLS: [AtomicU64; 8] = [const { AtomicU64::new(0) }; 8];
#[repr(C, align(4096))]
struct Barrier([AtomicU64; 8]);
static ARRIVED: Barrier = Barrier([const { AtomicU64::new(0) }; 8]);
const MARKER: usize = (PAGE - (dcpu32_os_abi::THREAD_CONTROL_BYTES
    + dcpu32_os_abi::ENTRY_ARGUMENT_HOME_BYTES) as usize) / 8;
const STACK: usize = 0x41000000;
const SHARED: usize = STACK + PAGE;
const RX: usize = SHARED + PAGE;
#[repr(align(4096))]
struct Code([u8; PAGE]);
static mut CODE: Code = Code([0; PAGE]);
#[repr(C, align(4096))]
struct Stack([u64; PAGE / 8]);
static mut STACKS: [Stack; 8] = [const { Stack([0; PAGE / 8]) }; 8];
static mut TREES: [Tables<13>; 8] = [const { Tables::empty() }; 8];
const BLANK: Frame = Frame::EMPTY;
static mut LANES: [Frame; 8] = [BLANK; 8];

global_asm!(r#"
    .section .fixture, "ax"
    .global code_versions
code_versions:
    mov x0, #41
    svc #7
    mov x0, #42
    svc #7

    .global group_client
group_client:
    mrs x20, tpidr_el0
    add x19, x19, #1
    str x19, [sp]
    msr tpidr_el0, x19
    mov x8, #{yield_op}
    cbnz x21, timed_yield
    svc #0
    .global group_return
group_return:
    b group_client

    .global asid_client
asid_client:
    ldr x0, [sp]
    add x0, x0, #1
    str x0, [sp]
    svc #7
    brk #0

    .global sum_client
sum_client:
    add x19, x0, x1
    bl 9f
    svc #0
    .global sum_end
sum_end:
    brk #0
    .global sum_wait_client
sum_wait_client:
    add x19, x0, x1
    b 6f
    .global product_client
product_client:
    mul x19, x0, x1
6:  bl 9f
timed_yield:
    // These are live AArch64 registers until the next SVC.
    .irp reg, x0, x1, x2, x3, x4, x8
    movk \reg, #0xabcd, lsl #48
    .endr
    mov x9, #0x10000000
    .global product_spin
product_spin:
    mrs x12, tpidr_el0
    add x11, x11, #1
    ldur x10, [sp, #-8]
    cbnz x10, 8f
    subs x9, x9, #1
    b.ne product_spin
    svc #8
8:  mov x13, #0xabcd
    .irp reg, x0, x1, x2, x3, x4, x8
    lsr x14, \reg, #48
    cmp x14, x13
    b.ne 5f
    and \reg, \reg, #0xffffffff
    .endr
    // Re-read TLS after migration even if the IRQ interrupted the loop after MRS.
    mrs x12, tpidr_el0
    svc #0
    .global product_end
product_end:
    // Both clients retain their private result across yield and IPC.
    mov x0, #2
    mov x1, x19
    mov x8, #1
    svc #0
    .global pair_reply
pair_reply:
    cbnz x8, 5f
    cmp x0, #2
    b.ne 5f
    ldr x9, [sp]
    cmp x9, x19
    b.ne 5f
    add x9, x9, #1
    cmp x1, x9
    b.ne 5f
    mov x0, #0
    mov x8, #{usage_op}
    svc #0
    .global pair_usage
pair_usage:
    cbnz x8, 5f
    cbnz x2, 5f
    mov x8, #{yield_op}
    svc #0
    .global pair_done
pair_done:
5:  brk #0

    .global pair_server
pair_server:
    mov x8, #2
    svc #0
    mov x20, x0
    mov x21, x1
    // Try the other PID first. A rejected reply must preserve ownership.
    mov x0, #7
    sub x0, x0, x20
    mov x8, #3
    svc #0
    cmn w8, #1
    b.ne 5b
    mov x0, x20
    add x1, x21, #1
    mov x8, #3
    svc #0
    b pair_server
9:  str x19, [sp]
    stlr x19, [x2]
    mov x5, #0x1000000
8:  ldar x6, [x3]
    cmp x6, x4
    b.eq 7f
    subs x5, x5, #1
    b.ne 8b
    svc #8
7:  ldr x0, [sp]
    ret

    .global round_client
round_client:
    mov x0, #0
    // Prove the remote task has entered EL0 before requesting its CPU.
    add x4, x2, x1, lsl #3
    mov x5, #1
    stlr x5, [x4]
    .global entered_user
entered_user:
    mov x16, #0x10000000
    .global spin_begin
spin_begin:
    add x17, x17, #1
    ldur x15, [sp, #-8]
    cbnz x15, 4f
    subs x16, x16, #1
    b.ne spin_begin
    .global spin_end
spin_end:
    svc #8
4:  mrs x8, tpidr_el0
    sub x9, x8, x14
    msr tpidr_el0, x9
    ldr x11, [sp]
    cmp x11, x19
    b.ne 3f
    .global denied_read
denied_read:
    ldr x12, [x10]
    .global denied_write
denied_write:
    str xzr, [x13]
    // Every CPU must actually enter EL0 before any can yield successfully.
    add x4, x2, x1, lsl #3
    mov x5, #1
    stlr x5, [x4]
    mov x6, #0x1000000
    mov x7, x3
2:  subs x6, x6, #1
    b.eq 3f
    sub x4, x7, #1
    add x4, x2, x4, lsl #3
    ldar x5, [x4]
    cbz x5, 2b
    subs x7, x7, #1
    b.ne 2b
    add x0, x0, #1
    add x19, x19, #3
    str x19, [sp]
    svc #7
    .global yield_return
yield_return:
    b 4b
3:  svc #8
    .text
"#, yield_op = const dcpu32_os_abi::process::SCHED_YIELD,
    usage_op = const dcpu32_os_abi::PROCESS_USAGE);

pub fn active() -> bool {
    ROUND_ACTIVE.load(Ordering::Acquire) != 0
}

// Called only between batches with every secondary offline and MMU off.
unsafe fn prepare(cpu: usize, root: usize) -> usize {
    extern "C" { static text_end: u8; static kernel_sp: u8; }
    let text = &raw const text_end as usize;
    let end = &raw const kernel_sp as usize;
    assert!(end <= STACK);
    let tables = &mut TREES[cpu];
    tables.0.fill([0; 512]);
    let mut next = 1;
    tables.map(&mut next, 0x40080000, text, RAM | RO | UXN);
    tables.map(&mut next, text, 0x404ff000, RAM | XN);
    tables.map(&mut next, 0x404ff000, 0x40500000, RAM | USER | RO | PXN);
    tables.map(&mut next, 0x40500000, end, RAM | XN);
    tables.map_range(&mut next, STACK, SHARED, &raw const STACKS[root] as usize, RAM | USER | XN | mmu::NG);
    tables.map_range(&mut next, SHARED, SHARED + PAGE, &raw const ARRIVED as usize, RAM | USER | XN);
    next
}

pub const IPI_ROUND: u32 = 0x100;
pub const IPI_COLLISION: u32 = IPI_ROUND + 1;

pub unsafe fn enter(cpu: usize, count: usize) -> bool {
    let mode = ROUND_ACTIVE.load(Ordering::Acquire);
    let collision = mode == IPI_COLLISION;
    let ipi = mode == IPI_ROUND || collision;
    let timer_first = collision && cpu % 2 == 1;
    let mut ready = true;
    let lane = (&raw mut LANES).cast::<Frame>().add(cpu);
    let timer = if (*lane).pstate & 0x80 == 0 {
        let Some(sgi) = crate::gic::enable_timer(cpu) else { return false; };
        let saved = if ipi {
            // The timer priority is 0x80. Exercise both arbitration orders.
            let state = crate::irq::enable_reschedule(sgi, if timer_first { 0xc0 } else { 0x40 });
            if state.is_none() || !crate::smp::interrupts_ready(cpu, count) {
                if let Some(old) = state { crate::irq::restore_reschedule(sgi, old, false); }
                crate::gic::disable_timer(sgi);
                return false;
            }
            if collision { ready = crate::irq::pend_both(cpu, count, sgi); }
            state
        } else { None };
        Some((sgi, saved))
    } else { None };
    let original: u64;
    let tp: u64;
    asm!("mrs {}, tpidr_el0", "msr tpidr_el0, {}", out(reg) original,
         in(reg) TLS[cpu].load(Ordering::Acquire));
    extern "C" { fn denied_read(); fn denied_write(); }
    let translation = crate::mmu::Translation::save();
    mmu::enable(&raw const TREES[cpu] as usize, false);
    let attached = mmu::user_readable((*lane).pc) && mmu::user_readable(STACK as u64);
    // Resume only from the two deliberate L3 permission faults. Validate
    // both the faulting instruction and the actual address on each CPU.
    let denied = timer.is_none() && [
        (denied_read as *const () as u64, (*lane).x[10], 0x9200000f),
        (denied_write as *const () as u64, (*lane).x[13], 0x9200004f),
    ].into_iter().all(|(pc, address, expected)| {
        let abort = round_enter(lane);
        let far: u64;
        asm!("mrs {}, far_el1", out(reg) far);
        if abort != expected || (*lane).pc != pc || far != address { return false; }
        (*lane).pc += 4;
        true
    });
    let esr = if ipi {
        // CPU 1 interrupts the coordinator, which then interrupts every
        // worker. Even on a readiness timeout release peers before failing.
        let active = ((1u16 << count) - 1) as u8;
        if !collision {
            if cpu == 1 {
                ready = crate::gic::wait(|| ARRIVED.0[0].load(Ordering::Acquire) == 1);
                crate::irq::reschedule(cpu, active, 1);
            }
            // An SGI must cancel the running slice before we wait for peers.
            crate::preemption::arm_timer(crate::micros() + 1_000_000);
        }
        let result = round_enter(lane);
        ready &= crate::gic::timer_state().0 & 1 == 0;
        if !collision && cpu == 0 {
            ready &= crate::gic::wait(|| ARRIVED.0[1..count].iter().all(|v| v.load(Ordering::Acquire) == 1));
            crate::irq::reschedule(cpu, active, active);
        }
        result
    } else if timer.is_some() {
        // Force one pending IRQ at ERET. A saved entry PC is valid and
        // must not implicitly arm another timer when this task migrates.
        let delay = if cpu == 0 { 0u64 } else { 625000 };
        asm!("msr cntv_tval_el0, {}", "msr cntv_ctl_el0, {}", "isb",
             in(reg) delay, in(reg) 1u64);
        round_enter(lane)
    } else if denied { round_enter(lane) } else { 0 };
    asm!("mrs {}, tpidr_el0", out(reg) tp);
    let detached = mmu::detach((*lane).pc, STACK as u64);
    translation.restore();
    asm!("msr tpidr_el0, {}", in(reg) original);
    TLS[cpu].store(tp, Ordering::Release);
    if let Some((sgi, saved)) = timer {
        if let Some(old) = saved {
            let coalesce = collision && ready && esr == u64::MAX;
            ready &= crate::irq::restore_reschedule(sgi, old, coalesce);
        }
        crate::gic::disable_timer(sgi);
        return ready && attached && detached && esr == u64::MAX - u64::from(ipi && !timer_first);
    }
    attached && detached && esr == (0x15 << 26 | 1 << 25 | 7)
}

// Yield and register-only IPC require no memory or process creation ports.
fn dispatch_svc(kernel: &mut super::Kernel, mut ctx: super::Context, frame: &Frame) {
    assert_eq!(super::capture_syscall(&mut ctx, frame, kernel.in_application_group()),
               dcpu32_arm64::paired::Admission::Dispatch);
    kernel.syscall_trap(ctx, |_, _| unreachable!(), |_| unreachable!(),
                        |_| unreachable!(), |_| unreachable!());
}

// A timer return carries no syscall reply. Preserve the native registers
// and transfer only the interrupted PC to the scheduler.
fn dispatch_joined(kernel: &mut super::Kernel, mut ctx: super::Context, result: &super::handoff::Slice) {
    if result.esr == u64::MAX {
        ctx.pc = result.frame.pc as u32;
        kernel.interrupt_trap(ctx);
    } else {
        assert_eq!(result.esr, 0x56000000);
        dispatch_svc(kernel, ctx, &result.frame);
    }
}

// Independent boot tasks, with neither a common fork site nor a parent
// relationship. The real scheduler chooses the peer before CPU_ON.
unsafe fn independent(count: usize, both: bool) -> bool {
    use crate::scheduler::CpuAffinity;
    let hard = (1u32 << count) - 2; // CPU 0 owns the queue
    let tasks = [2, 1 << (count - 1)].map(|preferred| CpuAffinity { hard, preferred });
    let Some(mut cpus) = CpuAffinity::pair(hard, tasks) else { return false; };
    use super::handoff::{run_group, Mapping, Slice};
    extern "C" { fn pair_server(); fn sum_client(); fn sum_wait_client(); fn product_client(); fn product_spin(); fn sum_end(); fn product_end(); }
    let kernel = &mut *(&raw mut KERNEL);
    let selected = |k: &mut super::Kernel| k.selected(|_, _, _| Err(14)).as_ref().copied();
    let sum = if both { sum_wait_client } else { sum_client };
    let entries = [sum as *const () as u32, product_client as *const () as u32];
    let end = product_end as *const () as u64;
    let ends = [if both { end } else { sum_end as *const () as u64 }, end];
    kernel.start(&[[0, 0, 0], [1, pair_server as *const () as u32, SHARED as u32], [2, entries[0], SHARED as u32],
                  [3, entries[1], SHARED as u32]], 0);
    for _ in 0..2 {
        let Some(task) = selected(kernel) else { return false; };
        kernel.interrupt_trap(task);
    }
    let Some(first) = selected(kernel) else { return false; };
    let Some((pid, second)) = kernel.ordinary_peer() else { return false; };
    if first.root != 2 || second.root != 3 || pid != 4 { return false; }
    let expected = [12, 35];
    let mut inputs = core::array::from_fn(|i| {
        let ctx = [first, second][i];
        let root = ctx.root as usize;
        prepare(cpus[i], root);
        ARRIVED.0[i].store(0, Ordering::Release);
        STACKS[root].0[MARKER] = 0;
        STACKS[root].0[MARKER - 1] = 0;
        let mut frame = BLANK;
        frame.x[8] = dcpu32_os_abi::process::SCHED_YIELD.into();
        frame.pc = ctx.pc.into();
        frame.sp = ctx.regs[15].into();
        frame.x[..5].copy_from_slice(&[5, 7, (SHARED + i * 8) as u64,
            (SHARED + (1 - i) * 8) as u64, expected[1 - i]]);
        let mapping = Mapping {
            text: (frame.pc as usize, frame.pc as usize),
            stack: (frame.sp as usize, &raw const STACKS[root].0[MARKER] as usize),
        };
        // Use distinct mapped TLS addresses even though the stacks share a VA.
        let tp = if both { frame.x[2] } else { ctx.regs[13].into() };
        Slice::new(frame, tp, &raw const TREES[cpus[i]] as u64, Some(mapping))
    });
    let spin = product_spin as *const () as u64;
    // In the dual-expiry case neither task may issue a syscall until
    // both have been preempted twice and selected again by the scheduler.
    let mut spent = [0u64; 2];
    let quanta = if both { 2 } else { 0 };
    for pass in 0..=quanta {
        if !both || pass < quanta {
            let Some(batch) = kernel.ordinary_batch::<2>() else { return false; };
            for (input, (pid, ctx)) in inputs.iter_mut().zip(batch) {
                let Some(timer) = kernel.worker_timer(pid, ctx.root) else { return false; };
                input.preempt_after(timer);
            }
        }
        let Ok(results) = run_group(cpus, inputs, both) else { return false; };
        if both && (!super::handoff::workers_parked()
            || cpus.iter().any(|&cpu| crate::psci::affinity(cpu) != 0)) { return false; }
        if both {
            for (i, result) in results.iter().enumerate() {
                let elapsed = result.elapsed_us();
                kernel.record_worker(3 + i as u32, cpus[i], elapsed);
                spent[i] += u64::from(elapsed);
            }
        }
        for (i, result) in results.iter().enumerate() {
            let Some(ctx) = selected(kernel) else { return false; };
            let high = if result.esr == u64::MAX { 0xabcd << 48 } else { 0 };
            if ctx.root != 2 + i as u32 || ctx.pc as u64 != inputs[i].frame.pc
                || result.ttbr != inputs[i].ttbr || result.tp != inputs[i].tp
                || (both && result.frame.x[12] != inputs[i].tp)
                || result.frame.sp != inputs[i].frame.sp || result.frame.x[19] != expected[i]
                || result.frame.x[0] != (expected[i] | high) || result.frame.x[6] != expected[1 - i]
                || STACKS[ctx.root as usize].0[MARKER] != expected[i] { return false; }
            if pass == quanta && (both || i == 0) {
                if result.esr != 0x56000000 || result.frame.pc != ends[i]
                    || (both && (result.frame.x[11] < inputs[i].frame.x[11]
                        || result.frame.x[9].wrapping_add(result.frame.x[11]) != 0x10000001)) {
                    return false;
                }
            } else if result.esr != u64::MAX || !(spin..spin + 24).contains(&result.frame.pc)
                || result.frame.x[11] <= inputs[i].frame.x[11] { return false; }
            dispatch_joined(kernel, ctx, result);
        }
        inputs = results;
        if pass == quanta { break; }
        for root in 0..2 {
            let Some(ctx) = selected(kernel) else { return false; };
            if ctx.root != root { return false; }
            kernel.interrupt_trap(ctx);
        }
        let Some(a) = selected(kernel) else { return false; };
        let Some((4, b)) = kernel.ordinary_peer() else { return false; };
        for (i, ctx) in [a, b].iter().enumerate() {
            let frame = &mut inputs[i].frame;
            if ctx.root != 2 + i as u32 || ctx.pc as u64 != frame.pc { return false; }
            if pass + 1 == quanta {
                STACKS[ctx.root as usize].0[MARKER - 1] = 1;
            } else {
                frame.x[12] = 0; // require a new EL0 TLS read on the other CPU
            }
        }
        cpus.swap(0, 1);
    }
    if both {
        super::handoff::stop_workers();
        if cpus.iter().any(|&cpu| crate::psci::affinity(cpu) != 1) { return false; }
    }
    // Rotate back through both boot tasks and verify the saved contexts.
    for slot in 0..4 {
        let Some(ctx) = selected(kernel) else { return false; };
        if ctx.root != slot as u32 { return false; }
        if slot >= 2 && (both || slot == 2) && (ctx.pc != ends[slot - 2] as u32
            || ctx.regs[0] != 0 || ctx.regs[11] != 0) {
            return false;
        }
        if slot == 3 && !both {
            // Sum has already issued its SVC. Resume only the interrupted
            // product after the scheduler has selected it again.
            STACKS[slot].0[MARKER - 1] = 1;
            let interrupted = inputs[1];
            if ctx.pc as u64 != interrupted.frame.pc { return false; }
            let resume = interrupted.frame;
            let pc = ctx.pc as usize;
            let map = Mapping { text: (pc, pc),
                stack: (ctx.regs[15] as usize, &raw const STACKS[slot].0[MARKER] as usize) };
            // Both original CPUs are withdrawn for this dispatch.
            let available = hard & !(tasks[0].preferred | tasks[1].preferred);
            let Some(cpu) = tasks[1].target(available) else { return false; };
            if cpu != 2 { return false; }
            let Ok(done) = super::handoff::run(cpu, resume, interrupted.tp,
                interrupted.ttbr, Some(map)) else { return false; };
            if done.esr != 0x56000000 || done.frame.pc != ends[1] || done.frame.x[0] != expected[1]
                || done.frame.x[11] < interrupted.frame.x[11] || done.tp != interrupted.tp
                || done.frame.x[9].wrapping_add(done.frame.x[11]) != 0x10000001 { return false; }
            dispatch_svc(kernel, ctx, &done.frame);
        } else {
            kernel.interrupt_trap(ctx);
        }
    }
    if both { return paired_ipc(kernel, cpus, inputs, expected, spent); }
    for slot in 0..4 {
        let Some(ctx) = selected(kernel) else { return false; };
        if ctx.root != slot as u32 || (slot >= 2 && (ctx.pc != ends[slot - 2] as u32
            || ctx.regs[0] != 0 || ctx.regs[11] != 0)) { return false; }
        kernel.interrupt_trap(ctx);
    }
    true
}

// Two preempted clients call one service. The owner joins both CPUs
// before delivering either trap. Only the matching reply can wake a client.
unsafe fn paired_ipc(kernel: &mut super::Kernel, mut cpus: [usize; 2],
                    mut clients: [super::handoff::Slice; 2], expected: [u64; 2],
                    mut spent: [u64; 2]) -> bool {
    use super::handoff::{run, run_group, Mapping};
    extern "C" { fn pair_reply(); fn pair_usage(); fn pair_done(); }
    let selected = |k: &mut super::Kernel| k.selected(|_, _, _| Err(14)).as_ref().copied();
    let rotate = |k: &mut super::Kernel, root| {
        let Some(ctx) = selected(k) else { return false; };
        if ctx.root != root { return false; }
        k.interrupt_trap(ctx);
        true
    };
    if !rotate(kernel, 0) || !rotate(kernel, 1) { return false; }
    prepare(2, 1);
    let mut server = BLANK;
    for (phase, end) in [pair_reply as *const (), pair_usage as *const (), pair_done as *const ()]
        .into_iter().enumerate() {
        let Some(first) = selected(kernel) else { return false; };
        let Some((4, second)) = kernel.ordinary_peer() else { return false; };
        for (i, ctx) in [first, second].iter().enumerate() {
            if ctx.root != 2 + i as u32 || ctx.pc as u64 != clients[i].frame.pc { return false; }
            super::apply_reply(&mut clients[i].frame, ctx);
        }
        let pids = [kernel.selected_pid(), 4];
        if phase != 0 {
            // After the IPC wait, prefer the CPU that issued each call.
            use crate::scheduler::CpuAffinity;
            let hard = (1 << cpus[0]) | (1 << cpus[1]);
            let tasks = pids.map(|pid| CpuAffinity { hard, preferred: kernel.worker_mask(pid) });
            let Some(chosen) = CpuAffinity::pair(hard, tasks) else { return false; };
            if chosen != cpus { return false; }
            cpus = chosen;
        } else {
            cpus.swap(0, 1);
        }
        let Ok(results) = run_group(cpus, clients, false) else { return false; };
        for (i, slice) in results.iter().enumerate() {
            let elapsed = slice.elapsed_us();
            kernel.record_worker(pids[i], cpus[i], elapsed);
            if phase < 2 { spent[i] += u64::from(elapsed); }
        }
        for (i, result) in results.iter().enumerate() {
            let Some(ctx) = selected(kernel) else { return false; };
            let frame = &result.frame;
            if ctx.root != 2 + i as u32 || result.esr != 0x56000000
                || result.tp != clients[i].tp || frame.x[19] != expected[i] { return false; }
            if frame.pc != end as u64 { return false; }
            match phase {
                0 if frame.x[8] == 1 && frame.x[0] == 2 && frame.x[1] == expected[i] => {}
                1 if frame.x[8] == dcpu32_os_abi::PROCESS_USAGE as u64 => {}
                2 if frame.x[8] == dcpu32_os_abi::process::SCHED_YIELD as u64
                    && frame.x[1] == spent[i] && spent[i] >= 20_000 => {}
                _ => return false,
            }
            let entered = crate::micros();
            kernel.account_joined_trap(true);
            dispatch_svc(kernel, ctx, frame);
            kernel.account_kernel(entered as u32, crate::micros());
        }
        if phase == 2 { return true; }
        clients = results;
        if phase == 1 {
            if !rotate(kernel, 0) || !rotate(kernel, 1) { return false; }
            continue;
        }
        // Only a successful reply puts PID 3 back in the rotation.
        for (i, op, target) in [(0, 2, 0), (0, 3, 4), (0, 3, 3),
                                (1, 2, 0), (1, 3, 3), (1, 3, 4)] {
            if i == 1 && !rotate(kernel, 2) { return false; }
            if !rotate(kernel, 0) { return false; }
            let Some(ctx) = selected(kernel) else { return false; };
            if ctx.root != 1 { return false; }
            if server.pc == 0 {
                server.pc = ctx.pc.into();
                server.sp = ctx.regs[15].into();
            }
            if server.pc != ctx.pc as u64 { return false; }
            super::apply_reply(&mut server, &ctx);
            let pc = server.pc as usize;
            let map = Mapping { text: (pc, pc),
                stack: (server.sp as usize, &raw const STACKS[1].0[MARKER] as usize) };
            let Ok(done) = run(2, server, ctx.regs[13].into(), &raw const TREES[2] as u64,
                               Some(map)) else { return false; };
            server = done.frame;
            if done.esr != 0x56000000 || server.x[8] != op { return false; }
            if op == 3 && (server.x[0] != target || server.x[20] != 3 + i as u64
                || server.x[21] != expected[i]) { return false; }
            dispatch_svc(kernel, ctx, &server);
        }
    }
    false
}

// Exercise CPU 0's tagged switch with live global EL1 mappings. The
// third root reuses ASID 2 while ASID 0 must keep its own stack.
unsafe fn check_asids() -> bool {
    extern "C" { fn asid_client(); }
    // Model a low device page with RAM, never touch a peripheral.
    const PORT: usize = 0x4804000;
    for i in 0..3 {
        let mut next = prepare(i, i);
        TREES[i].map_range(&mut next, PORT, PORT + PAGE, &raw const ARRIVED as usize,
                           RAM | USER | XN | mmu::NG);
        if i != 0 { mmu::restrict_devices(&mut TREES[i].0[0]); }
        STACKS[i].0[MARKER] = 100 * i as u64;
    }
    let translation = crate::mmu::Translation::save();
    ROUND_ACTIVE.store(1, Ordering::Release);
    mmu::enable(&raw const TREES[0] as usize, false);
    let mut ok = true;
    for (root, asid, expected) in [(0, 0, 1), (1, 2, 101), (0, 0, 2),
                                   (1, 2, 102), (0, 0, 3), (2, 2, 201), (0, 0, 4)] {
        if root == 2 { mmu::invalidate_user(asid); }
        mmu::activate_user(mmu::ttbr(&raw const TREES[root] as usize, asid));
        let par: u64;
        asm!("at s1e1r, {}", "isb", "mrs {}, par_el1", in(reg) PORT, out(reg) par);
        ok &= par & 1 == 0 && mmu::user_readable(PORT as u64) == (root == 0);
        let mut frame = BLANK;
        frame.pc = asid_client as *const () as u64;
        frame.sp = (STACK + MARKER * 8) as u64;
        if round_enter(&mut frame) != 0x56000007 || frame.x[0] != expected {
            ok = false;
            break;
        }
    }
    // Park after using ASID zero. The common fixture, rendezvous page
    // and private stack must all be inaccessible in idle.
    let saved_tp: u64;
    asm!("mrs {}, tpidr_el0", out(reg) saved_tp);
    asm!("msr tpidr_el0, {}", in(reg) 0x1234u64);
    ok &= mmu::user_readable(SHARED as u64);
    ok &= mmu::detach(asid_client as *const () as u64, STACK as u64);
    let (idle, tp): (u64, u64);
    asm!("mrs {}, ttbr0_el1", "mrs {}, tpidr_el0", out(reg) idle, out(reg) tp);
    ok &= idle >> 48 == 255 && tp == 0 && !mmu::user_readable(SHARED as u64);
    // Recycle ASID zero immediately, without an extra invalidation.
    mmu::activate_user(mmu::ttbr(&raw const TREES[1] as usize, 0));
    let mut resumed = BLANK;
    resumed.pc = asid_client as *const () as u64;
    resumed.sp = (STACK + MARKER * 8) as u64;
    ok &= !mmu::user_readable(PORT as u64)
        && round_enter(&mut resumed) == 0x56000007 && resumed.x[0] == 103;
    ok &= mmu::detach(resumed.pc, resumed.sp);
    asm!("msr tpidr_el0, {}", in(reg) saved_tp);
    translation.restore();
    ROUND_ACTIVE.store(0, Ordering::Release);
    ok && [0, 1, 2].map(|i| STACKS[i].0[MARKER]) == [4, 103, 201]
}

// Both CPUs stay parked between copies. Execute at the same RX address
// after CPU 0 has changed the instructions through a different alias.
unsafe fn republish(cpus: [usize; 2], roots: [u64; 2]) -> bool {
    use crate::handoff::{workers_parked, run_group, Mapping, Slice};
    extern "C" { static code_versions: [[u8; 8]; 2]; }
    let code = (&raw mut CODE.0).cast::<u8>();
    let inputs = core::array::from_fn(|i| {
        let map = Mapping {
            text: (RX, code as usize),
            stack: (STACK, &raw const STACKS[cpus[i]] as usize),
        };
        let frame = Frame { pc: RX as u64, sp: STACK as u64, ..BLANK };
        Slice::new(frame, 0, roots[i], Some(map))
    });
    for (i, version) in code_versions.iter().enumerate() {
        if !workers_parked() { return false; }
        core::ptr::copy_nonoverlapping(version.as_ptr(), code, version.len());
        mmu::sync_code(code as usize, PAGE);
        let Ok(results) = run_group(cpus, inputs, true) else { return false; };
        if results.iter().any(|r| r.esr != 0x56000007 || r.frame.pc != RX as u64 + 8
            || r.frame.x[0] != 41 + i as u64) { return false; }
    }
    true
}

// Exercise the same mailbox and join path as the tablet. Reject the
// last lane at launch and again at the gate, then migrate every task
// between live CPUs. Each store identifies the task, not its worker.
unsafe fn resident_group<const N: usize>() -> bool {
    use crate::handoff::{reject_last_launch, run_group, stop_workers, workers_parked, Mapping, Slice};
    extern "C" { fn group_client(); fn group_return(); fn product_spin(); fn product_end(); }
    let entry = group_client as *const () as usize;
    let mut cpus: [usize; N] = core::array::from_fn(|i| i + 1);
    let sp = STACK + MARKER * 8;
    let markers = cpus.map(|cpu| &raw mut STACKS[cpu].0[MARKER]);
    let inputs = cpus.map(|root| {
        let map = Mapping { text: (entry, entry), stack: (sp, markers[root - 1] as usize) };
        let mut frame = Frame { pc: map.text.0 as u64, sp: sp as u64, ..BLANK };
        frame.x[19] = 100 * root as u64;
        let ttbr = mmu::ttbr(&raw const TREES[root] as usize, root as u8);
        Slice::new(frame, 0, ttbr, Some(map))
    });
    let offline = || !workers_parked() && (1..=N).all(|cpu| crate::psci::affinity(cpu) == 1);
    let untouched = || markers.iter().all(|p| p.read_volatile() == 0x1234);
    let mut duplicate = inputs;
    duplicate[N - 1].ttbr = inputs[0].ttbr ^ (1 << 48);
    if !matches!(run_group(cpus, duplicate, true), Err(1)) || !offline()
        || !reject_last_launch(cpus, inputs) || !offline() || !untouched() { return false; }
    let mut bad = inputs;
    let map = Mapping { text: (entry, entry), stack: (sp, markers[0] as usize) };
    bad[N - 1] = Slice::new(inputs[N - 1].frame, 0, inputs[N - 1].ttbr, Some(map));
    if !matches!(run_group(cpus, bad, true), Err(24)) || !offline() || !untouched() { return false; }

    let mut unbudgeted = inputs;
    unbudgeted[0].frame.pstate &= !0x80;
    // A gate rejection reports the common group abort (10 + 14).
    if !matches!(run_group(cpus, unbudgeted, true), Err(24)) || !offline() || !untouched() {
        return false;
    }

    let kernel = &mut *(&raw mut KERNEL);
    let entries: [_; 9] = core::array::from_fn(|i| [i as u32, entry as u32, sp as u32]);
    kernel.start(&entries[..N + 2], 0);
    let mut next = inputs;
    // A queued peer consumes a quantum while all other lanes yield.
    STACKS[2].0[MARKER - 1] = 0;
    next[1].frame.x[21] = 1;
    for pass in 1..=2 {
        // Leave the two boot roles on CPU 0.
        for _ in 0..2 {
            let Some(ctx) = kernel.selected(|_, _, _| Err(14)).as_ref().copied() else { return false; };
            kernel.interrupt_trap(ctx);
        }
        let Some(batch) = kernel.ordinary_batch::<N>() else { return false; };
        for (i, (_, ctx)) in batch.iter().enumerate() {
            if ctx.root as usize != i + 2 || ctx.pc as u64 != next[i].frame.pc { return false; }
            if next[i].esr != u64::MAX { super::apply_reply(&mut next[i].frame, ctx); }
        }
        if pass == 1 {
            let (pid, ctx) = batch[1];
            // Model 3 ms already charged on another worker before migration.
            kernel.record_worker(pid, 1, 3000);
            let Some(timer) = kernel.worker_timer(pid, ctx.root) else { return false; };
            let now = crate::micros();
            if timer.deadline(now) != now + 7000 { return false; }
            next[1].preempt_after(timer);
        }
        let Ok(results) = run_group(cpus, next, true) else { return false; };
        if !workers_parked() || cpus.iter().any(|&cpu| crate::psci::affinity(cpu) != 0) { return false; }
        let mut pending = crate::handoff::Returns::EMPTY;
        let (pid, ctx) = batch[1];
        pending.insert(pid + dcpu32_os_abi::MAX_TASKS as u32, ctx.root, results[1]);
        pending.owners(kernel);
        if !pending.is_empty() { return false; }
        for (i, result) in results.iter().enumerate().rev() {
            kernel.record_worker(batch[i].0, cpus[i], result.elapsed_us());
            if i != 0 { pending.insert(batch[i].0, batch[i].1.root, *result); }
        }
        for i in 0..N {
            let owners = pending.owners(kernel);
            let Some(selected) = kernel.select_for_dispatch(false, &owners, |_, _, _| Err(14)).as_ref().copied()
                else { return false; };
            let result = if i == 0 { results[0] } else {
                let Some((pid, slice)) = pending.remove(selected.root) else { return false; };
                if pid != kernel.selected_pid() || pending.remove(selected.root).is_some() { return false; }
                slice
            };
            let expected = 100 * (i as u64 + 1) + if i == 1 { 1 } else { pass };
            let (pid, ctx) = batch[i];
            if kernel.selected_pid() != pid || kernel.worker_mask(pid) != 1 << cpus[i]
                || result.frame.x[19] != expected || result.tp != expected
                || markers[i].read_volatile() != expected { return false; }
            if i == 1 && pass == 1 {
                let spin = product_spin as *const () as u64;
                if result.esr != u64::MAX || result.elapsed_us() < 7000
                    || !(spin..spin + 24).contains(&result.frame.pc)
                    || result.frame.x[11] == 0 || result.frame.x[8] >> 48 != 0xabcd { return false; }
                STACKS[2].0[MARKER - 1] = 1;
            } else {
                let pc = if i == 1 { product_end as *const () } else { group_return as *const () };
                if result.esr != 0x56000000 || result.frame.pc != pc as u64
                    || result.frame.x[8] != dcpu32_os_abi::process::SCHED_YIELD as u64
                    || (i != 1 && result.frame.x[20] != next[i].tp)
                    || (i == 1 && (cpus[i] != 3 || result.frame.x[12] != expected)) { return false; }
            }
            dispatch_joined(kernel, ctx, &result);
            next[i] = result;
        }
        if !pending.is_empty() { return false; }
        cpus.rotate_left(1);
    }
    stop_workers();
    offline()
}

pub unsafe fn check(count: usize) -> bool {
    extern "C" { fn round_client(); }
    if !check_asids() { return false; }
    let pc = round_client as *const () as u32;
    let entries: [_; 8] = core::array::from_fn(|i| [i as u32, pc, SHARED as u32]);
    // Exercise the same cold handoff used after publication on Lenovo.
    for cpu in 1..count {
        let mut next = prepare(cpu, cpu);
        if count >= 4 && (cpu == 1 || cpu == count - 1) {
            TREES[cpu].map_range(&mut next, RX, RX + PAGE, &raw const CODE as usize, RAM | USER | RO | PXN);
        }
        let ttbr = (&raw const TREES[cpu] as u64) | ((cpu as u64) << 48);
        use super::handoff::{fixture, translate, probe, Mapping};
        let sp = STACK + MARKER * 8;
        let marker = &raw mut STACKS[cpu].0[MARKER];
        marker.write_volatile(0x1234);
        let good = Mapping { text: fixture(), stack: (sp, marker as usize) };
        let bad = Mapping { stack: (sp, marker as usize + PAGE), ..good };
        if probe(cpu, ttbr, bad, marker) != 9
            || translate(cpu, ttbr, good.text, good.stack) != 0
            || probe(cpu, ttbr, good, marker) != 0
            || marker.read_volatile() != 0x1234 { return false; }
    }
    if count > 1 {
        let info = crate::handoff::irq_info(false);
        if info[0] != 27 || info[1] == 0 || info[2] & 0x12 != 0x12
            || info[3] != 1 || info[6] & 1 != 0 || info[7] == 0 {
            for word in info {
                for shift in (0..8).rev() {
                    let nibble = (word >> (4 * shift)) & 15;
                    core::ptr::write_volatile(0x0900_0000 as *mut u32, b"0123456789ABCDEF"[nibble as usize] as u32);
                }
                core::ptr::write_volatile(0x0900_0000 as *mut u32, 32);
            }
            return false;
        }
        let test = crate::handoff::irq_info(true);
        if test[0] != 0 || test[1] == 0 || test[2] < test[1] || test[3] != 7
            || test[4] >> 4 & 15 != 3 || test[5] == 0
            || crate::handoff::irq_info(false) != info { return false; }
    }
    if count >= 4 {
        let cpus = [1, count - 1];
        let roots = cpus.map(|i| (&raw const TREES[i] as u64) | ((i as u64) << 48));
        let markers = cpus.map(|i| &raw mut STACKS[i].0[MARKER]);
        let sp = STACK + MARKER * 8;
        for flag in &ARRIVED.0[..2] { flag.store(0, Ordering::Release); }
        if super::handoff::pair(cpus, [roots[0]; 2], sp, SHARED, markers) != 1
            || super::handoff::pair(cpus, roots, sp, SHARED, [markers[0], markers[0].add(1)]) != 24
            || ARRIVED.0[0].load(Ordering::Acquire) != 0
            || super::handoff::pair(cpus, roots, sp, SHARED, markers) != 0
            || markers.iter().any(|p| p.read_volatile() != 0x1234)
            || cpus.iter().any(|&cpu| crate::psci::affinity(cpu) != 0) { return false; }
        for flag in &ARRIVED.0[..2] { flag.store(0, Ordering::Release); }
        if super::handoff::pair(cpus, [roots[1], roots[0]], sp, SHARED,
            [markers[1], markers[0]]) != 0 || !republish(cpus, roots) { return false; }
        super::handoff::stop_workers();
        let grouped = if count == 8 { resident_group::<7>() } else { resident_group::<3>() };
        if !grouped { return false; }
        crate::virt::stage(b"EL0 resident group abort, mixed IRQ/SVC and migration OK");
        if cpus.iter().any(|&cpu| crate::psci::affinity(cpu) != 1)
            || !independent(count, false) || !independent(count, true) { return false; }
    }
    let kernel = &mut *(&raw mut KERNEL);
    kernel.start(&entries[..count], 0);
    crate::smp::with_workers(count, |dispatch| rounds(kernel, count, pc, dispatch))
}

unsafe fn rounds(kernel: &mut super::Kernel, count: usize, pc: u32,
                 dispatch: &mut dyn FnMut() -> bool) -> bool {
    extern "C" { fn entered_user(); fn spin_begin(); fn spin_end(); fn yield_return(); }
    let mut saved = [BLANK; 8];
    for (i, f) in saved.iter_mut().enumerate() {
        f.x[19] = 100 * i as u64 + 1;
        STACKS[i].0[MARKER] = f.x[19];
        STACKS[i].0[MARKER - 1] = 0;
    }
    let extra = if count > 1 { 2 } else { 0 };
    let active = (1u32 << count) - 1;
    let mut previous = [0u32; 8];
    for pass in 0..=5 + extra {
        let ipi = pass < extra;
        let collision = ipi && pass == 1;
        let preempt = pass <= extra;
        let n = kernel.cooperative_round::<8>(|_, _, _| Err(14), |contexts| {
            if contexts.len() != count { return false; }
            use crate::scheduler::CpuAffinity;
            let mut tasks = [CpuAffinity { hard: active, preferred: 0 }; 8];
            for (lane, ctx) in contexts.iter().enumerate() {
                let root = ctx.root as usize;
                if root != (lane + pass) % count { return false; }
                if pass == extra + 4 {
                    // The last lane needs CPU 0. Every earlier lane must
                    // move one position to make room for its neighbor.
                    tasks[lane].hard = if lane + 1 == count { 1 } else { 3 << lane };
                } else if pass == extra + 5 {
                    tasks[lane].preferred = previous[root];
                }
            }
            let Some(cpus) = CpuAffinity::place::<8>(active, &tasks[..count]) else { return false; };
            for (lane, ctx) in contexts.iter().enumerate() {
                let root = ctx.root as usize;
                let cpu = cpus[lane];
                let expected = if pass == extra + 5 { previous[root] }
                    else if pass == extra + 4 { 1 << ((lane + 1) % count) }
                    else { 1 << lane };
                if 1 << cpu != expected { return false; }
                let mut f = saved[root];
                if preempt { f.pstate &= !0x80; } else { f.pstate |= 0x80; }
                f.pc = ctx.pc.into();
                f.sp = ctx.regs[15].into();
                TLS[cpu].store(ctx.regs[13].into(), Ordering::Relaxed);
                f.x[0] = ctx.regs[0].into();
                f.x[1] = cpu as u64;
                prepare(cpu, root);
                f.x[2] = SHARED as u64;
                f.x[10] = &raw const STACKS[(root + 1) % count] as u64;
                f.x[3] = count as u64;
                f.x[13] = pc as u64;
                f.x[14] = (root as u64 + 1) * 16;
                LANES[cpu] = f;
                ARRIVED.0[cpu].store(0, Ordering::Relaxed);
            }
            let mode = if collision { IPI_COLLISION } else if ipi { IPI_ROUND } else { 1 };
            ROUND_ACTIVE.store(mode, Ordering::Release);
            let result = dispatch();
            ROUND_ACTIVE.store(0, Ordering::Release);
            if !result { return false; }
            for (lane, ctx) in contexts.iter_mut().enumerate() {
                let cpu = cpus[lane];
                let f = LANES[cpu];
                let root = ctx.root as usize;
                previous[root] = 1 << cpu;
                let tp = TLS[cpu].load(Ordering::Acquire);
                if preempt {
                    let spin = spin_begin as *const () as u64;
                    if ipi && f.pc < entered_user as *const () as u64 { return false; }
                    if (collision || (!ipi && cpu == 0)) && f.pc != u64::from(ctx.pc) { return false; }
                    if !(u64::from(pc)..spin_end as *const () as u64).contains(&f.pc)
                        || f.pc & 3 != 0 || f.pstate & 0x8f != 0
                        || f.x[19] != saved[root].x[19]
                        || f.sp != ctx.regs[15] as u64 || tp != ctx.regs[13] as u64 { return false; }
                    if f.pc < spin {
                        if f.x[16] != 0 || f.x[17] != 0 { return false; }
                    } else {
                        // ADD has run but SUBS has not for offsets 4, 8, 12.
                        let extra = u64::from(matches!(f.pc - spin, 4 | 8 | 12));
                        if f.x[16].wrapping_add(f.x[17]) != 0x10000000 + extra { return false; }
                    }
                    // Release this task only after every CPU has returned.
                    if !ipi { STACKS[root].0[MARKER - 1] = 1; }
                    saved[root] = f;
                    ctx.pc = f.pc as u32;
                    continue;
                }
                if f.x[0] != (pass - extra) as u64 || f.x[19] != saved[root].x[19] + 3
                    || STACKS[root].0[MARKER] != f.x[19]
                    || f.sp != u64::from(ctx.regs[15]) || f.x[8] != u64::from(ctx.regs[13])
                    || tp != f.x[8] - (root as u64 + 1) * 16 || f.pstate & 15 != 0
                    || f.pc != yield_return as *const () as u64
                    || f.x[17] < saved[root].x[17] || f.x[16].wrapping_add(f.x[17]) != 0x10000001 { return false; }
                saved[root] = f;
                ctx.pc = f.pc as u32;
                ctx.regs[13] = tp as u32;
                ctx.regs[0] = f.x[0] as u32;
            }
            true
        });
        if n != Some(count) { return false; }
    }
    true
}

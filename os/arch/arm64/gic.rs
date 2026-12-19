//! Physical GICv3 discovery on a topology-checked CPU.
use crate::BOARD;
use dcpu32_arm64::routing::{Distributor, Policy, Route};

struct GicDistributor;

#[cfg(feature = "irq-test")]
pub(super) unsafe fn test_distributor() -> impl Distributor { GicDistributor }

#[cfg(any(not(feature = "tb128fu"), feature = "virt-process"))]
pub(super) unsafe fn enable_distributor() -> Route {
    let mut dist = GicDistributor;
    #[cfg(feature = "irq-test")]
    crate::irq::check_cold_route(&mut dist);
    let route = Route::prepare(&mut dist, Policy::UntilReset).expect("GIC affinity routing");
    assert!(route.enable(&mut dist));
    route
}

#[cfg(not(feature = "tb128fu"))]
pub(super) unsafe fn disable_distributor(route: Route) {
    assert!(route.disable(&mut GicDistributor));
}

impl Distributor for GicDistributor {
    fn settled(&mut self) -> Option<u32> {
        unsafe {
            let mut ctl = 0;
            wait(|| {
                ctl = read(BOARD.gic().0, 0);
                ctl >> 31 == 0
            }).then_some(ctl)
        }
    }

    fn write(&mut self, value: u32) {
        unsafe {
            write(BOARD.gic().0, 0, value);
            asm!("dsb sy", "isb");
        }
    }
}

// Mailbox selectors also used by the assembly vectors during cold probes.
pub const IRQ_ONCE: u32 = 5;
pub const USER_IRQ_ONCE: u32 = 7;
use core::{arch::{asm, global_asm}, ptr::{read_volatile, write_volatile}};
use dcpu32_arm64::topology::Board;

#[cfg(any(feature = "irq-test", feature = "tb128fu"))]
#[no_mangle]
#[link_section = ".cpu_mail"]
static LAST_IRQ: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);

global_asm!(r#"
    .text
// EL1h vector. Only the local virtual timer is enabled during this interval.
// Stop the level source before EOI. Spurious IDs require no EOI.
.global local_irq
local_irq:
    stp x0, x1, [sp, #-16]!
    mrs x0, ICC_IAR1_EL1
    .if {round}
    ldr x1, =ROUND_ACTIVE
    ldar w1, [x1]
    cmp w1, #{once}
    .if {test}
    b.ne 1f
    .else
    b.ne local_irq_fault
    .endif
    ldr x1, =LAST_IRQ
    str w0, [x1]
    .endif
1:  cmp x0, #1020
    b.hs 3f
    cmp x0, #{ppi}
    b.ne 2f
    msr cntv_ctl_el0, xzr
    isb
    msr ICC_EOIR1_EL1, x0
3:  ldp x0, x1, [sp], #16
    eret
2:  msr ICC_EOIR1_EL1, x0
    mrs x1, spsr_el1
    orr x1, x1, #0x80
    msr spsr_el1, x1
    b 3b
    .ltorg

.global user_irq
user_irq:
    stp x0, x1, [sp, #-16]!
    mrs x0, ICC_IAR1_EL1
    cmp x0, #1020
    b.hs 4f
    cmp x0, #{ppi}
    .if {ipi}
    b.ne user_reschedule
    .else
    b.ne 5f
    .endif
    msr cntv_ctl_el0, xzr
    isb
    msr ICC_EOIR1_EL1, x0
    .if {round}
    ldr x1, =ROUND_ACTIVE
    ldar w1, [x1]
    .if {test}
    cbz w1, 6f // Boot CPU scheduler, outside worker rounds.
    .else
    cbz w1, user_irq_fault
    .endif
    cmp w1, #{user_once}
    .if {test}
    b.ne 6f
    .else
    b.ne user_irq_fault
    .endif
    ldr x1, =LAST_IRQ
    str w0, [x1]
    .endif
6:  mov x1, #-1
    b save_el0
5:  msr ICC_EOIR1_EL1, x0
    b user_irq_fault
4:  ldp x0, x1, [sp], #16 // Spurious IRQ: preserve restore's return slot.
    eret
    .ltorg

    .if {round}
.section .fixture, "ax"
.global irq_loop
irq_loop:
    add x11, x11, #1
    cbnz x12, 7f
    subs x10, x10, #1
    b.ne irq_loop
    svc #8
7:  svc #7
.global irq_resumed
irq_resumed:
    brk #0
.text
    .endif
"#, user_once = const USER_IRQ_ONCE, ppi = const PPI, once = const IRQ_ONCE,
    round = const cfg!(any(feature = "irq-test", feature = "tb128fu")) as usize,
    ipi = const cfg!(feature = "irq-test") as usize,
    test = const cfg!(any(feature = "irq-test", feature = "virt-process", feature = "tablet-smp")) as usize);

pub const PPI: u32 = if matches!(BOARD, Board::Virt) { 27 } else { 19 };

pub unsafe fn read(base: usize, offset: usize) -> u32 {
    read_volatile((base + offset) as *const u32)
}

pub unsafe fn write(base: usize, offset: usize, value: u32) {
    write_volatile((base + offset) as *mut u32, value)
}
pub unsafe fn wait(mut ready: impl FnMut() -> bool) -> bool {
    let hz: u64;
    asm!("mrs {}, cntfrq_el0", out(reg) hz);
    let start = counter();
    while !ready() {
        if counter().wrapping_sub(start) >= hz { return false; }
        core::hint::spin_loop();
    }
    true
}

pub unsafe fn wake_local(cpu: usize) -> Option<usize> {
    let mpidr: u64;
    asm!("mrs {}, mpidr_el1", out(reg) mpidr);
    let id = BOARD.affinity(cpu);
    if mpidr & 0xff00ffffff != id { return None; }
    let r = redistributor(cpu)?;
    let waker = read(r, 0x14);
    if waker & 2 != 0 { write(r, 0x14, waker & !2); }
    if !wait(|| read(r, 0x14) & 4 == 0) { return None; }
    Some(r + 0x10000)
}

pub unsafe fn enable_timer(cpu: usize) -> Option<usize> {
    let sgi = wake_local(cpu)?;
    let bit = 1 << PPI;
    if read(sgi, 0x100) != 0 { return None; }
    let mut sre: u64;
    asm!("mrs {}, ICC_SRE_EL1", out(reg) sre);
    if sre & 1 == 0 {
        asm!("msr ICC_SRE_EL1, {0}", "isb", "mrs {0}, ICC_SRE_EL1", inout(reg) sre | 1 => sre, options(nostack));
        if sre & 1 == 0 { return None; }
    }
    write(sgi, 0x80, read(sgi, 0x80) | bit);
    write_volatile((sgi + 0x400 + PPI as usize) as *mut u8, 0x80);
    write(sgi, 0x280, bit);
    write(sgi, 0x100, bit);
    let control: u64;
    asm!("mrs {}, ICC_CTLR_EL1", out(reg) control);
    asm!("dsb sy", "msr ICC_CTLR_EL1, {ctl}", "isb", "msr ICC_PMR_EL1, {pmr}",
         "msr ICC_IGRPEN1_EL1, {one}", "isb",
         ctl = in(reg) control & !2, one = in(reg) 1u64, pmr = in(reg) 0xffu64);
    Some(sgi)
}

pub unsafe fn disable_timer(sgi: usize) {
    asm!("msr cntv_ctl_el0, xzr", "isb");
    write(sgi, 0x180, 1 << PPI);
    asm!("msr ICC_IGRPEN1_EL1, xzr", "dsb sy", "isb");
}

#[cfg(feature = "tablet-smp")]
pub(super) unsafe fn worker_timer_quiet(sgi: usize) -> bool {
    let bit = 1 << PPI;
    if !wait(|| read(sgi - 0x10000, 0) & 8 == 0
        && (read(sgi, 0x100) | read(sgi, 0x300)) & bit == 0) { return false; }
    write(sgi, 0x280, bit);
    asm!("dsb sy");
    wait(|| read(sgi, 0x200) & bit == 0)
}

pub unsafe fn redistributor(cpu: usize) -> Option<usize> {
    let (_, base, span) = BOARD.gic();
    let mut r = base;
    while r + 0x20000 <= base + span {
        let typer = read(r, 8);
        if read(r, 12) == BOARD.affinity(cpu) as u32 { return Some(r); }
        if typer & 16 != 0 { break; }
        r += if typer & 2 != 0 { 0x40000 } else { 0x20000 };
    }
    None
}

#[cfg(any(feature = "irq-test", feature = "tb128fu"))]
pub unsafe fn snapshot(cpu: usize) -> [u32; 8] {
    let (freq, timer, features): (u64, u64, u64);
    asm!("mrs {}, cntfrq_el0", "mrs {}, cntv_ctl_el0", "mrs {}, id_aa64pfr0_el1",
         out(reg) freq, out(reg) timer, out(reg) features);
    let timer = if timer & 1 == 0 { timer & 3 } else { timer & 7 };
    let mut info = [PPI, freq as u32, read(BOARD.gic().0, 0), u32::MAX,
                    u32::MAX, u32::MAX, timer as u32, (features >> 24) as u32 & 15];
    if let Some(r) = redistributor(cpu) {
        info[3] = read(r, 12);
        info[4] = read(r, 0x14);
        if info[4] & 6 == 0 { info[5] = read(r + 0x10000, 0x100); }
    }
    info
}

unsafe fn counter() -> u64 {
    let value;
    asm!("isb", "mrs {}, cntvct_el0", out(reg) value);
    value
}

pub(super) unsafe fn timer_state() -> (u64, u64) {
    let (control, compare);
    asm!("isb", "mrs {}, cntv_ctl_el0", "mrs {}, cntv_cval_el0", out(reg) control, out(reg) compare);
    (control, compare)
}

#[repr(u32)]
pub(super) enum StopError { Busy = 2, Restore = 4, Pending = 5 }

/// Caller verified the boot CPU, IRQ mask, distributor and timer state.
/// Never wake the redistributor or acknowledge an interrupt here.
pub(super) unsafe fn stop_boot_timer(sgi: usize, saved: (u64, u64)) -> Result<(), StopError> {
    let bit = 1 << PPI;
    let [enabled, _, active, config] = local_state(sgi);
    if enabled != 0 || active & bit != 0
        || config & (2 << (2 * (PPI - 16))) != 0 { return Err(StopError::Busy); }
    asm!("msr cntv_ctl_el0, xzr", "isb");
    if !wait(|| read(sgi, 0x200) & bit == 0) {
        return Err(if restore_timer(saved) { StopError::Pending } else { StopError::Restore });
    }
    Ok(())
}

pub(super) unsafe fn restore_timer((ctl, compare): (u64, u64)) -> bool {
    asm!("msr cntv_ctl_el0, xzr", "isb", "msr cntv_cval_el0, {}", "isb",
         "msr cntv_ctl_el0, {}", "isb", in(reg) compare, in(reg) ctl & 3);
    let (after, deadline) = timer_state();
    let mask = if ctl & 1 == 0 { 3 } else { 7 };
    deadline == compare && after & mask == ctl & mask
}

/// Read only the local SGI/PPI frame after confirming that it is awake.
/// The second configuration word covers PPIs 16 through 31.
pub(super) unsafe fn local_state(sgi: usize) -> [u32; 4] {
    [read(sgi, 0x100), read(sgi, 0x200), read(sgi, 0x300), read(sgi, 0xc04)]
}

#[cfg(any(feature = "irq-test", feature = "tb128fu"))]
pub enum BootProbe { Snapshot, Timer, Ppi, Borrow, Route }

/// Boot CPU only, before enabling preemption. The board adapter must
/// validate the topology and map the diagnostic registers first.
#[cfg(any(feature = "irq-test", feature = "tb128fu"))]
pub unsafe fn boot_probe(probe: BootProbe) -> [u32; 8] {
    let (mpidr, daif): (u64, u64);
    asm!("mrs {}, mpidr_el1", "mrs {}, daif", out(reg) mpidr, out(reg) daif);
    if mpidr & 0xff00_ffffff != BOARD.affinity(0) || daif & (1 << 7) == 0 {
        return [u32::MAX; 8];
    }
    match probe {
        BootProbe::Snapshot => snapshot(0),
        BootProbe::Route => {
            extern "C" { static vectors: u8; }
            let (feature, vbar): (u64, u64);
            asm!("mrs {}, id_aa64pfr0_el1", "mrs {}, vbar_el1", out(reg) feature, out(reg) vbar);
            if (feature >> 24) & 15 == 0 { return [u32::MAX; 8]; }
            let sre: u64;
            asm!("mrs {}, ICC_SRE_EL1", out(reg) sre);
            let dist = read(BOARD.gic().0, 0);
            let valid = vbar == &raw const vectors as u64;
            let blocked = dcpu32_arm64::route_blockers(dist, sre as u32, daif as u32, valid);
            let mut out = [blocked, dist, sre as u32, daif as u32,
                           u32::MAX, u32::MAX, u32::MAX, valid as u32];
            // Do not access ICC registers with SRE off or acknowledge an IRQ.
            if sre & 1 != 0 {
                let (ctl, pmr, group): (u64, u64, u64);
                asm!("mrs {}, ICC_CTLR_EL1", "mrs {}, ICC_PMR_EL1", "mrs {}, ICC_IGRPEN1_EL1",
                     out(reg) ctl, out(reg) pmr, out(reg) group);
                out[4..7].copy_from_slice(&[ctl as u32, pmr as u32, group as u32]);
            }
            out
        }
        BootProbe::Timer => timer_test(),
        BootProbe::Borrow => masked_test(true),
        BootProbe::Ppi => {
            let Some(r) = redistributor(0) else { return [u32::MAX; 8]; };
            if read(r, 0x14) & 6 != 0 { return [u32::MAX; 8]; }
            let sgi = r + 0x10000;
            let [enabled, pending, active, config] = local_state(sgi);
            let priority = read_volatile((sgi + 0x400 + PPI as usize) as *const u8);
            let ctl = timer_state().0 as u32;
            [PPI, enabled, pending, active, config, read(sgi, 0x80), priority as u32,
             ctl & if ctl & 1 == 0 { 3 } else { 7 }]
        }
    }
}

/// Diagnostic access only unless the caller explicitly requests the
/// one-shot test. A lost USB reply must never cause a second attempt.
#[cfg(feature = "tb128fu")]
pub unsafe fn boot_window(deliver: bool) -> [u32; 8] {
    use core::sync::atomic::{AtomicBool, Ordering};
    static ATTEMPTED: AtomicBool = AtomicBool::new(false);
    const FAILED: [u32; 8] = [u32::MAX; 8];
    let route = || boot_probe(BootProbe::Route);
    let before = route();
    if before[0] != 1 || before[1] != 0 || before[6] != 0
        || crate::handoff::ROUND_ACTIVE.load(Ordering::Acquire) != 0
        || !crate::mmu::user_readable(0x40500000) {
        return FAILED;
    }
    let Some(r) = redistributor(0) else { return FAILED; };
    if read(r, 0x14) & 6 != 0 { return FAILED; }
    let d = BOARD.gic().0;
    // Discovery under the isolated root can only read the selected frame.
    if deliver && (BOARD != Board::Lenovo || r != BOARD.gic().1 || timer_state().0 != 5
        || crate::psci::states(8) != [0, 1, 1, 1, 1, 1, 1, 1]) {
        return FAILED;
    }
    let inside = crate::mmu::with_gic_control([d, d + 0xf000, r, r + 0x10000], || {
        let typer = read(d, 4);
        if typer != 0x7904f4 || spi_state(typer) != [0, 0]
            || local_state(r + 0x10000) != [0; 4] {
            return FAILED;
        }
        if !deliver { return route(); }
        if read(d, 0xffe8) != 0x3b || snapshot(0)[1] != 19_200_000
            || ATTEMPTED.swap(true, Ordering::AcqRel) { return FAILED; }
        boot_irq_with(&mut GicDistributor, Policy::UntilReset, false)
    });
    if !crate::mmu::user_readable(0x40500000) { return FAILED; }
    if !deliver {
        return if inside == before && route() == before { before } else { FAILED };
    }
    let mut result = inside;
    let mut expected = before;
    expected[0] = 0;
    expected[1] = 0x10;
    if result[0] == 0 && (route() != expected || result[7] != 0x10) {
        result[0] = 6;
    }
    result
}

/// Count visible standard SPIs without acknowledging or clearing any state.
/// Exclude the banked SGI/PPI word and the reserved IDs 1020..1023.
pub(super) unsafe fn spi_state(typer: u32) -> [u32; 2] {
    let d = BOARD.gic().0;
    let mut counts = [0; 2];
    for word in 1..=(typer & 31) as usize {
        let valid = if word == 31 { 0x0fff_ffff } else { u32::MAX };
        counts[0] += (read(d, 0x100 + word * 4) & valid).count_ones();
        counts[1] += (read(d, 0x300 + word * 4) & valid).count_ones();
    }
    counts
}

/// Exclusive idle timer only. Test the condition while keeping its output masked.
/// Never change distributor or redistributor state.
#[cfg(any(feature = "irq-test", feature = "tb128fu"))]
pub unsafe fn timer_test() -> [u32; 8] {
    masked_test(false)
}

#[cfg(any(feature = "irq-test", feature = "tb128fu"))]
unsafe fn masked_test(borrow: bool) -> [u32; 8] {
    let d = BOARD.gic().0;
    let pidr = read(d, 0xffe8);
    let typer = read(d, 4);
    let mut out = [1, 0, 0, 0, pidr, typer, 0, 0];
    if !matches!((pidr >> 4) & 15, 3 | 4) { return out; }
    [out[6], out[7]] = spi_state(typer);
    let hz: u64;
    asm!("mrs {}, cntfrq_el0", out(reg) hz);
    let (ctl, cval) = timer_state();
    if hz < 1000 || (!borrow && ctl & 1 != 0) { out[0] = 2; return out; }
    let mut pending = None;
    if borrow {
        // Only the expired firmware timer with forwarding disabled. Reject
        // live deadlines, sleeping frames and unknown physical profiles.
        out[0] = 2;
        let dist = read(d, 0);
        if ctl != 5 || dist & 0x80000007 != 0 || out[6] != 0 || out[7] != 0 { return out; }
        let Some(r) = redistributor(0) else { return out; };
        if read(r, 0x14) & 6 != 0 { return out; }
        let sgi = r + 0x10000;
        let bits = read(sgi, 0x200);
        if BOARD == Board::Lenovo && (dist != 0 || hz != 19_200_000 || pidr != 0x3b
            || typer != 0x7904f4 || local_state(sgi) != [0; 4] || bits != 0) { return out; }
        if let Err(code) = stop_boot_timer(sgi, (ctl, cval)) {
            out[0] = code as u32;
            return out;
        }
        pending = Some((sgi, bits));
    }
    let ticks = hz / 1000;
    let start = counter();
    asm!("msr cntv_cval_el0, {}", "msr cntv_ctl_el0, {}", "isb",
         in(reg) start.wrapping_add(ticks), in(reg) 3u64);
    let mut elapsed = 0;
    let mut state = 0;
    for _ in 0..1_000_000 {
        state = timer_state().0 & 7;
        elapsed = counter().wrapping_sub(start);
        if state != 3 || elapsed >= ticks * 20 { break; }
    }
    // Restore before evaluating any failure, including a polling timeout.
    let restored = restore_timer((ctl, cval));
    out[0] = if !restored { 4 }
        else if pending.is_some_and(|(sgi, bits)| !wait(|| read(sgi, 0x200) == bits)) { 5 }
        else if state != 7 || elapsed < ticks || elapsed >= ticks * 20 { 3 }
        else { 0 };
    out[1] = ticks as u32;
    out[2] = elapsed as u32;
    out[3] = state as u32;
    out
}

/// One cold CPU, no other workers, EL1 interrupts masked on the boot CPU.
/// ARE is a one-way transition. Disable forwarding after the experiment
/// without ever writing ARE back to zero.
#[cfg(any(feature = "irq-test", feature = "tb128fu"))]
pub unsafe fn irq_once(cpu: usize, user: bool) -> [u32; 8] {
    if cpu != 1 { return [u32::MAX; 8]; }
    run_once(cpu, user, false, &mut GicDistributor, Policy::UntilReset)
}

#[cfg(feature = "irq-test")]
pub(super) unsafe fn boot_irq_once(mask_source: bool) -> [u32; 8] {
    boot_irq_with(&mut GicDistributor, Policy::Reversible, mask_source)
}

// Both paths leave SRE alone. A cold probe consumes the ARE transition
// once, even if the interrupt times out or the caller loses its reply.
#[cfg(any(feature = "irq-test", feature = "tb128fu"))]
pub(super) unsafe fn boot_irq_with(
    dist: &mut impl Distributor, policy: Policy, mask_source: bool,
) -> [u32; 8] {
    use core::sync::atomic::Ordering;
    use crate::handoff::ROUND_ACTIVE;
    let route = boot_probe(BootProbe::Route);
    let Some(r) = redistributor(0) else { return [u32::MAX; 8]; };
    let Some(ctl) = dist.settled() else { return [u32::MAX; 8]; };
    let cold = policy == Policy::UntilReset;
    if route[0] & !1 != 0
        || (cold && (ctl != 0 || route[6] != 0 || timer_state().0 != 5))
        || (!cold && (route[0] != 0 || ctl != route[1]))
        || read(r, 0x14) & 6 != 0
        || ROUND_ACTIVE.compare_exchange(0, IRQ_ONCE, Ordering::AcqRel, Ordering::Acquire).is_err() {
        return [u32::MAX; 8];
    }
    let previous = LAST_IRQ.load(Ordering::Acquire);
    let vbar: u64;
    asm!("mrs {}, vbar_el1", out(reg) vbar);
    let mut result = [u32::MAX; 8];
    if let Some(saved) = crate::boot_timer::claim() {
        result = run_once(0, false, mask_source, dist, policy);
        asm!("msr vbar_el1, {}", "isb", in(reg) vbar);
        if !saved.restore() { result[0] = 6; }
    }
    LAST_IRQ.store(previous, Ordering::Release);
    ROUND_ACTIVE.store(0, Ordering::Release);
    result
}

#[cfg(any(feature = "irq-test", feature = "tb128fu"))]
unsafe fn run_once(
    cpu: usize, user: bool, mask_source: bool, dist: &mut impl Distributor, policy: Policy,
) -> [u32; 8] {
    use core::sync::atomic::Ordering;
    extern "C" { static vectors: u8; }
    let d = BOARD.gic().0;
    let info = snapshot(cpu);
    let Some(ctl) = dist.settled() else { return [u32::MAX; 8]; };
    let mut result = [1, ctl, ctl, u32::MAX, 0, 0, 0, ctl];
    if ctl & 0x80000007 != 0 || info[3] != BOARD.affinity(cpu) as u32 || info[7] == 0
        || info[6] & 1 != 0 { return result; }
    let check = timer_test();
    if check[0] != 0 || check[6] != 0 || check[7] != 0 { return result; }
    if BOARD == Board::Lenovo && (ctl != 0 || info[1] != 19_200_000
        || info[4] != 0 || info[5] != 0 || check[4] != 0x3b || check[5] != 0x7904f4) {
        return result;
    }
    let Some(r) = redistributor(cpu) else { return result; };
    let sgi = r + 0x10000;
    let bit = 1 << PPI;
    let (old_ctl, old_cval) = timer_state();
    asm!("msr vbar_el1, {}", "isb", in(reg) &raw const vectors);
    LAST_IRQ.store(u32::MAX, Ordering::Release);
    let Some(route) = Route::prepare(dist, policy) else {
        result[0] = 2;
        result[7] = read(d, 0);
        return result;
    };
    let group = read(sgi, 0x80);
    let priority = (sgi + 0x400 + PPI as usize) as *mut u8;
    let saved_priority = read_volatile(priority);
    result[0] = 3;
    // Affinity routing can change the visible interrupt state. Recheck
    // ownership before enabling the PPI or forwarding any group.
    if spi_state(read(d, 4)) != [0, 0] || read(sgi, 0x100) != 0
        || (read(sgi, 0x200) | read(sgi, 0x300)) & bit != 0
        || enable_timer(cpu).is_none() {
        result[7] = read(d, 0);
        return result;
    }
    result[5] = read(sgi, 0x100);
    if result[5] == bit {
        let enabled = route.enable(dist);
        result[2] = dist.settled().unwrap_or(u32::MAX);
        if enabled {
            let ticks = u64::from(check[1]);
            let (valid, elapsed) = if user {
                let (valid, elapsed, pc, progress) = user_timer(ticks);
                result[1] = pc;
                result[5] = progress;
                (valid, elapsed)
            } else {
                let start = counter();
                asm!("msr cntv_tval_el0, {}", "msr cntv_ctl_el0, {}", "isb", "msr daifclr, #2",
                     in(reg) ticks, in(reg) if mask_source { 3u64 } else { 1u64 });
                while timer_state().0 & 1 != 0 && counter().wrapping_sub(start) < ticks * 50 {
                    core::hint::spin_loop();
                }
                asm!("msr daifset, #2", "isb");
                (true, counter().wrapping_sub(start))
            };
            result[3] = LAST_IRQ.load(Ordering::Acquire);
            result[4] = elapsed as u32;
            result[6] = timer_state().0 as u32 & 3;
            result[0] = if !valid { 7 } else if result[3] == PPI && result[6] == 0
                && (ticks..ticks * 50).contains(&elapsed) { 0 } else { 5 };
        } else { result[0] = 4; }
    }
    disable_timer(sgi);
    let quiet = route.disable(dist);
    let idle = wait(|| read(r, 0) & 8 == 0);
    write(sgi, 0x280, bit);
    write_volatile(priority, saved_priority);
    write(sgi, 0x80, group);
    asm!("msr cntv_cval_el0, {}", "msr cntv_ctl_el0, {}", "dsb sy", "isb",
         in(reg) old_cval, in(reg) old_ctl & 3);
    result[7] = dist.settled().unwrap_or(u32::MAX);
    let (ctl_after, cval_after) = timer_state();
    if !idle || !quiet || read(sgi, 0x100) != 0
        || (read(sgi, 0x300) | read(sgi, 0x200)) & bit != 0
        || read(sgi, 0x80) != group || read_volatile(priority) != saved_priority
        || ctl_after & 3 != old_ctl & 3 || cval_after != old_cval {
        result[0] = 6;
    }
    result
}

/// Run a fixed bounded loop. A valid IRQ returns its original PC, then
/// a masked resume must reach SVC 7 without losing either loop counter.
#[cfg(any(feature = "irq-test", feature = "tb128fu"))]
unsafe fn user_timer(ticks: u64) -> (bool, u64, u32, u32) {
    extern "C" { fn irq_loop(); fn irq_resumed(); }
    const LIMIT: u64 = 0x1000000;
    let entry = irq_loop as *const () as u64;
    let mut frame = crate::Frame { pc: entry, pstate: 0x340, ..crate::Frame::EMPTY };
    frame.x[10] = LIMIT;
    let translation = crate::mmu::Translation::save();
    crate::mmu::enable_irq_probe();
    let start = counter();
    asm!("msr cntv_tval_el0, {}", "msr cntv_ctl_el0, {}", "isb",
         in(reg) ticks, in(reg) 1u64);
    let irq = crate::handoff::round_enter(&mut frame);
    let elapsed = counter().wrapping_sub(start);
    let pc = frame.pc;
    let progress = frame.x[11];
    let valid = irq == u64::MAX && frame.pstate & 0x8f == 0
        && (entry..entry + 16).contains(&pc) && pc & 3 == 0
        && frame.x[10].wrapping_add(progress) == LIMIT + u64::from(matches!(pc - entry, 4 | 8));
    frame.x[12] = 1;
    frame.pstate |= 0x80;
    let resumed = valid && crate::handoff::round_enter(&mut frame) == 0x56000007
        && frame.pc == irq_resumed as *const () as u64
        && frame.x[10].wrapping_add(frame.x[11]) == LIMIT + 1;
    translation.restore();
    (resumed, elapsed, pc as u32, progress as u32)
}

/// CPU 0 unmasks delivery only during timed EL0 execution.
#[cfg(feature = "tablet-smp")]
pub(super) unsafe fn worker_route(start: bool) -> bool {
    static mut ACTIVE: Option<Route> = None;
    let active = &mut *(&raw mut ACTIVE);
    let (d, r, _) = BOARD.gic();
    if start && (active.is_some() || crate::psci::states(8) != [0,1,1,1,1,1,1,1]
        || boot_window(false)[0] != 1 || timer_state().0 != 5) { return false; }
    let status = crate::mmu::with_gic_control([d, d + 0xf000, r, r + 0x10000], || {
        let mut dist = GicDistributor;
        let failed = [u32::MAX; 8];
        if start {
            if dist.settled() != Some(0) || read(d, 0xffe8) != 0x3b
                || snapshot(0)[1] != 19_200_000 { return failed; }
            let Some(route) = Route::prepare(&mut dist, Policy::UntilReset) else { return failed; };
            if spi_state(read(d, 4)) != [0, 0]
                || !dcpu32_arm64::routing::worker_coordinator_idle(local_state(r + 0x10000))
            { return failed; }
            #[cfg(not(feature = "worker-probe"))]
            {
                // Claim the expired local level source while forwarding is quiet.
                let Some(saved) = crate::boot_timer::claim() else { return failed; };
                if enable_timer(0) != Some(saved.sgi) || !route.enable(&mut dist) {
                    disable_timer(saved.sgi);
                    assert!(saved.restore());
                    return failed;
                }
                crate::preemption::adopt(saved, route);
            }
            #[cfg(feature = "worker-probe")]
            {
                if !route.enable(&mut dist) { return failed; }
                *active = Some(route);
            }
        } else if !active.take().is_some_and(|route| route.disable(&mut dist)) {
            return failed;
        }
        [0; 8]
    });
    status == [0; 8]
}

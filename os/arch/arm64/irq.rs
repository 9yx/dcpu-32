//! Early per-CPU bring-up with the MMU off. No scheduler state is shared.
//! A secondary must take three local timer IRQs before reporting success.
use core::arch::{asm, global_asm};
use dcpu32_arm64::routing::{Distributor, Policy};
use crate::gic::{BootProbe, read, write, wait, enable_timer, disable_timer, PPI};
use core::sync::atomic::{AtomicU64, Ordering};

use crate::psci::{self, BOARD};

#[repr(align(64))]
struct ResultSlot(AtomicU64);
static RESULTS: [ResultSlot; 8] = [const { ResultSlot(AtomicU64::new(0)) }; 8];

const RESCHEDULE: u32 = 1;

pub unsafe fn enable_reschedule(sgi: usize, priority_value: u8) -> Option<(u32, u8)> {
    let bit = 1 << RESCHEDULE;
    // Never discard a pending edge owned by an earlier user.
    if (read(sgi, 0x100) | read(sgi, 0x200) | read(sgi, 0x300)) & bit != 0 { return None; }
    let priority = (sgi + 0x400 + RESCHEDULE as usize) as *mut u8;
    let group = read(sgi, 0x80);
    let saved = (group & bit, core::ptr::read_volatile(priority));
    write(sgi, 0x80, group | bit);
    core::ptr::write_volatile(priority, priority_value);
    write(sgi, 0x100, bit);
    asm!("dsb sy", "isb");
    Some(saved)
}

// Called with IRQs masked and the redistributor still identity-addressable.
// One edge per CPU, from its predecessor. Neither source can be taken
// before ERET and the timer level remains asserted until stopped.
pub unsafe fn pend_both(cpu: usize, count: usize, sgi: usize) -> bool {
    reschedule(cpu, ((1u16 << count) - 1) as u8, 1 << ((cpu + 1) % count));
    crate::preemption::arm_timer(0);
    let both = (1 << RESCHEDULE) | (1 << PPI);
    wait(|| read(sgi, 0x200) & both == both)
}

pub unsafe fn restore_reschedule(sgi: usize, (group, priority): (u32, u8), coalesce: bool) -> bool {
    let bit = 1 << RESCHEDULE;
    write(sgi, 0x180, bit);
    // Only the timer-winning collision has one outstanding, owned edge.
    // Its reschedule is already satisfied by this return to the scheduler.
    let pending = read(sgi, 0x200) & bit != 0;
    if coalesce && pending { write(sgi, 0x280, bit); }
    asm!("dsb sy");
    if !wait(|| read(sgi - 0x10000, 0) & 8 == 0
        && read(sgi, 0x100) & bit == 0
        && (read(sgi, 0x200) | read(sgi, 0x300)) & (bit | (1 << PPI)) == 0) {
        return false;
    }
    let addr = (sgi + 0x400 + RESCHEDULE as usize) as *mut u8;
    core::ptr::write_volatile(addr, priority);
    write(sgi, 0x80, (read(sgi, 0x80) & !bit) | group);
    asm!("dsb sy", "isb");
    pending == coalesce && read(sgi, 0x80) & bit == group && core::ptr::read_volatile(addr) == priority
}

pub unsafe fn reschedule(sender: usize, active: u8, requested: u8) {
    BOARD.reschedule_targets(sender, active, requested, |targets| {
        asm!("dsb ishst", "msr ICC_SGI1R_EL1, {}", "isb",
             in(reg) (u64::from(RESCHEDULE) << 24) | targets);
    });
}

global_asm!(r#"
.section .text
.balign 16
.global secondary
secondary:
    msr daifset, #15
    cmp x0, #8
    b.hs 1f
    cbz x0, 1f
    msr spsel, #1
    ldr x1, =secondary_stacks
    add x1, x1, x0, lsl #14
    mov sp, x1
    adr x1, vectors
    msr vbar_el1, x1
    isb
    bl secondary_main
1:  wfe
    b 1b

// The common EL0 vector has already saved x0 and x1 and acknowledged
// the interrupt. Only the virt reschedule round accepts a non-timer ID.
.global user_reschedule
user_reschedule:
    // End the interrupted slice before EOI, just as on the timer path.
    msr cntv_ctl_el0, xzr
    isb
    msr ICC_EOIR1_EL1, x0
    cmp x0, #{ipi}
    b.ne user_irq_fault
    // Keep the acknowledged INTID in x0 on either rejection path.
    ldr x1, =ROUND_ACTIVE
    ldar w1, [x1]
    sub w1, w1, #{round}
    cmp w1, #{last}
    b.hi user_irq_fault
    mov x1, #-2
    b save_el0
.ltorg
.section .bss
.balign 64
secondary_stacks:
    .skip 7 * 16384
.text
"#, ipi = const RESCHEDULE, round = const crate::user_round::IPI_ROUND,
    last = const crate::user_round::IPI_COLLISION - crate::user_round::IPI_ROUND);

unsafe fn timer_test(cpu: usize) -> bool {
    let Some(sgi) = enable_timer(cpu) else { return false; };
    let mut ok = true;
    for _ in 0..3 {
        asm!("msr cntv_tval_el0, {}", "msr cntv_ctl_el0, {}", "isb", "msr daifclr, #2",
             in(reg) 20000u64, in(reg) 1u64);
        ok = wait(|| {
            let ctl: u64;
            asm!("mrs {}, cntv_ctl_el0", out(reg) ctl);
            ctl & 1 == 0
        });
        asm!("msr daifset, #2", "msr cntv_ctl_el0, xzr", "isb");
        if !ok { break; }
    }
    disable_timer(sgi);
    ok
}

#[no_mangle]
unsafe extern "C" fn secondary_main(cpu: usize) {
    let result = if timer_test(cpu) { 1 } else { 2 };
    RESULTS[cpu].0.store(result, Ordering::Release);
    asm!("dsb sy", "sev");
    psci::call(0x84000002, 0, 0, 0);
}

// Reproduce both a still-owned deadline and the enabled, expired
// timer observed on TB128FU. No timer PPI may escape into early boot.
pub unsafe fn inherited_timer() {
    let now: u64;
    asm!("mrs {}, cntvct_el0", out(reg) now);
    let future = now + (1 << 40);
    asm!("msr cntv_cval_el0, {}", "msr cntv_ctl_el0, {}", "isb",
         in(reg) future, in(reg) 1u64);
    assert!(crate::preemption::claim().is_none());
    assert_eq!(crate::gic::boot_probe(BootProbe::Borrow)[0], 2);
    let sgi = crate::gic::wake_local(0).unwrap();
    assert_eq!(crate::gic::boot_irq_once(false), [u32::MAX; 8]);
    assert_eq!(crate::handoff::ROUND_ACTIVE.load(Ordering::Acquire), 0);
    assert_eq!(crate::gic::timer_state(), (1, future));
    asm!("msr cntv_ctl_el0, {}", "isb", "msr cntv_cval_el0, {}", "isb",
         in(reg) 3u64, in(reg) 1u64);
    assert!(crate::preemption::claim().is_none());
    assert_eq!(crate::gic::boot_probe(BootProbe::Borrow)[0], 2);
    assert_eq!(crate::gic::timer_state(), (7, 1));
    asm!("msr cntv_ctl_el0, {}", "isb", in(reg) 1u64);
    assert_eq!(crate::gic::timer_state(), (5, 1));
    assert!(wait(|| read(sgi, 0x200) & (1 << PPI) != 0));
    let before = crate::gic::boot_probe(BootProbe::Ppi);
    assert_eq!(&before[..4], &[PPI, 0, 1 << PPI, 0]);
    assert_eq!(before[4] & (2 << (2 * (PPI - 16))), 0);
    assert_eq!(before[7], 5);
    let result = crate::gic::boot_probe(BootProbe::Borrow);
    assert_eq!(result[0], 0);
    assert_eq!(result[3], 7);
    crate::virt::stage(b"Masked boot timer deadline OK");
    assert_eq!(crate::gic::timer_state(), (5, 1));
    assert_eq!(crate::gic::boot_probe(BootProbe::Ppi), before);
    check_boot_irq();
    // Distinguish handback from both reset defaults and scheduler settings.
    asm!("msr ICC_CTLR_EL1, {}", "isb", "msr ICC_PMR_EL1, {}", "isb",
         in(reg) boot_interface()[1] | 2, in(reg) 0x40u64);
    core::ptr::write_volatile((sgi + 0x400 + PPI as usize) as *mut u8, 0x60);
    asm!("dsb sy");
    check_timer_owner();
    // Forwarding is off. Leave an inherited SGI pending until the
    // simulated owner (this fixture) clears its own edge.
    let bit = 1 << RESCHEDULE;
    write(sgi, 0x200, bit);
    asm!("dsb sy");
    assert_eq!(read(sgi, 0x200), (1 << PPI) | bit);
    assert!(enable_reschedule(sgi, 0x80).is_none());
    assert_eq!(read(sgi, 0x200), (1 << PPI) | bit);
    write(sgi, 0x280, bit);
    asm!("dsb sy");
    check_timer_owner();
    crate::virt::stage(b"Pending reschedule SGI preserved");
    // An inherited SPI must prevent takeover even with forwarding off.
    let d = BOARD.gic().0;
    for offset in [0x104, 0x304] {
        assert_eq!(read(d, offset), 0);
        write(d, offset, 1);
        asm!("dsb sy");
        assert_eq!(read(d, offset), 1);
        assert!(crate::preemption::claim().is_none());
        assert_eq!(read(d, offset), 1);
        assert_eq!(read(d, 0), 0x50);
        assert_eq!(crate::gic::timer_state(), (5, 1));
        check_timer_owner();
        write(d, offset + 0x80, 1);
        asm!("dsb sy");
        assert!(wait(|| read(d, 0) >> 31 == 0 && read(d, offset) == 0));
    }
    crate::virt::stage(b"Boot CPU refused enabled and active SPI");
}

pub(super) unsafe fn check_timer_owner() {
    let interface = boot_interface();
    assert_eq!(interface[1] & 2, 2);
    assert_eq!(&interface[2..4], &[0x40, 0]);
    let local = crate::gic::boot_probe(BootProbe::Ppi);
    assert_eq!(local, [PPI, 0, 1 << PPI, 0, 0, 0, 0x60, 5]);
}

// Include the CPU interface and vector base in the independent readback.
// An expired firmware timer reasserts its level after the PPI is disabled.
unsafe fn boot_interface() -> [u64; 6] {
    let (vbar, ctl, pmr, group, daif, sre);
    asm!("mrs {}, vbar_el1", "mrs {}, ICC_CTLR_EL1", "mrs {}, ICC_PMR_EL1",
         "mrs {}, ICC_IGRPEN1_EL1", "mrs {}, daif", "mrs {}, ICC_SRE_EL1",
         out(reg) vbar, out(reg) ctl, out(reg) pmr, out(reg) group, out(reg) daif, out(reg) sre);
    [vbar, ctl, pmr, group, daif, sre]
}

unsafe fn check_boot_irq() {
    use crate::mmu::{self, Tables};
    static mut DIAGNOSTIC: Tables<3> = Tables::empty();
    let dist = BOARD.gic().0;
    let r = crate::gic::redistributor(0).unwrap();
    assert_eq!(r, BOARD.gic().1);
    let pages = [dist, dist + 0xf000, r, r + 0x10000];
    mmu::init_idle();
    let diagnostic = mmu::gic_root(&mut *(&raw mut DIAGNOSTIC), pages, false);
    let saved = mmu::Translation::save();
    mmu::enable(diagnostic as usize, false);
    for addr in pages { mmu::check_device_page(addr, false); }
    // Use non-default EOI mode and priority mask to expose missed restores.
    let original = boot_interface();
    asm!("msr ICC_CTLR_EL1, {}", "isb", "msr ICC_PMR_EL1, {}", "isb",
         in(reg) original[1] | 2, in(reg) 0x40u64);
    let interface = boot_interface();
    assert_eq!(interface[1] & 2, 2);
    assert_eq!(interface[2], 0x40);
    let route = crate::gic::boot_probe(BootProbe::Route);
    assert_eq!(route[1], 0x50);
    assert_eq!(route, [0, read(dist, 0), interface[5] as u32, interface[4] as u32,
                       interface[1] as u32, 0x40, interface[3] as u32, 1]);
    let before = crate::gic::boot_probe(BootProbe::Snapshot);
    let local = crate::gic::boot_probe(BootProbe::Ppi);
    let timer = crate::gic::timer_state();
    crate::handoff::ROUND_ACTIVE.store(crate::gic::USER_IRQ_ONCE, Ordering::Release);
    assert_eq!(crate::gic::boot_irq_once(false), [u32::MAX; 8]);
    assert_eq!(crate::handoff::ROUND_ACTIVE.swap(0, Ordering::AcqRel), crate::gic::USER_IRQ_ONCE);
    for masked in [true, false] {
        let result = mmu::with_gic_control(pages, || crate::gic::boot_irq_once(masked));
        assert_eq!(result[0], if masked { 5 } else { 0 });
        assert_eq!(result[3], if masked { u32::MAX } else { PPI });
        if masked {
            assert!(result[4] >= before[1] / 1000 * 50);
            assert_eq!(result[6], 3);
        }
        assert_eq!(boot_interface(), interface);
        assert_eq!(crate::gic::boot_probe(BootProbe::Route), route);
        assert_eq!(crate::gic::timer_state(), timer);
        assert_eq!(crate::gic::boot_probe(BootProbe::Snapshot), before);
        assert_eq!(crate::gic::boot_probe(BootProbe::Ppi), local);
        assert_eq!(crate::handoff::ROUND_ACTIVE.load(Ordering::Acquire), 0);
    }
    for (late_spi, masked) in [(true, false), (false, true), (false, false)] {
        let mut port = crate::gic::test_distributor();
        let mut cold = Cold { port: &mut port, writes: 0, late_spi };
        let result = mmu::with_gic_control(pages, || {
            crate::gic::boot_irq_with(&mut cold, Policy::UntilReset, masked)
        });
        if late_spi {
            assert_eq!(result[0], 3);
            assert_eq!(result[3], u32::MAX);
            assert_eq!(cold.writes, 1);
            assert_eq!(read(dist, 0), 0x50);
            assert_eq!(read(dist, 0x104), 1);
            mmu::with_gic_control(pages, || {
                write(dist, 0x184, 1);
                asm!("dsb sy");
                [0; 8]
            });
            assert!(wait(|| read(dist, 0) == 0x50 && read(dist, 0x104) == 0));
        } else {
            assert_eq!(result[0], if masked { 5 } else { 0 });
            assert_eq!(&result[1..3], &[0, 0x12]);
            assert_eq!(result[3], if masked { u32::MAX } else { PPI });
            assert_eq!(result[7], 0x10);
            assert_eq!(cold.writes, 3);
        }
        // A second call must refuse even with read-only diagnostic pages.
        assert_eq!(crate::gic::boot_irq_with(&mut cold, Policy::UntilReset, false), [u32::MAX; 8]);
        assert_eq!(boot_interface(), interface);
        assert_eq!(crate::gic::timer_state(), timer);
        assert_eq!(crate::gic::boot_probe(BootProbe::Ppi), local);
        assert_eq!(crate::handoff::ROUND_ACTIVE.load(Ordering::Acquire), 0);
    }
    asm!("msr ICC_CTLR_EL1, {}", "isb", "msr ICC_PMR_EL1, {}", "isb",
         in(reg) original[1], in(reg) original[2]);
    assert_eq!(boot_interface(), original);
    saved.restore();
    assert_eq!(mmu::Translation::save(), saved);
    crate::virt::stage(b"Cold boot CPU IRQ timeout + delivery + replay refusal OK");
    crate::virt::stage(b"Boot CPU GIC EL1 permissions restored");
    crate::virt::stage(b"Boot CPU IRQ timeout + delivery restored");
}

/// QEMU starts at 0x50. Model just the Lenovo view of DS and the initial
/// ARE bit. All writes retain QEMU's DS and ARE, and Group 1 is real.
struct Cold<'a, D> {
    port: &'a mut D,
    writes: usize,
    late_spi: bool,
}
impl<D: Distributor> Distributor for Cold<'_, D> {
    fn settled(&mut self) -> Option<u32> {
        let actual = self.port.settled()?;
        assert_eq!(actual & 0x50, 0x50);
        Some(actual & if self.writes == 0 { !0x50 } else { !0x40 })
    }
    fn write(&mut self, value: u32) {
        assert_eq!(value, [0x10, 0x12, 0x10][self.writes]);
        self.port.write(value | 0x40);
        self.writes += 1;
        if self.late_spi && self.writes == 1 {
            // Expose an inherited SPI only after the ARE write.
            unsafe { write(BOARD.gic().0, 0x104, 1); asm!("dsb sy"); }
        }
    }
}

pub(super) unsafe fn check_cold_route(port: &mut impl dcpu32_arm64::routing::Distributor) {
    use dcpu32_arm64::routing::Route;
    let mut cold = Cold { port, writes: 0, late_spi: false };
    assert_eq!(cold.settled(), Some(0));
    assert!(Route::prepare(&mut cold, Policy::Reversible).is_none());
    assert_eq!(cold.writes, 0);
    let route = Route::prepare(&mut cold, Policy::UntilReset).unwrap();
    assert_eq!(cold.settled(), Some(0x10));
    assert!(route.enable(&mut cold));
    assert_eq!(read(BOARD.gic().0, 0), 0x52);
    let delivered = timer_test(0);
    assert!(route.disable(&mut cold));
    assert_eq!(cold.writes, 3);
    assert_eq!(cold.settled(), Some(0x10));
    assert_eq!(read(BOARD.gic().0, 0), 0x50);
    assert!(delivered);
    crate::virt::stage(b"Modeled ARE=0 + CPU 0 timer x3 OK");
}

pub unsafe fn run(count: usize) -> Option<dcpu32_arm64::routing::Route> {
    extern "C" { fn secondary(); }
    let (dist, _, _) = BOARD.gic();
    let ctl = read(dist, 0);
    let after = crate::gic::boot_probe(BootProbe::Ppi);
    if after[..4] != [PPI, 0, 0, 0] || after[7] != 0 { return None; }
    let initial = crate::gic::boot_probe(BootProbe::Snapshot);
    if initial[0] != PPI || initial[3] != 0 || crate::gic::boot_probe(BootProbe::Timer)[0] != 0
        || crate::gic::boot_probe(BootProbe::Snapshot) != initial { return None; }
    // The cold CPU 1 probes run before scheduler forwarding starts.
    if count > 1 {
        let first = crate::handoff::irq_once(count, false);
        if first[0] != 0 || first[3] != PPI || first[7] != ctl | 0x10
            || crate::handoff::irq_once(count, false) != [u32::MAX; 8] { return None; }
        let probe = crate::handoff::irq_once(count, true);
        if probe[0] != 0 || probe[3] != PPI || probe[7] != ctl | 0x10
            || crate::handoff::irq_once(count, true) != [u32::MAX; 8] { return None; }
    }
    let route = crate::gic::enable_distributor();
    for cpu in 1..count {
        if psci::call(0xc4000003, BOARD.affinity(cpu), secondary as *const () as u64, cpu as u64) != 0 {
            return None;
        }
    }
    if !timer_test(0) { return None; }
    for cpu in 1..count {
        if !wait(|| RESULTS[cpu].0.load(Ordering::Acquire) != 0)
            || RESULTS[cpu].0.load(Ordering::Acquire) != 1
            || !wait(|| psci::affinity(cpu) == 1) {
            return None;
        }
    }
    Some(route)
}

// Both IPC tasks start runnable. After five quanta the server blocks
// on a timed receive and the client continues computing until the IRQ.
static TICKS: AtomicU64 = AtomicU64::new(0);
const QUANTA: u64 = 5;
static RECEIVE_AT: AtomicU64 = AtomicU64::new(0);
static CLIENT_START: AtomicU64 = AtomicU64::new(0);

pub(super) unsafe fn start_scheduler() {
    extern "C" { fn timed_client(); fn timed_server(); }
    // Already pending before WFI: the masked IRQ must still wake the CPU.
    crate::preemption::idle(0);
    crate::FRAMES[0].pc = timed_client as *const () as u64;
    crate::FRAMES[1].pc = timed_server as *const () as u64;
}

pub(super) unsafe fn check_dispatch(kernel: &crate::Kernel, slot: usize, dispatch_at: u64) {
    let ticks = TICKS.load(Ordering::Relaxed);
    if ticks > QUANTA {
        if slot == 1 { RECEIVE_AT.store(crate::micros() + 25_000, Ordering::Relaxed); }
        return;
    }
    if ticks == QUANTA && slot == 1 {
        // Let the server submit its absolute wait before timing the client.
        RECEIVE_AT.store(crate::micros() + 5_000, Ordering::Relaxed);
        return;
    }
    if ticks == QUANTA {
        CLIENT_START.store(dispatch_at, Ordering::Relaxed);
        assert!(kernel.has_deadlines() && kernel.timer_delay() < kernel.dispatch_quantum());
        assert_eq!(kernel.timer_deadline(dispatch_at), RECEIVE_AT.load(Ordering::Relaxed));
    } else {
        assert_eq!(slot, ticks as usize % 2);
        assert_eq!(kernel.timer_deadline(dispatch_at), dispatch_at + u64::from(kernel.dispatch_quantum()));
    }
}

pub(super) fn check_idle(deadline: u64) {
    assert_eq!(deadline, RECEIVE_AT.load(Ordering::Relaxed));
}

pub(super) unsafe fn finish_scheduler() {
    assert_eq!(TICKS.load(Ordering::Relaxed), QUANTA + 1);
    crate::virt::stage(b"EL1 idle WFI + deferred IPC OK");
}

pub(super) unsafe fn tick(slot: usize, saved: &crate::Frame, entered: u64, budget: u32) {
    let ticks = TICKS.fetch_add(1, Ordering::Relaxed);
    assert!(ticks <= QUANTA);
    assert_eq!(slot, if ticks == QUANTA { 0 } else { ticks as usize % 2 });
    // A first IRQ may be pending at ERET. By the second, each task must
    // have reached its loop with its own register marker and stack.
    if ticks >= 2 {
        let marker = 0xabcd_0000_0000_0041 + slot as u64;
        assert_eq!(saved.x[19], marker);
        assert_eq!(saved.x[8], marker);
        let lane = u128::from(marker);
        assert!(saved.fp.iter().all(|&q| q == (lane << 64 | lane)));
        assert_eq!(saved.fpcr, (marker & 3) << 22);
        assert_eq!(saved.fpsr, marker & 3);
        let expected_sp = if slot == 0 { &raw const crate::client_sp } else { &raw const crate::server_sp };
        assert_eq!(saved.sp, expected_sp as u64);
    }
    if ticks == QUANTA {
        assert!(entered >= RECEIVE_AT.load(Ordering::Relaxed));
        let used = entered - CLIENT_START.load(Ordering::Relaxed);
        // Host scheduling may delay the IRQ past the end of the slice.
        assert_eq!(budget, if used < 10_000 { 10_000 - used as u32 } else { 10_000 });
        if used < 10_000 { crate::virt::stage(b"EL0 partial quantum retained"); }
        crate::virt::stage(b"EL0 scheduler timer x5 + IPC deadline OK");
    }
}

global_asm!(r#"
.section .fixture, "ax"
.global timed_client, timed_server
timed_client:
    mov x19, #0x41
    mov x11, #{done}
    bl timed_wait
    mov x0, #2
    mov x1, #17
    mov x8, #1
    svc #0
    cbnz x8, 2f
    cmp x1, #18
    b.ne 2f
    b client
timed_server:
    mov x19, #0x42
    mov x11, #{quanta}
    bl timed_wait
    mov x8, #{receive}
    bl timed_receive
    // A caller returns its process in x8 and endpoint in x0. The timed
    // kernel events above and below return zero in both registers.
    mov x8, #{receive_process}
    svc #0
    cmp x8, #1
    b.ne 2f
    cmp x0, #1
    b.ne 2f
    cmp x1, #17
    b.ne 2f
    mov x1, #0
    mov x8, #{defer}
    svc #0
    cbnz x8, 2f
    mov x8, #{receive_process}
    bl timed_receive
    mov x0, #1
    mov x1, #18
    mov x8, #3
    svc #0
    cbnz x8, 2f
    b server
timed_receive:
    ldr x9, ={deadline}
    ldr x2, [x9]
    lsr x3, x2, #32
    mov x0, #0
    mov x1, #{interest}
    mov x4, #0
    svc #0
    cbnz x8, 2f
    cbnz x0, 2f
    cbnz x1, 2f
    cmp x2, #{event}
    b.ne 2f
    ldr x9, ={ticks}
    ldr x10, [x9]
    cmp x10, #{done}
    b.ne 2f
    ret
.arch_extension simd
timed_wait:
    movk x19, #0xabcd, lsl #48
    .irp n, 0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23,24,25,26,27,28,29,30,31
    dup v\n\().2d, x19
    .endr
    and x10, x19, #3
    msr fpsr, x10
    lsl x10, x10, #22
    msr fpcr, x10
    msr tpidr_el0, x19
    mov x0, x19
    mov x1, x19
    mov x2, x19
    mov x3, x19
    mov x4, x19
    mov x8, x19
    ldr x9, ={ticks}
1:  ldr x10, [x9]
    cmp x10, x11
    b.lo 1b
    umov x10, v31.d[1]
    cmp x10, x19
    b.ne 2f
    mrs x10, tpidr_el0
    cmp x10, x19
    ccmp x0, x19, #0, eq
    ccmp x1, x19, #0, eq
    ccmp x2, x19, #0, eq
    ccmp x3, x19, #0, eq
    ccmp x4, x19, #0, eq
    ccmp x8, x19, #0, eq
    b.ne 2f
    ret
2:  svc #2
.ltorg
.text
"#, ticks = sym TICKS, quanta = const QUANTA, done = const QUANTA + 1,
    defer = const dcpu32_os_abi::DEFER_REPLY,
    deadline = sym RECEIVE_AT, receive = const dcpu32_os_abi::RECEIVE_EVENT,
    receive_process = const dcpu32_os_abi::process::RECEIVE_PROCESS_EVENT,
    interest = const dcpu32_os_abi::RECEIVE_DEADLINE, event = const dcpu32_os_abi::EVENT_DEADLINE);

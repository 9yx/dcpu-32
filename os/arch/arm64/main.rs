//! Single-writer ARM64 integration of the kernel scheduler and synchronous IPC.
#![no_std]
#![no_main]

#[cfg(all(feature = "irq-test", feature = "tb128fu"))]
compile_error!("irq-test requires the QEMU virt interrupt controller");

#[cfg(all(feature = "tablet-smp", feature = "virt-process"))]
compile_error!("Physical worker probe requires the Lenovo board profile");

mod boot_timer;
#[cfg(any(feature = "irq-test", feature = "virt-process", feature = "tablet-smp"))]
mod ipi;
mod exec;
#[cfg(any(not(feature = "tb128fu"), feature = "virt-process", feature = "tablet-smp"))]
mod preemption;

use dcpu32_arm64::topology::Board;
#[cfg(all(feature = "tb128fu", not(feature = "virt-process")))]
const BOARD: Board = Board::Lenovo;
#[cfg(any(not(feature = "tb128fu"), feature = "virt-process"))]
const BOARD: Board = Board::Virt;

use dcpu32_microkernel::scheduler;

#[cfg(not(feature = "tb128fu"))]
mod virt;
#[cfg(not(feature = "tb128fu"))]
use virt::{check_virt, finish};
use core::arch::global_asm;
#[cfg(feature = "tb128fu")]
use dcpu32_arm64::entry_policy;
#[cfg(feature = "tb128fu")]
mod monitor;
#[cfg(feature = "tb128fu")]
#[path = "tb128fu/mod.rs"]
mod tablet;

use scheduler::{Context, Kernel};

#[cfg(feature = "irq-test")]
mod irq;
#[cfg(feature = "irq-test")]
mod user_round;
#[cfg(any(feature = "irq-test", feature = "tb128fu"))]
mod psci;
#[cfg(any(feature = "irq-test", feature = "tb128fu"))]
mod handoff;
mod gic;
#[cfg(any(feature = "irq-test", feature = "tb128fu"))]
mod mmu;
#[cfg(any(feature = "irq-test", feature = "tb128fu"))]
mod smp;
extern "C" { fn local_irq(); fn user_irq(); }
global_asm!(include_str!("entry.S"),
    vectors_offset = const core::mem::offset_of!(Frame, fp),
    control_offset = const core::mem::offset_of!(Frame, fpcr),
    round = const cfg!(any(feature = "irq-test", feature = "tb128fu")) as usize,
    irq_handler = sym local_irq, user_irq = sym user_irq);
const _: &str = include_str!("virt.ld");

#[cfg(feature = "tb128fu")]
#[used]
#[link_section = ".user"]
static USER: [u8; include_bytes!(env!("ARM64_USER")).len()] = *include_bytes!(env!("ARM64_USER"));

extern "C" {
    fn client();
    fn server();
    static client_sp: u8;
    static server_sp: u8;
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Frame {
    x: [u64; 31],
    sp: u64,
    pc: u64,
    pstate: u64,
    // Keep the 34-word USB register prefix stable. The rest stays EL1-only.
    fp: [u128; 32],
    fpcr: u64,
    fpsr: u64,
}

impl Frame {
    const EMPTY: Self = Self {
        x: [0; 31], sp: 0, pc: 0, pstate: 0x3c0,
        fp: [0; 32], fpcr: 0, fpsr: 0,
    };
}
const _: () = assert!(core::mem::offset_of!(Frame, fp) == 272 && size_of::<Frame>() == 800);

// An IRQ resumes the native frame without an IPC reply.
#[cfg(any(not(feature = "tb128fu"), feature = "virt-process", feature = "tablet-smp"))]
static mut INTERRUPTED: [bool; SLOTS] = [false; SLOTS];
static mut CURRENT: Option<Context> = None;
static mut KERNEL: Kernel = Kernel::new();
#[cfg(feature = "tb128fu")]
const SLOTS: usize = tablet::memory::SLOTS;
#[cfg(not(feature = "tb128fu"))]
const SLOTS: usize = 2;
static mut TP: [u64; SLOTS] = [0; SLOTS];
static mut OWNER: usize = 0;
static mut FRAMES: [Frame; SLOTS] = [Frame::EMPTY; SLOTS];

unsafe fn duplicate(parent: u32, slot: usize) -> Result<u32, u32> {
    #[cfg(feature = "tb128fu")]
    tablet::memory::duplicate(parent as usize, slot)?;
    if slot >= SLOTS {
        return Err(11);
    }
    #[cfg(feature = "tb128fu")]
    monitor::forked(parent, slot);
    #[cfg(any(feature = "virt-process", feature = "tablet-smp"))]
    { INTERRUPTED[slot] = false; }
    FRAMES[slot] = FRAMES[parent as usize];
    TP[slot] = TP[parent as usize];
    Ok(slot as u32)
}

fn micros() -> u64 {
    let (ticks, hz): (u64, u64);
    unsafe {
        core::arch::asm!("isb","mrs {}, cntvct_el0","mrs {}, cntfrq_el0",out(reg)ticks,out(reg)hz);
    }
    ticks_to_micros(ticks, hz)
}

fn ticks_to_micros(ticks: u64, hz: u64) -> u64 {
    ticks / hz * 1_000_000 + ticks % hz * 1_000_000 / hz
}

fn private_output(address: usize, len: usize) -> bool {
    let stack = &raw const client_sp as usize;
    [(stack - 0x100000, stack), (0x42200000, 0x42400000)]
        .into_iter()
        .any(|(lo, hi)| address >= lo && address <= hi && len <= hi - address)
}

unsafe fn transfer(op: scheduler::BufferOperation<'_>) -> Result<(), u32> {
    use scheduler::BufferOperation::*;
    match op {
        WriteUser {
            root,
            address,
            bytes,
        } if root == CURRENT.unwrap().root && private_output(address as usize, bytes.len()) => {
            core::ptr::copy_nonoverlapping(bytes.as_ptr(), address as *mut u8, bytes.len());
            Ok(())
        }
        #[cfg(feature = "tb128fu")]
        CountUserPages { root, output } => {
            *output = tablet::memory::user_pages(root as usize);
            Ok(())
        }
        _ => Err(14),
    }
}

// Only the five IPC arguments and status cross the 32-bit scheduler ABI.
unsafe fn select(kernel: &mut Kernel) -> *mut Frame {
    #[cfg(feature = "tb128fu")]
    let returned = &monitor::returned_owners(kernel)[..];
    #[cfg(not(feature = "tb128fu"))]
    let returned = &[];
    let mut selected = kernel.select_for_dispatch(false, returned, |_, _, _| Err(14));
    while selected.is_null() && kernel.has_deadlines() {
        #[cfg(any(not(feature = "tb128fu"), feature = "virt-process"))]
        {
            let deadline = kernel.idle_deadline();
            #[cfg(feature = "irq-test")]
            irq::check_idle(deadline);
            preemption::idle(deadline);
        }
        #[cfg(all(feature = "tb128fu", not(feature = "virt-process")))]
        core::hint::spin_loop();
        kernel.sample_clock(micros());
        selected = kernel.select_for_dispatch(true, returned, |_, _, _| Err(14));
    }
    kernel.release_retired(|_| {});
    let context = *selected.as_ref().unwrap();
    CURRENT = Some(context);
    let frame = &mut FRAMES[context.root as usize];
    let slot = context.root as usize;
    #[cfg(any(not(feature = "tb128fu"), feature = "virt-process", feature = "tablet-smp"))]
    let reply = !core::mem::take(&mut INTERRUPTED[slot]);
    #[cfg(all(feature = "tb128fu", not(any(feature = "virt-process", feature = "tablet-smp"))))]
    let reply = true;
    if reply && slot == 1 {
        use dcpu32_os_abi::process::{SCHEDULING_INFO, SCHED_DEFERRED_CPU};
        // Only a successful scheduler admission may switch staging pages.
        // The saved frame still contains the original client argument.
        let caller = match frame.x[8] as u32 {
            op if dcpu32_arm64::paired::is_receive(op) => context.regs[0],
            SCHEDULING_INFO if frame.x[0] == u64::from(SCHED_DEFERRED_CPU)
                && context.regs[11] == 0 && context.regs[1] == 1 => frame.x[1] as u32,
            _ => 0,
        };
        if caller != 0 {
            OWNER = dcpu32_os_abi::task_slot(caller).unwrap();
        }
    }
    #[cfg(feature = "tb128fu")]
    tablet::memory::activate(if slot == 1 { OWNER } else { slot }, slot == 1);
    // Only the scheduler's committed exec reply replaces the saved PC.
    if slot >= 2 && context.pc == exec::TRAMPOLINE && frame.pc != u64::from(context.pc) {
        #[cfg(feature = "tb128fu")]
        monitor::replaced(slot);
        *frame = Frame {
            pc: context.pc as u64,
            sp: &raw const client_sp as u64,
            ..Frame::EMPTY
        };
        TP[slot] = 0;
    }
    core::arch::asm!("msr tpidr_el0, {}",in(reg) TP[slot]);
    if reply { apply_reply(frame, &context); }
    let dispatch_at = micros();
    kernel.account_dispatch(dispatch_at as u32);
    #[cfg(feature = "irq-test")]
    irq::check_dispatch(kernel, slot, dispatch_at);
    #[cfg(not(feature = "tb128fu"))]
    preemption::dispatch(kernel, frame, dispatch_at);
    // Keep the synchronous boot services and monitor cooperative.
    #[cfg(feature = "virt-process")]
    if slot >= 2 { preemption::dispatch(kernel, frame, dispatch_at); }
    frame
}

// Decode the native-width operation before projecting any arguments into
// the 32-bit ABI. A timer interrupt has no syscall arguments or reply.
fn capture_syscall(context: &mut Context, saved: &Frame, application_group: bool)
    -> dcpu32_arm64::paired::Admission
{
    use dcpu32_arm64::paired::{admit, Admission};
    let admission = admit(context.root, saved.x[8], saved.x[0], saved.x[1], application_group);
    if admission != Admission::Dispatch { return admission; }
    context.pc = saved.pc as u32;
    for i in 0..5 {
        context.regs[i] = saved.x[i] as u32;
    }
    context.regs[11] = saved.x[8] as u32;
    Admission::Dispatch
}

fn deny(frame: &mut Frame, errno: u32) {
    frame.x[8] = u32::MAX as u64;
    frame.x[1] = errno as u64;
}

fn apply_reply(frame: &mut Frame, context: &Context) {
    for i in 0..5 {
        frame.x[i] = context.regs[i] as u64;
    }
    frame.x[8] = context.regs[11] as u64;
}

#[no_mangle]
unsafe extern "C" fn boot(dtb: usize) -> *mut Frame {
    #[cfg(feature = "tb128fu")]
    {
        FRAMES[1].x[19] = tablet::init(dtb) as u64;
    }
    #[cfg(not(feature = "tb128fu"))]
    check_virt(dtb);
    let kernel = &mut *core::ptr::addr_of_mut!(KERNEL);
    FRAMES[0].pc = client as *const () as u64;
    FRAMES[1].pc = server as *const () as u64;
    FRAMES[0].sp = core::ptr::addr_of!(client_sp) as u64;
    FRAMES[1].sp = core::ptr::addr_of!(server_sp) as u64;
    #[cfg(feature = "irq-test")]
    irq::start_scheduler();
    kernel.start(
        &[0, 1].map(|i| [i as u32, FRAMES[i].pc as u32, FRAMES[i].sp as u32]),
        0,
    );
    let mut names = [[0; dcpu32_os_abi::process::NAME_BYTES]; 2];
    names[0][..7].copy_from_slice(b"console");
    names[1][..5].copy_from_slice(b"posix");
    kernel.set_boot_names(&names);
    kernel.sample_clock(micros());
    select(kernel)
}

#[no_mangle]
unsafe extern "C" fn trap(saved: *mut Frame, esr: u64) -> *mut Frame {
    #[cfg(not(feature = "tb128fu"))]
    preemption::enter_kernel(esr == u64::MAX);
    let next = trap_once(saved, esr, false, false);
    #[cfg(feature = "tb128fu")]
    {
        // A fast local SVC returns the live frame with its original deadline.
        // Its PC can match CURRENT again in a loop. Never start a batch here.
        #[cfg(all(feature = "tablet-smp", not(feature = "worker-probe")))]
        if (*next).pstate & 0x80 == 0 { return next; }
        let mut next = next;
        // The scheduler and its mutable borrow are finished before each
        // handoff. A returned exception is handled once, on the boot CPU.
        while let Some(slice) = monitor::resume(CURRENT.unwrap().root as usize, next) {
            core::arch::asm!("msr tpidr_el0, {}", "msr far_el1, {}", "isb",
                             in(reg) slice.tp, in(reg) slice.far);
            let dst = &raw mut FRAMES[CURRENT.unwrap().root as usize];
            dst.write(slice.frame);
            #[cfg(any(feature = "virt-process", feature = "tablet-smp"))]
            if slice.submitted {
                // CPU 0 already executed this CALL exactly once. Only now,
                // after join, may selection change roots or return to EL0.
                TP[CURRENT.unwrap().root as usize] = slice.tp;
                next = select(&mut *(&raw mut KERNEL));
                continue;
            }
            next = trap_once(dst, slice.esr, true, slice.local);
        }
        #[cfg(all(feature = "tablet-smp", not(feature = "worker-probe")))]
        monitor::dispatch_local(CURRENT.unwrap().root as usize, &mut *next);
        return next;
    }
    #[cfg(not(feature = "tb128fu"))]
    next
}

unsafe fn trap_once(frame: *mut Frame, esr: u64, joined: bool, _local: bool) -> *mut Frame {
    #[cfg(feature = "tb128fu")]
    if let Some(next) = monitor::handle(CURRENT.unwrap().root as u32, frame, esr) {
        return next;
    }
    #[cfg(all(feature = "tablet-smp", not(feature = "worker-probe")))]
    let end_local = || {
        if !joined && (*frame).pstate & 0x80 == 0 {
            preemption::enter_kernel(esr == u64::MAX);
            (*frame).pstate |= 0x80;
        }
    };
    let saved = &*frame;
    let kernel = &mut *core::ptr::addr_of_mut!(KERNEL);
    let mut context = CURRENT.unwrap();
    #[cfg(feature = "tb128fu")]
    if esr >> 26 == 0x15 && entry_policy::boot_code(saved.pc) {
        if context.root >= 2 && esr & 0xffff == 10 {
            let (addr, n) = (saved.x[0] as usize, saved.x[1] as usize);
            if n <= dcpu32_os_abi::process::ARGUMENT_BYTES && private_output(addr, n) {
                kernel.record_launch(core::slice::from_raw_parts(addr as *const u8, n));
            }
            return frame;
        }
        if context.root == 1 && esr & 0xffff == 11 {
            kernel.sample_clock(micros());
            kernel.init_realtime(saved.x[0] * 1_000_000);
            return frame;
        }
    }
    let entered = micros();
    let account = |kernel: &mut Kernel, syscall| {
        if joined { kernel.account_joined_trap(syscall); }
        else { kernel.account_trap(entered as u32, syscall); }
    };
    #[cfg(any(not(feature = "tb128fu"), feature = "virt-process", feature = "tablet-smp"))]
    if esr == u64::MAX {
        let slot = context.root as usize;
        #[cfg(feature = "virt-process")]
        {
            assert!(slot >= 2);
            // The remote IRQ stopped its own timer. CPU 0 still owns
            // the local fallback timer armed when it selected this slot.
            preemption::enter_kernel(!joined || _local);
        }
        #[cfg(feature = "worker-probe")]
        assert!(joined && slot >= 2);
        #[cfg(all(feature = "tablet-smp", not(feature = "worker-probe")))]
        if !joined {
            assert!(slot >= 2 && saved.pstate & 0x80 == 0);
            monitor::local_irq(saved.pc);
        }
        context.pc = saved.pc as u32;
        core::arch::asm!("mrs {}, tpidr_el0", out(reg) TP[slot]);
        INTERRUPTED[slot] = true;
        #[cfg(all(feature = "tablet-smp", not(feature = "worker-probe")))]
        end_local();
        account(kernel, false);
        #[cfg(feature = "irq-test")]
        irq::tick(slot, saved, entered, kernel.dispatch_quantum());
        kernel.sample_clock(entered);
        kernel.interrupt_trap(context);
        kernel.account_kernel(entered as u32, micros());
        return select(kernel);
    }
    if context.root >= 2 && (esr >> 26 != 0x15 || esr & 0xffff != 0) {
        let far: u64;
        core::arch::asm!("mrs {}, far_el1", out(reg) far);
        let fault = dcpu32_arm64::user_fault::decode(esr, saved.pc, saved.sp, far);
        context.pc = saved.pc as u32;
        #[cfg(feature = "virt-process")]
        preemption::enter_kernel(false);
        #[cfg(all(feature = "tablet-smp", not(feature = "worker-probe")))]
        end_local();
        account(kernel, false);
        kernel.fault_trap(context, fault, |_, _, _| Err(14));
        kernel.account_kernel(entered as u32, micros());
        return select(kernel);
    }
    if esr >> 26 != 0x15 {
        fault();
    }
    if context.root == 0 && esr & 0xffff == 1 && saved.x[8] == 0 && saved.x[1] == 42 {
        #[cfg(feature = "irq-test")]
        irq::finish_scheduler();
        #[cfg(not(feature = "tb128fu"))]
        {
            preemption::stop();
            finish(true);
        }
        #[cfg(feature = "tb128fu")]
        {
            tablet::ipc_ok();
            return frame;
        }
    }
    if esr & 0xffff != 0 {
        fault();
    }
    use dcpu32_arm64::paired::Admission;
    match capture_syscall(&mut context, saved, kernel.in_application_group()) {
        Admission::Dispatch => (),
        Admission::InvalidBootCall => fault(),
        Admission::Deny(errno) => {
            let f = &mut *frame;
            deny(f, errno);
            return f;
        }
    }
    core::arch::asm!("mrs {}, tpidr_el0",out(reg) TP[context.root as usize]);
    // Fast SVCs returning directly to the same task retain its quantum.
    #[cfg(feature = "virt-process")]
    if context.root >= 2 { preemption::enter_kernel(false); }
    #[cfg(all(feature = "tablet-smp", not(feature = "worker-probe")))]
    end_local();
    account(kernel, true);
    submit_syscall(kernel, context, entered);
    select(kernel)
}

unsafe fn submit_syscall(kernel: &mut Kernel, context: Context, entered: u64) {
    kernel.sample_clock(entered);
    kernel.syscall_trap(
        context,
        |parent, slot| duplicate(parent, slot),
        |req| exec::prepare(OWNER, req),
        |op| transfer(op),
        |_| fault(),
    );
    kernel.account_kernel(entered as u32, micros());
}

#[panic_handler]
fn panic(_info: &core::panic::PanicInfo) -> ! {
    #[cfg(feature = "tb128fu")]
    tablet::fault(tablet::Failure::Panic(_info.location()));
    #[cfg(not(feature = "tb128fu"))]
    fault()
}

#[track_caller]
fn fault() -> ! {
    #[cfg(feature = "tb128fu")]
    tablet::fault(tablet::Failure::Check(core::panic::Location::caller()));
    #[cfg(not(feature = "tb128fu"))]
    finish(false)
}

#[no_mangle]
extern "C" fn vector_fault(_slot: u64, _intid: u64) -> ! {
    #[cfg(feature = "tb128fu")]
    tablet::fault(tablet::Failure::Vector(_slot as u8, _intid));
    #[cfg(not(feature = "tb128fu"))]
    finish(false)
}

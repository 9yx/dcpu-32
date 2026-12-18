//! Single-core ARM64 integration of the kernel scheduler and synchronous IPC.
#![no_std]
#![no_main]

#[allow(dead_code, unused_imports)]
mod scheduler;

#[cfg(not(feature = "tb128fu"))]
use core::arch::asm;
use core::arch::global_asm;
#[cfg(feature = "tb128fu")]
#[path = "../../arch/arm64/monitor.rs"]
mod monitor;
#[cfg(feature = "tb128fu")]
#[path = "../../arch/arm64/tb128fu.rs"]
mod tablet;

use scheduler::{Context, Kernel};

global_asm!(include_str!("../../arch/arm64/entry.S"));
const _: &str = include_str!("../../arch/arm64/virt.ld");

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
}
const _: () = assert!(size_of::<Frame>() == 272);

static mut CURRENT: Option<Context> = None;
static mut KERNEL: Kernel = Kernel::new();
#[cfg(feature = "tb128fu")]
const SLOTS: usize = tablet::memory::SLOTS;
#[cfg(not(feature = "tb128fu"))]
const SLOTS: usize = 2;
static mut TP: [u64; SLOTS] = [0; SLOTS];
static mut OWNER: usize = 0;
static mut FRAMES: [Frame; SLOTS] = [Frame {
    x: [0; 31],
    sp: 0,
    pc: 0,
    pstate: 0x3c0,
}; SLOTS];

unsafe fn duplicate(parent: u32, slot: usize) -> Result<u32, u32> {
    #[cfg(feature = "tb128fu")]
    tablet::memory::duplicate(parent as usize, slot)?;
    if slot >= SLOTS {
        return Err(11);
    }
    FRAMES[slot] = FRAMES[parent as usize];
    TP[slot] = TP[parent as usize];
    Ok(slot as u32)
}

fn micros() -> u64 {
    let (ticks, hz): (u64, u64);
    unsafe {
        core::arch::asm!("isb","mrs {}, cntvct_el0","mrs {}, cntfrq_el0",out(reg)ticks,out(reg)hz);
    }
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
unsafe fn select(kernel: &mut Kernel) -> *const Frame {
    let mut selected = kernel.selected(|_, _, _| Err(14));
    while selected.is_null() && kernel.has_deadlines() {
        core::hint::spin_loop();
        kernel.sample_clock(micros());
        selected = kernel.select_after_idle(|_, _, _| Err(14));
    }
    kernel.release_retired(|_| {});
    let context = *selected.as_ref().unwrap();
    CURRENT = Some(context);
    let frame = &mut FRAMES[context.root as usize];
    let slot = context.root as usize;
    if slot == 1 && matches!(frame.x[8], 2 | 9) && context.regs[0] != 0 {
        OWNER = dcpu32_os_abi::task_slot(context.regs[0]).unwrap();
    }
    #[cfg(feature = "tb128fu")]
    tablet::memory::activate(if slot == 1 { OWNER } else { slot });
    // Only the scheduler's committed exec reply replaces the saved PC.
    if slot >= 2 && context.pc == 0x4050000c && frame.pc != u64::from(context.pc) {
        *frame = Frame {
            x: [0; 31],
            pc: context.pc as u64,
            sp: &raw const client_sp as u64,
            pstate: 0x3c0,
        };
        TP[slot] = 0;
    }
    core::arch::asm!("msr tpidr_el0, {}",in(reg) TP[slot]);
    for i in 0..5 {
        frame.x[i] = context.regs[i] as u64;
    }
    frame.x[8] = context.regs[11] as u64;
    kernel.account_dispatch(micros() as u32);
    frame
}

#[no_mangle]
unsafe extern "C" fn boot(dtb: usize) -> *const Frame {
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
unsafe extern "C" fn trap(saved: &Frame, esr: u64) -> *const Frame {
    #[cfg(feature = "tb128fu")]
    if let Some(frame) = monitor::handle(CURRENT.unwrap().root as u32, saved, esr) {
        return frame;
    }
    let kernel = &mut *core::ptr::addr_of_mut!(KERNEL);
    let mut context = CURRENT.unwrap();
    #[cfg(feature = "tb128fu")]
    if esr >> 26 == 0x15 && (0x40500000..0x40800000).contains(&saved.pc) {
        if context.root >= 2 && esr & 0xffff == 10 {
            let (addr, n) = (saved.x[0] as usize, saved.x[1] as usize);
            if n <= dcpu32_os_abi::process::ARGUMENT_BYTES && private_output(addr, n) {
                kernel.record_launch(core::slice::from_raw_parts(addr as *const u8, n));
            }
            FRAMES[context.root as usize] = *saved;
            return &raw const FRAMES[context.root as usize];
        }
        if context.root == 1 && esr & 0xffff == 11 {
            kernel.sample_clock(micros());
            kernel.init_realtime(saved.x[0] * 1_000_000);
            FRAMES[1] = *saved;
            return &raw const FRAMES[1];
        }
    }
    let entered = micros();
    if context.root >= 2 && (esr >> 26 != 0x15 || esr & 0xffff != 0) {
        use scheduler::{FaultKind, UserFault};
        let kind = match esr >> 26 {
            0x20 | 0x24 if esr & 0x3c == 0xc => FaultKind::Protection,
            0x20 | 0x24 => FaultKind::Unmapped,
            0x21 | 0x26 => FaultKind::Misaligned,
            _ => FaultKind::Illegal,
        };
        let far: u64;
        core::arch::asm!("mrs {}, far_el1",out(reg)far);
        let address = if matches!(esr >> 26, 0x20 | 0x24) {
            far
        } else {
            saved.pc
        };
        context.pc = saved.pc as u32;
        kernel.account_trap(entered as u32, false);
        kernel.fault_trap(
            context,
            UserFault {
                kind,
                address: address as u32,
            },
            |_, _, _| Err(14),
        );
        kernel.account_kernel(entered as u32, micros());
        return select(kernel);
    }
    if esr >> 26 != 0x15 {
        fault();
    }
    match (context.root, esr & 0xffff, saved.x[8]) {
        (0, 1, 0) if saved.x[1] == 42 => {
            #[cfg(not(feature = "tb128fu"))]
            finish(true);
            #[cfg(feature = "tb128fu")]
            {
                tablet::ipc_ok();
                FRAMES[0] = *saved;
                return &raw const FRAMES[0];
            }
        }
        (1, 0, 2 | 3 | 5 | 7 | 8 | 9)
        | (0, 0, 1 | 6)
        | (2.., 0, 0 | 1 | 6 | 14 | 16 | 19..=22 | 34 | 49 | 59 | 64..=68 | 70) => (),
        // Applications can start their own job, never move a trusted task.
        (2.., 0, 15) if saved.x[0] == 0 && saved.x[1] == 0 => (),
        (2.., 0, 26 | 106) if saved.x[0] == 0 && kernel.in_application_group() => (),
        (2.., 0, 26) if saved.x[1] == 0 || (saved.x[0] as i32) > 2 => (),
        (2.., 0, _) => {
            // Unsupported system calls and signals aimed at the console
            // must not halt either trusted boot task.
            let f = &mut FRAMES[context.root as usize];
            *f = *saved;
            f.x[8] = u32::MAX as u64;
            f.x[1] = if matches!(saved.x[8], 15 | 26 | 106) { 1 } else { 38 };
            return f;
        }
        _ => fault(),
    }
    core::arch::asm!("mrs {}, tpidr_el0",out(reg) TP[context.root as usize]);
    FRAMES[context.root as usize] = *saved;
    context.pc = saved.pc as u32;
    for i in 0..5 {
        context.regs[i] = saved.x[i] as u32;
    }
    context.regs[11] = saved.x[8] as u32;
    kernel.account_trap(entered as u32, true);
    kernel.sample_clock(entered);
    kernel.syscall_trap(
        context,
        |parent, slot| duplicate(parent, slot),
        |req| {
            if OWNER < 2
                || req.image != 0x44c00000
                || req.image_len > 0x200000
                || req.args != 0x44e00000
                || !(4..=dcpu32_os_abi::EXEC_ARG_MAX as u32).contains(&req.args_len)
            {
                return Err(22);
            }
            let bytes =
                core::slice::from_raw_parts((req.args + 4) as *const u8, req.args_len as usize - 4);
            // The POSIX block also contains envp. Only publish argv in ps.
            let count = (req.args as *const u16).read_unaligned() as usize;
            let mut end = 0;
            for _ in 0..count {
                end += bytes[end..].iter().position(|&b| b == 0).ok_or(22u32)? + 1;
            }
            let bytes = &bytes[..end];
            let name = bytes.split(|&b| b == 0).next().unwrap_or_default();
            let mut command = [0; dcpu32_os_abi::process::NAME_BYTES];
            let n = name.len().min(command.len() - 1);
            command[..n].copy_from_slice(&name[..n]);
            Ok(scheduler::ExecImage {
                root: OWNER as u32,
                pc: 0x4050000c,
                sp: &raw const client_sp as u32,
                start_block: req.image_len,
                command,
                arguments: scheduler::LaunchArguments::capture(bytes),
            })
        },
        |op| transfer(op),
        |_| fault(),
    );
    kernel.account_kernel(entered as u32, micros());
    select(kernel)
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    fault()
}

#[no_mangle]
extern "C" fn fault() -> ! {
    #[cfg(feature = "tb128fu")]
    tablet::fault();
    #[cfg(not(feature = "tb128fu"))]
    finish(false)
}

#[cfg(not(feature = "tb128fu"))]
unsafe fn check_virt(dtb: usize) {
    if !(0x4000_0000..=0x47ff_ffd8).contains(&dtb) || dtb % 8 != 0 {
        fault();
    }
    let header = dtb as *const u32;
    let size = u32::from_be(header.add(1).read()) as usize;
    if u32::from_be(header.read()) != 0xd00d_feed || !(40..=0x4800_0000 - dtb).contains(&size) {
        fault();
    }
}

#[cfg(not(feature = "tb128fu"))]
fn finish(ok: bool) -> ! {
    let message = if ok {
        "ARM64 EL0 IPC 41 -> 42 OK\n"
    } else {
        "ARM64 fault\n"
    };
    for byte in message.bytes() {
        unsafe { core::ptr::write_volatile(0x0900_0000 as *mut u32, u32::from(byte)) };
    }
    // AArch64 semihosting SYS_EXIT, ADP_Stopped_ApplicationExit.
    let args = [0x20026_u64, u64::from(!ok)];
    unsafe { asm!("hlt #0xf000", in("x0") 0x18_u64, in("x1") &args, options(noreturn)) }
}

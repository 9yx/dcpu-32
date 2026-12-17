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
static mut FRAMES: [Frame; 2] = [Frame {
    x: [0; 31],
    sp: 0,
    pc: 0,
    pstate: 0x3c0,
}; 2];

// The two trusted tasks share a flat mapping. Context.root is a task tag here.
// Only the five IPC arguments and status cross the 32-bit scheduler ABI.
unsafe fn select(kernel: &mut Kernel) -> *const Frame {
    let context = kernel.selected(|_, _, _| fault()).as_ref().unwrap();
    CURRENT = Some(*context);
    let frame = &mut FRAMES[context.root as usize];
    for i in 0..5 {
        frame.x[i] = context.regs[i] as u64;
    }
    frame.x[8] = context.regs[11] as u64;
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
    select(kernel)
}

#[no_mangle]
unsafe extern "C" fn trap(saved: &Frame, esr: u64) -> *const Frame {
    #[cfg(feature = "tb128fu")]
    if let Some(frame) = monitor::handle(CURRENT.unwrap().root as u32, saved, esr) {
        return frame;
    }
    if esr >> 26 != 0x15 {
        fault();
    }
    let kernel = &mut *core::ptr::addr_of_mut!(KERNEL);
    let mut context = CURRENT.unwrap();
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
        (0, 0, 1) | (1, 0, 2 | 3) => (),
        _ => fault(),
    }
    FRAMES[context.root as usize] = *saved;
    context.pc = saved.pc as u32;
    for i in 0..5 {
        context.regs[i] = saved.x[i] as u32;
    }
    context.regs[11] = saved.x[8] as u32;
    kernel.syscall_trap(
        context,
        |_, _| fault(),
        |_| fault(),
        |_| fault(),
        |_| fault(),
    );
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

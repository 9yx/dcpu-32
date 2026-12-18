//! DCPU-32 supervisor entry points. Assembly owns the trap stack and ERET.
#![cfg_attr(not(test), no_std)]
#![cfg_attr(not(test), no_main)]

mod interrupts;
mod memory;
use dcpu32_microkernel::scheduler;

use core::ptr;
use dcpu32_os_abi::process::{CommandName, BOOT_NAMES};
use dcpu32_os_abi::{
    network_slot, BootTask, ARCHIVE_SLOT, BOOT_ARCHIVE, BOOT_CLIENT_START, BOOT_FREE_RAM, BOOT_GRAPHICS, BOOT_NETWORK, BOOT_SERVICES,
    BOOT_TASKS, BOOT_TASK_COUNT, GRAPHICS_SLOT, MAX_BOOT_TASKS, SERVER_SLOT,
};
use memory::ForkMemory;
use scheduler::{Context, Kernel};

// Single CPU. Boot and trap glue enter K with interrupts disabled. No reference
// to this object survives a return to user mode.
static mut KERNEL: Kernel = Kernel::new();
static mut FORK_MEMORY: ForkMemory = ForkMemory::new();
const BOARD_RAM_BYTES: *const u32 = 0xffff_0004 as *const u32;

#[no_mangle]
pub unsafe extern "C" fn kernel_boot() -> *mut Context {
    let count = unsafe { ptr::read_volatile(BOOT_TASK_COUNT as *const u32) } as usize;
    if !(SERVER_SLOT + 1..=MAX_BOOT_TASKS).contains(&count) {
        return ptr::null_mut();
    }
    let entries = unsafe { ptr::read_volatile(BOOT_TASKS as *const [BootTask; MAX_BOOT_TASKS]) };
    let services = unsafe { ptr::read_volatile(BOOT_SERVICES as *const u32) };
    if services & !(BOOT_ARCHIVE | BOOT_GRAPHICS | BOOT_NETWORK) != 0
        || network_slot(services).is_some_and(|slot| count <= slot)
        || (services & BOOT_ARCHIVE != 0 && count <= ARCHIVE_SLOT)
        || (services & BOOT_GRAPHICS != 0 && (services & BOOT_ARCHIVE == 0 || count <= GRAPHICS_SLOT))
    {
        return ptr::null_mut();
    }
    let first_free = unsafe { ptr::read_volatile(BOOT_FREE_RAM as *const u32) };
    let ram_bytes = unsafe { BOARD_RAM_BYTES.read_volatile() };
    let memory = unsafe { &mut *ptr::addr_of_mut!(FORK_MEMORY) };
    memory.configure(first_free, ram_bytes);
    for (index, &(mmio, _, _)) in dcpu32_os_abi::vm::VIRTIO_WINDOWS.iter().enumerate() {
        if unsafe { (mmio as *const u32).read_volatile() } == 0x7472_6976
            && memory.reserve_dma(index).is_err()
        {
            return ptr::null_mut();
        }
    }
    let kernel = unsafe { &mut *ptr::addr_of_mut!(KERNEL) };
    kernel.start(&entries[..count], services);
    let client_start = unsafe { ptr::read_volatile(BOOT_CLIENT_START as *const u32) };
    let argv = unsafe { ptr::read_volatile(dcpu32_os_abi::BOOT_CLIENT_ARGV as *const [u32; 2]) };
    let env_bytes = unsafe { ptr::read_volatile(dcpu32_os_abi::BOOT_CLIENT_ENV_BYTES as *const u32) };
    kernel.set_boot_client_start(client_start, argv, env_bytes);
    let names = unsafe { ptr::read_volatile(BOOT_NAMES as *const [CommandName; MAX_BOOT_TASKS]) };
    kernel.set_boot_names(&names[..count]);
    let images = unsafe { ptr::read_volatile(dcpu32_os_abi::BOOT_IMAGE_BOUNDS as *const [dcpu32_os_abi::process::ImageBounds; MAX_BOOT_TASKS]) };
    let hashes = unsafe { ptr::read_volatile(dcpu32_os_abi::BOOT_IMAGE_HASHES as *const [[u32; 2]; MAX_BOOT_TASKS]) };
    kernel.set_boot_images(&images[..count], &hashes[..count]);
    kernel.init_realtime(interrupts::realtime_epoch());
    let selected = kernel.selected(|root, address, bytes| memory.write_user(root, address, bytes));
    kernel.account_dispatch(interrupts::now_low());
    selected
}

/// `saved` points to a complete snapshot on the private supervisor stack.
#[no_mangle]
pub unsafe extern "C" fn kernel_trap(saved: *const Context, cause: u32, bad_address: u32) -> *mut Context {
    let entered = interrupts::now_low();
    let kernel = unsafe { &mut *ptr::addr_of_mut!(KERNEL) };
    let syscall = cause == interrupts::SYSCALL;
    let quantum = kernel.dispatch_quantum();
    kernel.account_trap(entered, syscall);
    let frame = unsafe { ptr::read(saved) };
    let changes_timer = syscall && frame.changes_timer();
    let waiting = (kernel.waiting_for_uart(), kernel.waiting_for_keyboard());
    let memory = ptr::addr_of_mut!(FORK_MEMORY);
    if kernel.timing_enabled() {
        kernel.timing_enter(interrupts::now(), syscall, &frame, |op| unsafe { (&mut *memory).copy_ipc(op) });
    }
    let timer_irq = cause == interrupts::EXTERNAL_IRQ && interrupts::service(kernel, |kernel| {
        kernel.profile_interrupt(&frame, entered, |op| unsafe { (&mut *memory).copy_ipc(op) });
    });
    if !timer_irq && (kernel.has_deadlines() || kernel.sample_group_clock() || (syscall && frame.clock_call())) {
        kernel.sample_clock(interrupts::now());
    }
    unsafe {(&mut *memory).set_charge_group(kernel.billing_group())};
    // Memory operations are synchronous. Neither borrow escapes the trap.
    let write_user = move |root, address, bytes: &[u8]| unsafe { (&mut *memory).write_user(root, address, bytes) };
    match cause {
        interrupts::SYSCALL => kernel.syscall_trap(
            frame,
            |parent, _slot| unsafe { (&mut *memory).clone_process(parent) },
            |request| unsafe { (&mut *memory).prepare_exec(request) },
            |request| unsafe { (&mut *memory).copy_ipc(request) },
            |request| unsafe { (&mut *memory).virtual_memory(request) },
        ),
        interrupts::EXTERNAL_IRQ => kernel.interrupt_trap(frame),
        interrupts::PAGE_WRITE if unsafe { (&mut *memory).retry_mapped_write(frame.root, bad_address) } => {
            kernel.account_minor_fault();
            kernel.interrupt_trap(frame);
        }
        _ => {
            let fault = interrupts::user_fault(cause, bad_address, frame.pc, |address| unsafe {
                (&*memory).user_page(frame.root, address)
            });
            kernel.fault_trap(frame, fault, write_user);
        }
    }
    // Apply limits to the process billed for the trap before choosing what
    // to resume, including a process that just entered a blocking syscall.
    let finished = if kernel.has_sporadic_syscall_charge() {
        interrupts::now()
    } else {
        u64::from(interrupts::now_low())
    };
    kernel.account_kernel(entered, finished);
    let selected = kernel.selected(write_user);
    let selected = finish_memory_events(kernel, unsafe { &mut *memory }, selected);
    if timer_irq || kernel.dispatch_quantum() != quantum || kernel.has_sporadic() || (changes_timer && kernel.has_deadlines()) {
        interrupts::arm(kernel.timer_delay());
    }
    let devices = (kernel.waiting_for_uart(), kernel.waiting_for_keyboard());
    if waiting != devices {
        interrupts::device_mask(devices.0, devices.1);
    }
    if kernel.timing_enabled() {
        kernel.timing_dispatch(interrupts::now(), !selected.is_null(), |op| unsafe { (&mut *memory).copy_ipc(op) });
    }
    kernel.account_dispatch(interrupts::now_low());
    selected
}

#[no_mangle]
pub extern "C" fn kernel_can_wait() -> u32 {
    let kernel = unsafe { &*ptr::addr_of!(KERNEL) };
    u32::from(kernel.can_wait())
}

/// Called after WFI with IE clear. There is no user frame to save.
#[no_mangle]
pub extern "C" fn kernel_wake() -> *mut Context {
    let kernel = unsafe { &mut *ptr::addr_of_mut!(KERNEL) };
    let waiting = (kernel.waiting_for_uart(), kernel.waiting_for_keyboard());
    let quantum = kernel.dispatch_quantum();
    let timer_irq = interrupts::service(kernel, |_| {});
    if !timer_irq && kernel.has_deadlines() {
        kernel.sample_clock(interrupts::now());
    }
    let memory = ptr::addr_of_mut!(FORK_MEMORY);
    let selected = kernel.select_after_idle(|root, address, bytes| unsafe { (&mut *memory).write_user(root, address, bytes) });
    let selected = finish_memory_events(kernel, unsafe { &mut *memory }, selected);
    if timer_irq || kernel.dispatch_quantum() != quantum || kernel.has_sporadic() {
        interrupts::arm(kernel.timer_delay());
    }
    let devices = (kernel.waiting_for_uart(), kernel.waiting_for_keyboard());
    if waiting != devices {
        interrupts::device_mask(devices.0, devices.1);
    }
    if kernel.timing_enabled() {
        kernel.timing_dispatch(interrupts::now(), !selected.is_null(), |op| unsafe { (&mut *memory).copy_ipc(op) });
    }
    kernel.account_dispatch(interrupts::now_low());
    selected
}

fn finish_memory_events(
    kernel: &mut Kernel, memory: &mut ForkMemory, mut selected: *mut Context,
) -> *mut Context {
    loop {
        kernel.release_retired(|root| memory.release_address_space(root));
        let leases = core::array::from_fn(|bank| memory.take_released_mappings(bank));
        let dirty = memory.take_mapped_write_notice();
        kernel.notify_mapping_events(leases, dirty);
        if !selected.is_null() || (leases.iter().all(|&mask| mask == 0) && !dirty) {
            return selected;
        }
        selected = kernel.select_after_idle(|root, address, bytes| memory.write_user(root, address, bytes));
    }
}

#[cfg(not(test))]
#[panic_handler]
fn panic(_: &core::panic::PanicInfo<'_>) -> ! {
    unsafe extern "C" {
        fn abort() -> !;
    }
    unsafe { abort() }
}

#![no_std]

//! Launch and IPC constants shared by the image builder, kernel and userspace.

pub const MAX_TASKS: usize = 8;
pub const SERVER_SLOT: usize = 1;
pub const SERVER_PID: u32 = SERVER_SLOT as u32 + 1;

pub const BOOT_TASKS: u32 = 0x1000;
/// The words are PTBR, initial EPC and initial USP in that order.
pub type BootTask = [u32; 3];
pub const BOOT_TASK_COUNT: u32 = BOOT_TASKS + (MAX_TASKS * core::mem::size_of::<BootTask>()) as u32;

/// Boot process IDs are one-based and reserved for the life of the image.
pub fn task_slot(pid: u32) -> Option<usize> {
    let slot = pid.checked_sub(1)? as usize;
    (slot < MAX_TASKS).then_some(slot)
}

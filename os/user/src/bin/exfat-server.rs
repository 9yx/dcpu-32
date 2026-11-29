#![no_std]
#![no_main]

use dcpu32_os_abi::{BOOT_ARCHIVE_CONFIG, BOOT_MOUNT_PATH_BYTES};
use dcpu32_user::{
    exfat::{Filesystem, RepairCursor, UpcaseTable},
    ninep::{BootTrees, ExfatExport, ExfatNodes, PlacedTree},
    time::{clock_gettime, CLOCK_REALTIME},
    TMPFS_BYTES,
};

#[path = "platform/disk.rs"]
mod disk;
#[path = "platform/ninep.rs"]
mod ninep;

dcpu32_user::entry!(run);

static mut TMPFS: [u8; TMPFS_BYTES] = [0; TMPFS_BYTES];
static mut UPCASE: UpcaseTable = [0; 65536];
static mut NODES: ExfatNodes = ExfatNodes::new();
static mut TEXFAT_OWNERS: [u8; 128 * 1024] = [0; 128 * 1024];
static mut TEXFAT_STACK: [RepairCursor; 512] = [RepairCursor::new(); 512];

fn run() -> i32 {
    let disk = disk::PioDisk;
    let upcase = unsafe { &mut *core::ptr::addr_of_mut!(UPCASE) };
    let filesystem = match Filesystem::mount_disk(disk, upcase) {
        Ok(filesystem) => filesystem
            .with_clock(|| clock_gettime(CLOCK_REALTIME))
            .with_texfat_workspace(
                unsafe { &mut *core::ptr::addr_of_mut!(TEXFAT_OWNERS) },
                unsafe { &mut *core::ptr::addr_of_mut!(TEXFAT_STACK) },
            ),
        Err(error) => return error as i32,
    };
    let temporary = unsafe { &mut *core::ptr::addr_of_mut!(TMPFS) };
    let nodes = unsafe { &mut *core::ptr::addr_of_mut!(NODES) };
    let config = unsafe { &*(BOOT_ARCHIVE_CONFIG as *const [u8; BOOT_MOUNT_PATH_BYTES]) };
    let end = config
        .iter()
        .position(|&byte| byte == 0)
        .unwrap_or(config.len());
    let storage = match PlacedTree::new(ExfatExport::new(filesystem, nodes), &config[..end]) {
        Ok(storage) => storage,
        Err(error) => return error as i32,
    };
    let trees =
        BootTrees::with_root(storage, temporary).with_clock(|| clock_gettime(CLOCK_REALTIME));
    ninep::serve_mounts(
        trees,
        BootTrees::<ExfatExport<'_, disk::PioDisk>>::FID_CAPACITY,
    )
}

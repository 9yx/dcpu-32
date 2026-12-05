#![no_std]
#![no_main]

use dcpu32_os_abi::{BOOT_ARCHIVE_CONFIG, BOOT_MOUNT_PATH_BYTES};
use dcpu32_user::{
    exfat::{Filesystem, RepairCursor, UpcaseTable},
    ninep::{BootTrees, ExfatExport, ExfatNodes, PlacedTree},
    process::{self, ProcessStatus, MAX_TASKS},
    time::{clock_gettime, CLOCK_REALTIME},
    SharedRam, SharedTmpRam,
};

#[path = "platform/host_share.rs"]
mod host_share;
#[path = "platform/disk.rs"]
mod disk;
#[path = "platform/ninep.rs"]
mod ninep;

dcpu32_user::entry!(run);

static mut UPCASE: UpcaseTable = [0; 65536];
static mut NODES: ExfatNodes = ExfatNodes::new();
static mut TEXFAT_OWNERS: [u8; 128 * 1024] = [0; 128 * 1024];
static mut TEXFAT_STACK: [RepairCursor; 512] = [RepairCursor::new(); 512];
static mut MAP_FILES: [dcpu32_user::ninep::ProcMapFile; dcpu32_os_abi::vm::FILE_MAPPING_SLOTS] = [dcpu32_user::ninep::ProcMapFile::EMPTY; dcpu32_os_abi::vm::FILE_MAPPING_SLOTS];
static mut PROCESS_ROWS: [ProcessStatus; MAX_TASKS] = [ProcessStatus::EMPTY; MAX_TASKS];

fn run() -> i32 {
    let disk = disk::Disk::new();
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
    let nodes = unsafe { &mut *core::ptr::addr_of_mut!(NODES) };
    let config = unsafe { &*(BOOT_ARCHIVE_CONFIG as *const [u8; BOOT_MOUNT_PATH_BYTES]) };
    let end = config
        .iter()
        .position(|&byte| byte == 0)
        .unwrap_or(config.len());
    let export = ExfatExport::new(filesystem, nodes).with_shared_mappings(SharedRam::allocate);
    let storage = match PlacedTree::new(export, &config[..end]) {
        Ok(storage) => storage,
        Err(error) => return error as i32,
    };
    // This single-threaded service lends the rows to its sole session for life.
    let rows = unsafe { &mut *core::ptr::addr_of_mut!(PROCESS_ROWS) };
    let trees = BootTrees::with_root(storage, &mut [])
        .with_clock(|| clock_gettime(CLOCK_REALTIME))
        .with_cgroups(process::cgroup_control)
        .with_process_snapshot(process::procfs_snapshot, rows, end == b"/".len(), process::proc_accounting, process::proc_map, process::proc_cmdline, process::proc_map_file, process::proc_pid_namespace, process::proc_viewer, process::memory_pages)
        .with_file_maps(unsafe { &mut *core::ptr::addr_of_mut!(MAP_FILES) }, process::proc_mapping);
    let trees = match host_share::connect() {
        Ok(host) => trees.with_host(host),
        Err(error) => return error as i32,
    };
    let trees = match SharedTmpRam::allocate().and_then(|ram| trees.with_shared_tmpfs(ram)) {
        Ok(trees) => trees,
        Err(error) => return error as i32,
    };
    ninep::serve_mounts(
        trees,
        BootTrees::<ExfatExport<'_, disk::Disk>>::FID_CAPACITY,
    )
}

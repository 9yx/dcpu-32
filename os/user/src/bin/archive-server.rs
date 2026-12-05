#![no_std]
#![no_main]

use dcpu32_user::{
    ninep::BootExports,
    process::{self, ProcessStatus, MAX_TASKS},
    time::{clock_gettime, CLOCK_REALTIME},
    SharedTmpRam,
};

#[path = "platform/host_share.rs"]
mod host_share;
#[path = "platform/disk.rs"]
mod disk;
#[path = "platform/ninep.rs"]
mod ninep;

dcpu32_user::entry!(run);

static mut MAP_FILES: [dcpu32_user::ninep::ProcMapFile; dcpu32_os_abi::vm::FILE_MAPPING_SLOTS] = [dcpu32_user::ninep::ProcMapFile::EMPTY; dcpu32_os_abi::vm::FILE_MAPPING_SLOTS];
static mut PROCESS_ROWS: [ProcessStatus; MAX_TASKS] = [ProcessStatus::EMPTY; MAX_TASKS];

fn run() -> i32 {
    // This single-threaded service lends the rows to its sole session for life.
    let rows = unsafe { &mut *core::ptr::addr_of_mut!(PROCESS_ROWS) };
    let exports = BootExports::new(disk::Disk::new(), &mut [])
        .with_clock(|| clock_gettime(CLOCK_REALTIME))
        .with_cgroups(process::cgroup_control)
        .with_process_snapshot(process::procfs_snapshot, rows, false, process::proc_accounting, process::proc_map, process::proc_cmdline, process::proc_map_file, process::proc_pid_namespace, process::proc_viewer, process::memory_pages)
        .with_file_maps(unsafe { &mut *core::ptr::addr_of_mut!(MAP_FILES) }, process::proc_mapping);
    let exports = match host_share::connect() {
        Ok(host) => exports.with_host(host),
        Err(error) => return error as i32,
    };
    let exports = match SharedTmpRam::allocate().and_then(|ram| exports.with_shared_tmpfs(ram)) {
        Ok(exports) => exports,
        Err(error) => return error as i32,
    };
    ninep::serve_mounts(exports, BootExports::<disk::Disk>::FID_CAPACITY)
}

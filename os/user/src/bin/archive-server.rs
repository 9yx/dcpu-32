#![no_std]
#![no_main]

use dcpu32_user::ninep::ArchiveExport;

#[path = "platform/disk.rs"]
mod disk;
#[path = "platform/ninep.rs"]
mod ninep;

dcpu32_user::entry!(run);

fn run() -> i32 {
    ninep::serve(ArchiveExport::new(disk::PioDisk, 0, 0, &[]))
}

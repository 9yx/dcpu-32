#![no_std]
#![no_main]

use dcpu32_os_abi::IO_BUFFER_MAX;
use dcpu32_user::{
    copy_from_caller, copy_to_caller,
    ninep::{ArchiveExport, Session},
    receive, reply,
};

#[path = "platform/disk.rs"]
mod disk;

dcpu32_user::entry!(run);

const EIO: u32 = 5;

fn run() -> i32 {
    let mut session = Session::new(
        ArchiveExport::new(disk::PioDisk, 0, 0, &[]),
        IO_BUFFER_MAX as u32,
    );
    let mut input = [0; IO_BUFFER_MAX];
    let mut output = [0; IO_BUFFER_MAX];
    while let Some((caller, [request, _, _, capacity])) = receive() {
        let result = copy_from_caller(caller, &mut input[..request as usize])
            .and_then(|()| {
                session
                    .handle(&input[..request as usize], &mut output)
                    .map_err(|_| EIO)
            })
            .and_then(|size| {
                if size > capacity as usize {
                    return Err(EIO);
                }
                copy_to_caller(caller, &output[..size]).map(|()| size as u32)
            });
        let words = match result {
            Ok(size) => [0, size, 0, 0],
            Err(errno) => [errno, 0, 0, 0],
        };
        if !reply(caller, words) {
            return 1;
        }
    }
    0
}

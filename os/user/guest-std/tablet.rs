//! QEMU only. Reuse the tablet server and record its terminal output in the
//! otherwise idle USB page, which the host checks in shared guest RAM.
use dcpu32_user::{
    console_requests as request,
    ninep::{ArchiveMount, TerminalConnection},
};
use request::ipc;

#[allow(dead_code)]
#[path = "../arm64/storage/files.rs"]
mod files;

core::arch::global_asm!(
    ".section .entry,\"ax\"",
    ".global user_entry",
    "user_entry:",
    "b std_client",
    "b std_server",
    "b .",
);

// Keep the console linker layout without embedding a USB pairing secret.
// This QEMU fixture has no monitor or package loader.
#[used]
#[link_section = ".service_key"]
static RESERVED: [u8; 32] = [0; 32];

#[link_section = ".dma"]
static mut OUTPUT: [u8; 4096] = [0; 4096];

#[no_mangle]
extern "C" fn std_client() -> ! {
    super::main();
    loop {
        core::hint::spin_loop();
    }
}

fn write(data: &[u8]) {
    dcpu32_user::write(1, data).unwrap();
}

#[no_mangle]
extern "C" fn std_server() -> ! {
    static mut TERMINAL: TerminalConnection = TerminalConnection::new();
    static mut FRAME: [u8; 512] = [0; 512];
    static mut MOUNT: ArchiveMount =
        ArchiveMount::devices(unsafe { &mut *(&raw mut FRAME) }, files::devices)
            .with_terminal(unsafe { &mut *(&raw mut TERMINAL) });
    let server = unsafe { &mut *(&raw mut files::SERVER) };
    server
        .mount_devices_from(unsafe { &mut *(&raw mut MOUNT) }, 2)
        .unwrap();
    let mut at = 0;
    loop {
        let (pid, process, msg) = request::receive();
        assert_eq!((pid, process), (1, 1));
        let reply = server
            .request_for_process(
                pid,
                process,
                msg,
                |byte| {
                    if at < 4096 {
                        unsafe { (&raw mut OUTPUT).cast::<u8>().add(at).write_volatile(byte) };
                        at += 1;
                    }
                },
                |_| Ok(None),
            )
            .unwrap();
        ipc(3, pid, reply);
    }
}

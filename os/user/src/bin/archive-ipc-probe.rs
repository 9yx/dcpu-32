//! Integration probe. Runs in the POSIX service slot.
#![no_std]
#![no_main]

use dcpu32_user::{exchange_archive, receive, reply, server::Server};

dcpu32_user::entry!(run);

static mut SERVICE: Server<'static> = Server::new();

fn put(byte: u8) {
    unsafe { (0xffff_2004 as *mut u32).write_volatile(u32::from(byte)) };
}

fn read_archive() {
    let operations: &[(&[u8], u8)] = &[
        (b"\x15\0\0\0\x64\xff\xff\x80\0\0\0\x08\x009P2000.L", 101),
        (
            b"\x17\0\0\0\x68\x01\0\x01\0\0\0\xff\xff\xff\xff\0\0\0\0\0\0\0\0",
            105,
        ),
        (
            b"\x17\0\0\0\x6e\x02\0\x01\0\0\0\x02\0\0\0\x01\0\x04\x00data",
            111,
        ),
        (b"\x0f\0\0\0\x0c\x03\0\x02\0\0\0\0\0\0\0", 13),
        (
            b"\x17\0\0\0\x74\x04\0\x02\0\0\0\0\0\0\0\0\0\0\0\x40\0\0\0",
            117,
        ),
        (b"\x0b\0\0\0\x78\x05\0\x02\0\0\0", 121),
    ];
    let mut buffer = [0; 128];
    for &(request, expected) in operations {
        buffer[..request.len()].copy_from_slice(request);
        let len = exchange_archive(&mut buffer, request.len()).unwrap();
        assert_eq!(buffer[4], expected);
        assert_eq!(&buffer[5..7], &request[5..7]);
        if expected == 117 {
            let count = u32::from_le_bytes(buffer[7..11].try_into().unwrap()) as usize;
            assert_eq!(len, 11 + count);
            for &byte in &buffer[11..len] {
                put(byte);
            }
        }
    }
}

fn run() -> i32 {
    let service = unsafe { &mut *core::ptr::addr_of_mut!(SERVICE) };
    let Some((client, request)) = receive() else {
        return 1;
    };
    // Hold init's original call throughout the six nested exchanges.
    read_archive();
    let words = service.request(client, request, put, |_| Ok(None)).unwrap();
    assert!(reply(client, words));
    while let Some((client, request)) = receive() {
        let words = service.request(client, request, put, |_| Ok(None)).unwrap();
        assert!(reply(client, words));
    }
    for &byte in b"archive IPC stopped\n" {
        put(byte);
    }
    0
}

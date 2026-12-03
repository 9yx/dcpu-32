//! The same ELF runs as an ordinary client and as the trusted POSIX broker.
#![cfg_attr(target_arch = "dcpu32", no_std)]
#![cfg_attr(target_arch = "dcpu32", no_main)]

#[cfg(not(target_arch = "dcpu32"))]
fn main() {}

#[cfg(target_arch = "dcpu32")]
mod guest {
    use dcpu32_user::{
        exchange_network, getpid, ninep::{Client, Walk}, receive, reply, write, EAGAIN, EPERM, O_RDWR,
    };

    dcpu32_user::entry!(run);

    fn run() -> i32 {
        if getpid().unwrap() == 1 {
            let mut frame = [0; 1536];
            assert_eq!(exchange_network(&mut frame, 7), Err(EPERM));
            assert_eq!(write(1, b"x"), Ok(1));
            return 0;
        }

        // A service without an active application can negotiate and walk the namespace.
        let mut frame = [0; 1536];
        let mut client = Client::new(&mut frame, exchange_network);
        client.negotiate().unwrap();
        let (root, _) = client.attach(0, b"root", b"").unwrap();
        let Walk::Complete { fid, .. } = client.walk(root, &[b"tcp", b"clone"]).unwrap() else {
            return 1;
        };
        assert_eq!(client.open(fid, O_RDWR), Err(EPERM));

        // The kernel authenticates the application for operations on its TCP session.
        let (caller, _) = receive().unwrap();
        let control = client.open(fid, O_RDWR).unwrap();
        let command = b"listen 8080 2";
        assert_eq!(client.write(control, 0, command).unwrap(), command.len());
        let mut number = [0; 11];
        let size = client.read(control, 0, &mut number).unwrap();
        let id = number[..size].strip_suffix(b"\n").unwrap();
        let Walk::Complete { fid: accept, .. } = client.walk(root, &[b"tcp", id, b"accept"]).unwrap() else {
            return 1;
        };
        assert_eq!(client.open(accept, O_RDWR), Err(EAGAIN));
        client.clunk(accept).unwrap();
        client.clunk(control.fid).unwrap();
        assert!(reply(caller, [0, 1, 0, 0]));
        assert!(receive().is_none());

        // The probe owns the console as the image's POSIX broker.
        for &byte in b"network 9P over IPC complete\n" {
            unsafe { (0xffff_2004 as *mut u32).write_volatile(u32::from(byte)) };
        }
        0
    }
}

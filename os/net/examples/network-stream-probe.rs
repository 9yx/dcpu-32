//! Transfer actual TCP bytes through ordinary guest POSIX descriptors.
#![cfg_attr(target_arch = "dcpu32", no_std)]
#![cfg_attr(target_arch = "dcpu32", no_main)]

#[cfg(not(target_arch = "dcpu32"))]
fn main() {}

#[cfg(target_arch = "dcpu32")]
mod guest {
    use core::{ffi::{c_int, c_void}, net::{Ipv4Addr, SocketAddrV4}};
    use dcpu32_user::{
        close, dup, read, write, EAGAIN,
        socket::{accept4_ipv4, bind_ipv4, listen, recv, send, socket, AF_INET, MSG_DONTWAIT, MSG_NOSIGNAL, MSG_PEEK, SOCK_STREAM},
        uio::{readv, writev},
    };

    dcpu32_user::entry!(run);

    unsafe extern "C" {
        #[link_name = "read"]
        fn c_read(fd: c_int, buffer: *mut c_void, length: usize) -> isize;
        fn __dcpu_errno_location() -> *mut c_int;
    }

    static READ_ONLY: [u8; 16] = [31; 16];

    fn run() -> i32 {
        let listener = socket(AF_INET, SOCK_STREAM, 0).unwrap();
        bind_ipv4(listener, SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, 8080)).unwrap();
        listen(listener, 1).unwrap();
        write(1, b"POSIX stream listen ready\n").unwrap();
        let (stream, _) = accept4_ipv4(listener, 0).unwrap();
        close(listener).unwrap();
        let alias = dup(stream).unwrap();

        // The handshake probe sends one byte before the actual payload. A failed
        // write grant on one descriptor must leave that byte for the duplicate.
        assert_eq!(unsafe { c_read(stream, READ_ONLY.as_ptr().cast_mut().cast(), READ_ONLY.len()) }, -1);
        assert_eq!(unsafe { *__dcpu_errno_location() }, 14);
        let mut marker = [0xff; 16];
        assert_eq!(read(alias, &mut marker), Ok(1));
        assert_eq!(marker[0], 0);
        assert_eq!(recv(alias, &mut marker, MSG_DONTWAIT), Err(EAGAIN));
        write(1, b"POSIX stream receive ready\n").unwrap();

        let expected: [u8; 400] = core::array::from_fn(|index| (index % 251) as u8);
        let mut peek = [0xff; 400];
        assert_eq!(recv(alias, &mut peek, MSG_PEEK), Ok(expected.len()));
        assert_eq!(peek, expected);
        let mut first = [0xff; 128];
        let mut second = [0xff; 272];
        assert_eq!(readv(stream, &mut [&mut first, &mut second]), Ok(expected.len()));
        assert_eq!(&first, &expected[..128]);
        assert_eq!(&second, &expected[128..]);
        assert_eq!(writev(alias, &[&first, &second]), Ok(expected.len()));
        let mut short = [0; 5];
        assert_eq!(read(stream, &mut short), Ok(short.len()));
        assert_eq!(&short, b"short");
        assert_eq!(write(alias, &short), Ok(short.len()));
        let mut scalar = [0; 20];
        let count = recv(alias, &mut scalar, 0).unwrap();
        assert_eq!(&scalar[..count], b"scalar send and recv");
        assert_eq!(send(stream, &scalar[..count], MSG_NOSIGNAL), Ok(count));
        close(stream).unwrap();
        assert_eq!(read(alias, &mut marker), Ok(0));
        close(alias).unwrap();
        write(1, b"POSIX stream over 9P complete\n").unwrap();
        0
    }
}

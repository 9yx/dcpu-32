//! Run the POSIX vector paths over RAM and the mounted 9P export.
#![no_std]
#![no_main]

use dcpu32_os_abi::{CALL_READ_VECTOR, CALL_WRITE_VECTOR, IO_BUFFER_MAX, POSITIONED_VECTOR, PREFIXED_VECTOR, SERVER_PID};
use dcpu32_user::{
    close, dup, exit, fcntl, fork, lseek, open_mode, pipe, pread, preadv, pwrite, pwritev, read, readv, unlink, waitpid, write, writev,
    ffi, tcgetattr, tcsetattr, termios::{ECHO, TCSANOW}, uio::{IoVec, IOV_MAX}, EAGAIN, EBADF, F_SETFL, O_CREAT, O_NONBLOCK, O_RDWR, O_TRUNC,
    ESPIPE, O_APPEND, PIPE_BUF, SEEK_CUR, SEEK_SET,
};

dcpu32_user::entry!(run);
#[path = "probes/file_size.rs"]
mod file_size;

const EINVAL: u32 = 22;
const EFAULT: u32 = 14;
const READ_VECTOR: u32 = 88;
const WRITE_VECTOR: u32 = 89;
const PREAD_VECTOR: u32 = 117;
const PWRITE_VECTOR: u32 = 118;
const FIRST: usize = IO_BUFFER_MAX + 183;
const SECOND: usize = IO_BUFFER_MAX + 91;
const RECORD: usize = FIRST + SECOND;

fn run() -> i32 {
    assert_eq!(writev(1, &[]), Err(EINVAL));
    assert_eq!(readv(0, &mut []), Err(EINVAL));
    assert_eq!(writev(1, &[b"" as &[u8]; IOV_MAX + 1]), Err(EINVAL));
    assert_eq!(writev(-1, &[b""]), Err(EBADF));
    file_vectors();
    large_scalar_file();
    positioned_scalar();
    positioned_vectors();
    prefixed_vectors();
    file_size::check(b"/tmp/file-size-limit");
    pipe_vectors();
    large_pipe_write(false);
    large_pipe_write(true);
    let mut terminal = tcgetattr(0).unwrap();
    terminal.c_lflag &= !ECHO;
    tcsetattr(0, TCSANOW, &terminal).unwrap();
    let mut first = [0; 2];
    let mut second = [0; 9];
    assert_eq!(readv(0, &mut [&mut first, &mut second]), Ok(4));
    assert_eq!(&first, b"ab");
    assert_eq!(&second[..3], b"c\n\0");
    assert_eq!(writev(1, &[b"uio", b"", b" ok\n"]), Ok(7));
    0
}

fn record(fd: i32, letter: u8) {
    let first = [letter; FIRST];
    let second = [letter; SECOND];
    assert_eq!(writev(fd, &[&first, b"", &second]), Ok(RECORD));
}

fn read_record(fd: i32, scalar: bool) -> u8 {
    let mut record = [0; RECORD];
    let count = if scalar {
        read(fd, &mut record)
    } else {
        let (first, second) = record.split_at_mut(SECOND);
        readv(fd, &mut [first, &mut [], second])
    };
    assert_eq!(count, Ok(RECORD));
    let byte = record[0];
    assert!(matches!(byte, b'A' | b'B'));
    assert!(record.iter().all(|&item| item == byte));
    byte
}

fn file_vectors() {
    let name = b"/tmp/vector-file";
    let file = open_mode(name, O_CREAT | O_RDWR | O_TRUNC, 0o600).unwrap();
    let alias = dup(file).unwrap();
    let (start, flush) = pipe().unwrap();
    let child = fork().unwrap();
    if child == 0 {
        close(flush).unwrap();
        assert_eq!(read(start, &mut [0]), Ok(1));
        close(start).unwrap();
        record(alias, b'B');
        exit(0);
    }
    close(start).unwrap();
    assert_eq!(write(flush, b"x"), Ok(1));
    close(flush).unwrap();
    record(file, b'A');
    assert_eq!(waitpid(child, 0), Ok((child, 0)));
    assert_eq!(lseek(alias, 0, SEEK_CUR), Ok((2 * RECORD) as i64));

    shared_reads(file, alias, false);
    for _ in 0..3 {
        shared_reads(file, alias, true);
    }
    assert_eq!(read(alias, &mut [0; FIRST]), Ok(0));
    assert_eq!(readv(alias, &mut [&mut [0; 4], &mut [0; 1]]), Ok(0));
    assert_eq!(writev(alias, &[b"", b""]), Ok(0));
    assert_eq!(lseek(file, 0, SEEK_CUR), Ok((2 * RECORD) as i64));
    invalid_ranges(file);
    close(alias).unwrap();
    close(file).unwrap();
    unlink(name).unwrap();
}

fn shared_reads(file: i32, alias: i32, scalar: bool) {
    assert_eq!(lseek(file, 0, SEEK_SET), Ok(0));
    let (start, go) = pipe().unwrap();
    let (observe, report) = pipe().unwrap();
    let child = fork().unwrap();
    if child == 0 {
        close(go).unwrap();
        close(observe).unwrap();
        assert_eq!(read(start, &mut [0]), Ok(1));
        assert_eq!(write(report, &[read_record(alias, scalar)]), Ok(1));
        exit(0);
    }
    close(start).unwrap();
    close(report).unwrap();
    assert_eq!(write(go, b"x"), Ok(1));
    close(go).unwrap();
    let local = read_record(file, scalar);
    let mut remote = [0];
    assert_eq!(read(observe, &mut remote), Ok(1));
    assert_ne!(local, remote[0]);
    assert_eq!(waitpid(child, 0), Ok((child, 0)));
    assert_eq!(lseek(file, 0, SEEK_CUR), Ok((2 * RECORD) as i64));
    close(observe).unwrap();
}

fn large_scalar_file() {
    let name = b"/tmp/scalar-file";
    let file = open_mode(name, O_CREAT | O_RDWR | O_TRUNC | O_APPEND, 0o600).unwrap();
    assert_eq!(write(file, b"head"), Ok(4));
    let alias = dup(file).unwrap();
    assert_eq!(lseek(alias, 0, SEEK_SET), Ok(0));
    let bytes = [b'd'; FIRST];
    assert_eq!(write(alias, &bytes), Ok(bytes.len()));
    assert_eq!(lseek(file, 0, SEEK_CUR), Ok((4 + bytes.len()) as i64));
    let mut prefix = [0; 4];
    assert_eq!(pread(file, &mut prefix, 0), Ok(4));
    assert_eq!(&prefix, b"head");
    let mut tail = [0; 8];
    let tail_offset = (4 + FIRST - tail.len()) as i64;
    assert_eq!(pread(file, &mut tail, tail_offset), Ok(8));
    assert_eq!(tail, [b'd'; 8]);
    close(alias).unwrap();
    close(file).unwrap();
    unlink(name).unwrap();
}

fn raw_vector(call: u32, op: u32, fd: i32, entries: &[[u32; 2]]) -> [u32; 4] {
    unsafe {
        dcpu32_guest::syscall(call, SERVER_PID, [op, fd as u32, entries.as_ptr() as u32, entries.len() as u32])
    }.words
}

fn raw_positioned(call: u32, op: u32, fd: i32, entries: &[[u32; 2]], offset: i64) -> [u32; 4] {
    let prefix = [offset as u32, ((offset as u64) >> 32) as u32, entries.as_ptr() as u32];
    unsafe {
        dcpu32_guest::syscall(call, SERVER_PID, [
            op, fd as u32, prefix.as_ptr() as u32, POSITIONED_VECTOR | entries.len() as u32,
        ])
    }.words
}

fn prefixed_vectors() {
    fn call(grant: u32, operation: u32, fd: i32, spans: &[[u32; 2]; IOV_MAX + 1]) -> [u32; 4] {
        unsafe {
            dcpu32_guest::syscall(grant, SERVER_PID, [
                operation, fd as u32, spans.as_ptr() as u32, PREFIXED_VECTOR | IOV_MAX as u32,
            ])
        }.words
    }

    let (reader, writer) = pipe().unwrap();
    let prefix = b"head";
    let payload: [u8; IOV_MAX] = core::array::from_fn(|index| b'A' + index as u8);
    let mut source = [[prefix.as_ptr() as u32, prefix.len() as u32]; IOV_MAX + 1];
    for (span, byte) in source[1..].iter_mut().zip(&payload) {
        *span = [byte as *const u8 as u32, 1];
    }
    let length = (prefix.len() + payload.len()) as u32;
    assert_eq!(raw_vector(CALL_READ_VECTOR, WRITE_VECTOR, writer, &source)[0], EINVAL);
    assert_eq!(call(CALL_READ_VECTOR, WRITE_VECTOR, writer, &source)[..2], [0, length]);

    let (mut prefix_out, mut payload_out) = ([0; 4], [0; IOV_MAX]);
    let mut destination = [[prefix_out.as_mut_ptr() as u32, prefix_out.len() as u32]; IOV_MAX + 1];
    for (span, byte) in destination[1..].iter_mut().zip(&mut payload_out) {
        *span = [byte as *mut u8 as u32, 1];
    }
    let last = destination[IOV_MAX];
    destination[IOV_MAX] = [0xffff_f000, 1];
    assert_eq!(call(CALL_WRITE_VECTOR, READ_VECTOR, reader, &destination)[0], EFAULT);
    assert_eq!(prefix_out, [0; 4]);
    assert_eq!(payload_out, [0; IOV_MAX]);
    destination[IOV_MAX] = last;
    assert_eq!(call(CALL_WRITE_VECTOR, READ_VECTOR, reader, &destination)[..2], [0, length]);
    assert_eq!(&prefix_out, prefix);
    assert_eq!(payload_out, payload);
    close(reader).unwrap();
    close(writer).unwrap();
}

fn positioned_scalar() {
    let name = b"/tmp/positioned-scalar";
    let fd = open_mode(name, O_CREAT | O_RDWR | O_TRUNC | O_APPEND, 0o600).unwrap();
    let alias = dup(fd).unwrap();
    let source = [0x5a; RECORD];
    let mut target = [0; RECORD];
    assert_eq!(write(fd, b"head"), Ok(4));
    assert_eq!(lseek(fd, 1, SEEK_SET), Ok(1));
    assert_eq!(pwrite(alias, &source, 2), Ok(RECORD));
    assert_eq!(unsafe { ffi::pread(fd, target.as_mut_ptr().cast(), target.len(), 2) }, RECORD as isize);
    assert_eq!(target, source);
    assert_eq!(unsafe { ffi::pwrite(alias, source.as_ptr().cast(), source.len(), 0) }, RECORD as isize);
    assert_eq!(pread(fd, &mut target, 0), Ok(RECORD));
    assert_eq!(target, source);
    assert_eq!(lseek(alias, 0, SEEK_CUR), Ok(1));
    assert_eq!(pread(fd, &mut target, RECORD as i64), Ok(2));
    assert_eq!(unsafe { ffi::pread(fd, core::ptr::null_mut(), 0, 0) }, 0);
    assert_eq!(unsafe { ffi::pwrite(alias, core::ptr::null(), 0, 0) }, 0);
    close(alias).unwrap();
    close(fd).unwrap();
    unlink(name).unwrap();
}

fn positioned_vectors() {
    let name = b"/tmp/positioned-vector";
    let file = open_mode(name, O_CREAT | O_RDWR | O_TRUNC | O_APPEND, 0o600).unwrap();
    let alias = dup(file).unwrap();
    let (a, b) = ([b'X'; FIRST], [b'Y'; SECOND]);
    assert_eq!(write(file, b"head"), Ok(4));
    assert_eq!(lseek(file, 2, SEEK_SET), Ok(2));
    assert_eq!(pwritev(alias, &[&a, b"", &b], 4), Ok(RECORD));
    assert_eq!(lseek(file, 0, SEEK_CUR), Ok(2));
    let (mut prefix, mut first, mut second, mut tail) = ([0; 4], [0; FIRST], [0; SECOND], [0xa5]);
    assert_eq!(preadv(file, &mut [&mut prefix, &mut first, &mut [], &mut second, &mut tail], 0), Ok(RECORD + 4));
    assert_eq!(&prefix, b"head");
    assert_eq!(first, a);
    assert_eq!(second, b);
    assert_eq!(tail, [0xa5]);
    assert_eq!(preadv(alias, &mut [&mut tail], (1 << 32) + 4), Ok(0));
    assert_eq!(tail, [0xa5]);
    assert_eq!(preadv(alias, &mut [&mut []], 4), Ok(0));
    assert_eq!(pwritev(alias, &[b""], 4), Ok(0));
    assert_eq!(pwritev(file, &[b"bad"], -1), Err(EINVAL));
    assert_eq!(raw_vector(CALL_WRITE_VECTOR, PREAD_VECTOR, file, &[[1, 0]])[0], EINVAL);

    let inaccessible = 0xffff_f000;
    let mut buffer = [0xa5; IO_BUFFER_MAX];
    let same_window = [[buffer.as_mut_ptr() as u32, 2], [inaccessible, 1]];
    assert_eq!(raw_positioned(CALL_WRITE_VECTOR, PREAD_VECTOR, file, &same_window, 4)[0], EFAULT);
    assert_eq!(buffer[..2], [0xa5; 2]);
    assert_eq!(raw_positioned(CALL_READ_VECTOR, PWRITE_VECTOR, file, &same_window, 4)[0], EFAULT);
    assert_eq!(preadv(file, &mut [&mut prefix], 4), Ok(4));
    assert_eq!(prefix, [b'X'; 4]);
    assert_eq!(raw_positioned(CALL_WRITE_VECTOR, PREAD_VECTOR, file, &same_window, -1)[0], EINVAL);
    let next_window = [[buffer.as_mut_ptr() as u32, IO_BUFFER_MAX as u32], [inaccessible, 1]];
    let reply = raw_positioned(CALL_WRITE_VECTOR, PREAD_VECTOR, file, &next_window, 4);
    assert_eq!(reply[..2], [0, IO_BUFFER_MAX as u32]);
    assert_eq!(buffer, [b'X'; IO_BUFFER_MAX]);
    buffer.fill(b'Z');
    let reply = raw_positioned(CALL_READ_VECTOR, PWRITE_VECTOR, file, &next_window, 4);
    assert_eq!(reply[..2], [0, IO_BUFFER_MAX as u32]);
    assert_eq!(preadv(alias, &mut [&mut prefix], 4 + IO_BUFFER_MAX as i64 - 2), Ok(4));
    assert_eq!(&prefix, b"ZZXX");
    assert_eq!(lseek(alias, 0, SEEK_CUR), Ok(2));

    let entry = IoVec { iov_base: tail.as_mut_ptr().cast(), iov_len: 1 };
    assert_eq!(unsafe { ffi::readv(file, &entry, i32::MIN + 1) }, -1);
    assert_eq!(unsafe { ffi::__dcpu_errno_location().read() }, EINVAL as i32);
    assert_eq!(unsafe { ffi::preadv(file, &entry, 1, (1 << 32) + 4) }, 0);
    assert_eq!(unsafe { ffi::preadv(file, &entry, 1, 4) }, 1);
    assert_eq!(tail, [b'Z']);
    tail[0] = b'Q';
    assert_eq!(unsafe { ffi::pwritev(alias, &entry, 1, 4) }, 1);
    assert_eq!(preadv(file, &mut [&mut tail], 4), Ok(1));
    assert_eq!(tail, [b'Q']);
    assert_eq!(lseek(alias, 0, SEEK_CUR), Ok(2));
    close(alias).unwrap();
    close(file).unwrap();
    unlink(name).unwrap();
}

fn invalid_ranges(fd: i32) {
    let mut initial = [0xa5; IO_BUFFER_MAX];
    let ptr = initial.as_mut_ptr() as u32;
    let inaccessible = 0xffff_f000;
    let invalid = [[ptr, 2], [inaccessible, 1]];
    assert_eq!(lseek(fd, 0, SEEK_SET), Ok(0));
    assert_eq!(raw_vector(CALL_WRITE_VECTOR, READ_VECTOR, fd, &invalid)[0], EFAULT);
    assert_eq!(initial[..2], [0xa5; 2]);
    assert_eq!(raw_vector(CALL_READ_VECTOR, WRITE_VECTOR, fd, &invalid)[0], EFAULT);
    assert_eq!(lseek(fd, 0, SEEK_CUR), Ok(0));

    let overflow = [[ptr, i32::MAX as u32], [ptr, 1]];
    assert_eq!(raw_vector(CALL_READ_VECTOR, WRITE_VECTOR, fd, &overflow)[0], EINVAL);
    assert_eq!(lseek(fd, 0, SEEK_CUR), Ok(0));

    let partial = [[ptr, IO_BUFFER_MAX as u32], [inaccessible, 1]];
    let reply = raw_vector(CALL_WRITE_VECTOR, READ_VECTOR, fd, &partial);
    assert_eq!(reply[..2], [0, IO_BUFFER_MAX as u32]);
    assert!(matches!(initial[0], b'A' | b'B'));
    assert_eq!(lseek(fd, 0, SEEK_CUR), Ok(IO_BUFFER_MAX as i64));

    let mut byte = 0;
    let vectors = [
        IoVec { iov_base: (&mut byte as *mut u8).cast(), iov_len: 1 },
        IoVec { iov_base: core::ptr::null_mut(), iov_len: 0 },
    ];
    assert_eq!(unsafe { ffi::readv(fd, vectors.as_ptr(), 2) }, 1);
    assert_eq!(byte, initial[0]);
    assert_eq!(unsafe { ffi::writev(fd, vectors.as_ptr(), 2) }, 1);
    assert_eq!(lseek(fd, 0, SEEK_CUR), Ok(IO_BUFFER_MAX as i64 + 2));
}

fn pipe_vectors() {
    let (reader, writer) = pipe().unwrap();
    assert_eq!(preadv(reader, &mut [&mut [0]], 0), Err(ESPIPE));
    assert_eq!(pwritev(writer, &[b"no pipe write"], 0), Err(ESPIPE));
    fcntl(writer, F_SETFL, O_NONBLOCK).unwrap();
    let prefix = [b'p'; IO_BUFFER_MAX - PIPE_BUF + 1];
    assert_eq!(write(writer, &prefix), Ok(prefix.len()));
    let first = [b'a'; PIPE_BUF / 2];
    let second = [b'b'; PIPE_BUF / 2];
    assert_eq!(writev(writer, &[&first, &second]), Err(EAGAIN));
    let mut head = [0; 491];
    let mut tail = [0; IO_BUFFER_MAX];
    assert_eq!(readv(reader, &mut [&mut head, &mut tail]), Ok(prefix.len()));
    assert_eq!(head, [b'p'; 491]);
    let count = prefix.len() - head.len();
    assert!(tail[..count].iter().all(|&byte| byte == b'p'));
    assert_eq!(tail[count], 0);
    assert_eq!(writev(writer, &[&first, &second]), Ok(PIPE_BUF));
    let mut a = [0; PIPE_BUF / 2];
    let mut b = [0; PIPE_BUF / 2];
    assert_eq!(readv(reader, &mut [&mut a, &mut b]), Ok(PIPE_BUF));
    assert_eq!(a, first);
    assert_eq!(b, second);
    close(writer).unwrap();
    close(reader).unwrap();
}

fn large_pipe_write(scalar: bool) {
    let (reader, writer) = pipe().unwrap();
    let child = fork().unwrap();
    if child == 0 {
        close(writer).unwrap();
        let mut first = [0; 223];
        let mut second = [0; 504];
        let mut consumed = 0;
        loop {
            let count = readv(reader, &mut [&mut first, &mut second]).unwrap();
            if count == 0 {
                break;
            }
            for &byte in first.iter().chain(&second).take(count) {
                assert_eq!(byte, if consumed < FIRST { b'x' } else { b'y' });
                consumed += 1;
            }
        }
        assert_eq!(consumed, RECORD);
        exit(0);
    }
    close(reader).unwrap();
    let written = if scalar {
        let mut bytes = [b'x'; RECORD];
        bytes[FIRST..].fill(b'y');
        write(writer, &bytes)
    } else {
        writev(writer, &[&[b'x'; FIRST], &[b'y'; SECOND]])
    };
    assert_eq!(written, Ok(RECORD));
    close(writer).unwrap();
    assert_eq!(waitpid(child, 0), Ok((child, 0)));
}

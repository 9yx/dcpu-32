#![no_std]
#![no_main]

use dcpu32_user::{
    close, dup, dup2, exit, fork, lseek, pipe, read, waitpid, write, EBADF, EPIPE, PIPE_BUF,
    SEEK_CUR, WNOHANG,
};

dcpu32_user::entry!(run);

const BLOCKS: usize = 10;

fn run() -> i32 {
    read_and_eof_after_fault();
    atomic_writes_and_backpressure();
    endpoint_lifetime();
    let message = b"pipe read, backpressure and atomic writes ok\n";
    i32::from(write(1, message) != Ok(message.len()))
}

fn read_and_eof_after_fault() {
    let (input, output) = pipe().unwrap();
    let (ack, ready) = pipe().unwrap();
    assert_eq!((input, output, ack, ready), (3, 4, 5, 6));
    let child = fork().unwrap();
    if child == 0 {
        close(input).unwrap();
        close(ready).unwrap();
        assert_eq!(write(output, b"hello world"), Ok(11));
        let mut byte = [0];
        assert_eq!(read(ack, &mut byte), Ok(1));
        assert_eq!(byte, [1]);
        // The fault closes the writer and wakes a reader waiting for EOF.
        unsafe { (0xffff_3000 as *mut u32).write_volatile(1) };
        exit(99);
    }
    close(output).unwrap();
    close(ack).unwrap();
    let mut bytes = [0; 32];
    assert_eq!(read(input, &mut bytes), Ok(11));
    assert_eq!(&bytes[..11], b"hello world");
    assert_eq!(waitpid(child, WNOHANG), Ok((0, 0)));
    assert_eq!(write(ready, &[1]), Ok(1));
    assert_eq!(read(input, &mut bytes), Ok(0));
    assert_eq!(waitpid(child, 0), Ok((child, 11)));
    close(input).unwrap();
    close(ready).unwrap();
}

fn atomic_writes_and_backpressure() {
    const TOTAL: usize = 2 * BLOCKS * PIPE_BUF;
    let (input, output) = pipe().unwrap();
    let left = fork().unwrap();
    if left == 0 {
        writer(input, output, b'L');
    }
    let right = fork().unwrap();
    if right == 0 {
        writer(input, output, b'R');
    }
    close(output).unwrap();
    assert_eq!(waitpid(left, WNOHANG), Ok((0, 0)));
    assert_eq!(waitpid(right, WNOHANG), Ok((0, 0)));
    let mut data = [0; 733];
    let mut total = 0;
    let mut left_bytes = 0;
    let mut tag = 0;
    loop {
        let count = read(input, &mut data).unwrap();
        if count == 0 {
            break;
        }
        for &byte in &data[..count] {
            if total % PIPE_BUF == 0 {
                tag = byte;
            }
            assert!(matches!(byte, b'R' | b'L'));
            assert_eq!(byte, tag);
            total += 1;
            left_bytes += usize::from(byte == b'L');
        }
    }
    assert_eq!(total, TOTAL);
    assert_eq!(left_bytes, BLOCKS * PIPE_BUF);
    assert_eq!(waitpid(left, 0), Ok((left, 17 << 8)));
    assert_eq!(waitpid(right, 0), Ok((right, 17 << 8)));
    close(input).unwrap();
}

fn writer(input: i32, output: i32, byte: u8) -> ! {
    close(input).unwrap();
    assert_eq!(dup2(output, 1), Ok(1));
    close(output).unwrap();
    const RIGHT: [u8; BLOCKS * PIPE_BUF] = [b'R'; BLOCKS * PIPE_BUF];
    if byte == b'R' {
        assert_eq!(write(1, &RIGHT), Ok(RIGHT.len()));
    } else {
        let data = [byte; PIPE_BUF];
        for _ in 0..BLOCKS {
            assert_eq!(write(1, &data), Ok(data.len()));
        }
    }
    exit(17);
}

fn endpoint_lifetime() {
    let (input, output) = pipe().unwrap();
    let other = dup(input).unwrap();
    assert_eq!(dup2(other, input), Ok(input));
    assert_eq!(lseek(input, 0, SEEK_CUR), Err(29));
    assert_eq!(read(output, &mut [0; 1]), Err(EBADF));
    assert_eq!(write(input, b"x"), Err(EBADF));
    close(input).unwrap();
    assert_eq!(write(output, b"Q"), Ok(1));
    let mut byte = [0];
    assert_eq!(read(other, &mut byte), Ok(1));
    assert_eq!(byte, [b'Q']);
    close(other).unwrap();
    assert_eq!(write(output, b"no reader"), Err(EPIPE));
    assert_eq!(write(output, b"x"), Err(EPIPE));
    close(output).unwrap();
}

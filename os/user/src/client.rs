use crate::{protocol::*, EIO};
#[cfg(target_arch = "dcpu32")]
use crate::transport::{call, call_words};

fn write_with(
    fd: i32,
    bytes: &[u8],
    mut call: impl FnMut(Message) -> Result<u32, u32>,
) -> Result<usize, u32> {
    let mut written = 0;
    loop {
        let n = INLINE.min(bytes.len() - written);
        let mut words = [WRITE | ((n as u32) << 16), fd as u32, 0, 0];
        for (i, &byte) in bytes[written..written + n].iter().enumerate() {
            words[2 + i / 4] |= u32::from(byte) << ((i % 4) * 8);
        }
        let count = match call(words) {
            Ok(count) if count as usize <= n => count as usize,
            _ if written != 0 => return Ok(written),
            Ok(_) => return Err(EIO),
            Err(errno) => return Err(errno),
        };
        written += count;
        if count != n || written == bytes.len() {
            return Ok(written);
        }
    }
}

#[cfg(target_arch = "dcpu32")]
pub fn write(fd: i32, bytes: &[u8]) -> Result<usize, u32> {
    write_with(fd, bytes, call)
}

#[cfg(target_arch = "dcpu32")]
pub fn read(fd: i32, bytes: &mut [u8]) -> Result<usize, u32> {
    let size = INLINE.min(bytes.len());
    let [_, count, lo, hi] = call_words([READ | ((size as u32) << 16), fd as u32, 0, 0])?;
    let count = count as usize;
    if count > size {
        return Err(EIO);
    }
    let words = [lo.to_le_bytes(), hi.to_le_bytes()];
    for (i, dst) in bytes[..count].iter_mut().enumerate() {
        *dst = words[i / 4][i % 4];
    }
    Ok(count)
}

#[cfg(target_arch = "dcpu32")]
pub fn tcgetattr(fd: i32) -> Result<crate::termios::Termios, u32> {
    let [_, flags, chars, _] = call_words([TCGETATTR, fd as u32, 0, 0])?;
    Ok(crate::termios::Termios::decode(flags, chars))
}

#[cfg(target_arch = "dcpu32")]
pub fn tcsetattr(fd: i32, action: u32, attrs: &crate::termios::Termios) -> Result<(), u32> {
    use crate::termios::{TCSADRAIN, TCSAFLUSH, TCSANOW};
    if !matches!(action, TCSANOW | TCSADRAIN | TCSAFLUSH) {
        return Err(crate::EINVAL);
    }
    let (flags, chars) = attrs.encode();
    call([TCSETATTR | action << 16, fd as u32, flags, chars]).map(|_| ())
}

#[cfg(target_arch = "dcpu32")]
pub fn getpid() -> Result<u32, u32> {
    call([GETPID, 0, 0, 0])
}

#[cfg(target_arch = "dcpu32")]
pub fn close(fd: i32) -> Result<(), u32> {
    call([CLOSE, fd as u32, 0, 0]).map(|_| ())
}

#[cfg(target_arch = "dcpu32")]
pub fn dup(fd: i32) -> Result<i32, u32> {
    call([DUP, fd as u32, 0, 0]).map(|fd| fd as i32)
}

#[cfg(target_arch = "dcpu32")]
pub fn dup2(fd: i32, target: i32) -> Result<i32, u32> {
    call([DUP2, fd as u32, target as u32, 0]).map(|fd| fd as i32)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{server::Server, EBADF};

    #[test]
    fn writes_binary_across_messages_and_validates_empty_fd() {
        let input = b"\0\x80\xffabcdefghijk";
        let mut output = [0; 14];
        let mut offset = 0;
        let mut server = Server::new();
        let mut call = |message| {
            let [errno, count, ..] = server.dispatch(
                1,
                message,
                |b| {
                    output[offset] = b;
                    offset += 1;
                },
                |_| panic!(),
            );
            if errno == 0 {
                Ok(count)
            } else {
                Err(errno)
            }
        };
        assert_eq!(write_with(2, input, &mut call), Ok(input.len()));
        assert_eq!(write_with(-1, &[], &mut call), Err(EBADF));
        assert_eq!(write_with(1, &[], call), Ok(0));
        assert_eq!(&output, input);
    }

    #[test]
    fn partial_success_survives_peer_failure() {
        let mut calls = 0;
        let result = write_with(1, &[1; INLINE + 1], |_| {
            calls += 1;
            if calls == 1 {
                Ok(INLINE as u32)
            } else {
                Err(EIO)
            }
        });
        assert_eq!(result, Ok(INLINE));
        assert_eq!(write_with(1, &[1; 3], |_| Ok(1)), Ok(1));
        assert_eq!(write_with(1, &[], |_| Ok(1)), Err(EIO));
    }
}

use crate::{
    descriptors::{Descriptors, OpenFile},
    protocol::*,
    EBADF, EINVAL,
};

const ENOSYS: u32 = 38;

/// POSIX state for the single boot client. The kernel authenticates the
/// caller and controls access to this server's endpoint.
pub struct Server {
    descriptors: Descriptors,
}

impl Server {
    pub const fn new() -> Self {
        Self {
            descriptors: Descriptors::new(),
        }
    }

    /// The UART adapter supplies the byte operations. The receive port blocks
    /// on the first byte and polls for additional bytes in the same read.
    pub fn dispatch(
        &mut self,
        caller: u32,
        request: Message,
        mut put: impl FnMut(u8),
        get: impl FnMut(bool) -> Result<Option<u8>, u32>,
    ) -> Message {
        let [header, fd, lo, hi] = request;
        let count = (header >> 16) as usize;
        let result = match header & 0xffff {
            WRITE => self.descriptors.get(fd).and_then(|file| {
                if count > INLINE {
                    return Err(EINVAL);
                }
                match file {
                    OpenFile::ConsoleOutput => {
                        let bytes = [lo.to_le_bytes(), hi.to_le_bytes()];
                        for i in 0..count {
                            put(bytes[i / 4][i % 4]);
                        }
                    }
                    OpenFile::ConsoleInput => return Err(EBADF),
                }
                Ok(count as u32)
            }),
            GETPID => Ok(caller),
            CLOSE => self.descriptors.close(fd),
            DUP => self.descriptors.dup(fd),
            DUP2 => self.descriptors.dup2(fd, lo),
            READ => return self.read(fd, count, get),
            _ => Err(ENOSYS),
        };
        match result {
            Ok(value) => [0, value, 0, 0],
            Err(errno) => [errno, 0, 0, 0],
        }
    }

    fn read(
        &self,
        fd: u32,
        count: usize,
        mut get: impl FnMut(bool) -> Result<Option<u8>, u32>,
    ) -> Message {
        if !matches!(self.descriptors.get(fd), Ok(OpenFile::ConsoleInput)) {
            return [EBADF, 0, 0, 0];
        }
        if count > INLINE {
            return [EINVAL, 0, 0, 0];
        }
        let mut reply = [0; 4];
        for i in 0..count {
            match get(i == 0) {
                Ok(Some(byte)) => {
                    reply[2 + i / 4] |= u32::from(byte) << ((i % 4) * 8);
                    reply[1] += 1;
                }
                Ok(None) => break,
                Err(errno) if i == 0 => return [errno, 0, 0, 0],
                Err(_) => break,
            }
        }
        reply
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::EMFILE;

    #[test]
    fn server_checks_length_and_returns_authenticated_pid() {
        let mut server = Server::new();
        let invalid = server.dispatch(7, [WRITE | 9 << 16, 1, 0, 0], |_| panic!(), |_| panic!());
        assert_eq!(invalid[0], EINVAL);
        assert_eq!(
            server.dispatch(7, [GETPID, 99, 0, 0], |_| panic!(), |_| panic!()),
            [0, 7, 0, 0]
        );
    }

    #[test]
    fn descriptor_limit_and_lowest_free_slot() {
        let mut server = Server::new();
        let mut call = |op, fd, target| {
            server.dispatch(1, [op, fd, target, 0], |_| panic!(), |_| panic!())
        };
        for fd in 3..32 {
            assert_eq!(call(DUP, 2, 0), [0, fd, 0, 0]);
        }
        assert_eq!(call(DUP, 2, 0), [EMFILE, 0, 0, 0]);
        assert_eq!(call(DUP, u32::MAX, 0), [EBADF, 0, 0, 0]);
        assert_eq!(call(CLOSE, 8, 0), [0; 4]);
        assert_eq!(call(DUP, 2, 0), [0, 8, 0, 0]);
    }

    #[test]
    fn dup2_checks_both_descriptors_and_only_replaces_a_valid_target_request() {
        let mut server = Server::new();
        let mut call = |op, fd, target| {
            server.dispatch(1, [op, fd, target, 0], |_| panic!(), |_| panic!())
        };
        assert_eq!(call(DUP2, 2, 2), [0, 2, 0, 0]);
        assert_eq!(call(DUP2, 1, 2), [0, 2, 0, 0]);
        assert_eq!(call(DUP2, 1, 32), [EBADF, 0, 0, 0]);
        assert_eq!(call(DUP2, u32::MAX, 2), [EBADF, 0, 0, 0]);
        assert_eq!(call(CLOSE, 1, 0), [0; 4]);
        assert_eq!(call(CLOSE, 1, 0), [EBADF, 0, 0, 0]);
        assert_eq!(call(WRITE, 1, 0), [EBADF, 0, 0, 0]);
        assert_eq!(call(WRITE, 2, 0), [0; 4]);
    }

    #[test]
    fn read_blocks_only_for_the_first_byte_and_honors_descriptor_mode() {
        let mut server = Server::new();
        let mut read = |size: u32, fd| {
            server.dispatch(1, [READ | (size << 16), fd, 0, 0], |_| panic!(), |_| panic!())
        };
        assert_eq!(read(0u32, 0), [0; 4]);
        assert_eq!(read(1, 1), [EBADF, 0, 0, 0]);
        let mut input = [(true, Some(0xff)), (false, Some(0)), (false, None)].into_iter();
        let reply = server.dispatch(1, [READ | 8 << 16, 0, 0, 0], |_| panic!(), |block| {
            let (expected, byte) = input.next().unwrap();
            assert_eq!(block, expected);
            Ok(byte)
        });
        assert_eq!(reply, [0, 2, 0xff, 0]);
        assert!(input.next().is_none());
    }
}

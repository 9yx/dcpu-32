use crate::{protocol::*, EBADF, EINVAL};

const ENOSYS: u32 = 38;

/// Dispatch one request. The kernel authenticates the caller in the receive
/// operation. Only the server binary supplies the UART write capability here.
pub fn dispatch(caller: u32, request: Message, mut put: impl FnMut(u8)) -> Message {
    let [header, fd, lo, hi] = request;
    let count = (header >> 16) as usize;
    match header & 0xffff {
        WRITE if fd != 1 && fd != 2 => [EBADF, 0, 0, 0],
        WRITE if count > INLINE => [EINVAL, 0, 0, 0],
        WRITE => {
            let bytes = [lo.to_le_bytes(), hi.to_le_bytes()];
            for i in 0..count {
                put(bytes[i / 4][i % 4]);
            }
            [0, count as u32, 0, 0]
        }
        GETPID => [0, caller, 0, 0],
        _ => [ENOSYS, 0, 0, 0],
    }
}

#[test]
fn server_checks_length_and_returns_authenticated_pid() {
    let invalid = dispatch(7, [WRITE | 9 << 16, 1, 0, 0], |_| panic!());
    assert_eq!(invalid[0], EINVAL);
    assert_eq!(dispatch(7, [GETPID, 99, 0, 0], |_| panic!()), [0, 7, 0, 0]);
}

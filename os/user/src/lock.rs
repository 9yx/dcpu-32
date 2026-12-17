//! POSIX range-lock arguments and the client service protocol.

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
use crate::{
    client::restart_deferred, protocol::{CANCELLABLE_IO, FILE_LOCK}, transport::call_exchange_buffer, EINVAL, EIO,
};

pub const F_RDLCK: i16 = 0;
pub const F_WRLCK: i16 = 1;
pub const F_UNLCK: i16 = 2;

pub const F_GETLK: u32 = 5;
pub const F_SETLK: u32 = 6;
pub const F_SETLKW: u32 = 7;
pub const F_OFD_GETLK: u32 = 36;
pub const F_OFD_SETLK: u32 = 37;
pub const F_OFD_SETLKW: u32 = 38;

pub(crate) const FLOCK_BYTES: usize = 24;
pub(crate) const LOCK_HEADER: usize = 8;

/// A C `struct flock`. Use a zero `l_pid` for OFD commands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Flock {
    pub l_type: i16,
    pub l_whence: i16,
    pub l_start: i64,
    pub l_len: i64,
    pub l_pid: i32,
}

const _: () = {
    assert!(core::mem::size_of::<Flock>() == 32);
    assert!(core::mem::offset_of!(Flock, l_start) == 8);
    assert!(core::mem::offset_of!(Flock, l_pid) == 24);
};

impl Flock {
    pub(crate) fn encode(self) -> [u8; FLOCK_BYTES] {
        let mut bytes = [0; FLOCK_BYTES];
        bytes[..2].copy_from_slice(&self.l_type.to_le_bytes());
        bytes[2..4].copy_from_slice(&self.l_whence.to_le_bytes());
        bytes[4..12].copy_from_slice(&self.l_start.to_le_bytes());
        bytes[12..20].copy_from_slice(&self.l_len.to_le_bytes());
        bytes[20..].copy_from_slice(&self.l_pid.to_le_bytes());
        bytes
    }

    pub(crate) fn decode(bytes: &[u8; FLOCK_BYTES]) -> Self {
        Self {
            l_type: i16::from_le_bytes(bytes[..2].try_into().unwrap()),
            l_whence: i16::from_le_bytes(bytes[2..4].try_into().unwrap()),
            l_start: i64::from_le_bytes(bytes[4..12].try_into().unwrap()),
            l_len: i64::from_le_bytes(bytes[12..20].try_into().unwrap()),
            l_pid: i32::from_le_bytes(bytes[20..].try_into().unwrap()),
        }
    }
}

#[cfg(target_arch = "dcpu32")]
pub fn fcntl_lock(fd: i32, command: u32, lock: &mut Flock) -> Result<(), u32> {
    let flag = if matches!(command, F_SETLKW | F_OFD_SETLKW) {
        crate::pthread::cancellation::pthread_testcancel();
        CANCELLABLE_IO
    } else {
        0
    };
    fcntl_lock_request(fd, command, lock, flag)
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub(crate) fn fcntl_lock_request(fd: i32, command: u32, lock: &mut Flock, flag: u32) -> Result<(), u32> {
    if !matches!(command, F_GETLK | F_SETLK | F_SETLKW | F_OFD_GETLK | F_OFD_SETLK | F_OFD_SETLKW) {
        return Err(EINVAL);
    }
    let request = lock.encode();
    let query = matches!(command, F_GETLK | F_OFD_GETLK);
    let mut frame = [0; LOCK_HEADER + FLOCK_BYTES];
    let transferred = restart_deferred(|| {
        frame[..4].copy_from_slice(&fd.to_le_bytes());
        frame[4..LOCK_HEADER].copy_from_slice(&command.to_le_bytes());
        frame[LOCK_HEADER..].copy_from_slice(&request);
        let size = frame.len();
        call_exchange_buffer(FILE_LOCK | flag, &mut frame, size)
    })?;
    if transferred != if query { FLOCK_BYTES } else { 0 } {
        return Err(EIO);
    }
    if query {
        *lock = Flock::decode(frame[..FLOCK_BYTES].try_into().unwrap());
    }
    Ok(())
}

pub const F_ULOCK: i32 = 0;
pub const F_LOCK: i32 = 1;
pub const F_TLOCK: i32 = 2;
pub const F_TEST: i32 = 3;

/// Apply a process-owned exclusive lock relative to the current file position.
#[cfg(target_arch = "dcpu32")]
pub fn lockf(fd: i32, function: i32, length: i64) -> Result<(), u32> {
    let command = match function {
        F_ULOCK | F_TLOCK => F_SETLK,
        F_LOCK => F_SETLKW,
        F_TEST => F_GETLK,
        _ => return Err(EINVAL),
    };
    let mut lock = Flock {
        l_type: if function == F_ULOCK { F_UNLCK } else { F_WRLCK },
        l_whence: crate::SEEK_CUR as i16, l_start: 0, l_len: length, l_pid: 0,
    };
    fcntl_lock(fd, command, &mut lock)?;
    if function == F_TEST && lock.l_type != F_UNLCK {
        Err(crate::EAGAIN)
    } else {
        Ok(())
    }
}

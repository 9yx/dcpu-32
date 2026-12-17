//! Identity of the running guest system.
pub use dcpu32_os_abi::utsname::Utsname;
#[cfg(target_arch = "dcpu32")]
use dcpu32_os_abi::utsname::SYSTEM_IDENTITY;

pub fn uname() -> Result<Utsname, u32> {
    let mut name = core::mem::MaybeUninit::new(Utsname::new([b""; 5]));
    unsafe {
        read_identity(name.as_mut_ptr())?;
        // SYSTEM_IDENTITY writes the entire record on success.
        Ok(name.assume_init())
    }
}

/// Return the configured 32-bit host ID or a stable ID derived from the node name.
pub fn gethostid() -> u32 {
    configured_hostid().unwrap_or_else(|| uname().map_or(0, |identity| {
        identity.nodename().iter().fold(2_166_136_261_u32, |hash, &byte| {
            (hash ^ u32::from(byte)).wrapping_mul(16_777_619)
        })
    }))
}

fn configured_hostid() -> Option<u32> {
    use crate::{stat::{S_IFMT, S_IFREG}, O_CLOEXEC, O_CLOFORK, O_NOFOLLOW, O_NONBLOCK, O_RDONLY};

    let fd = crate::client::open_internal(b"/etc/hostid", O_RDONLY | O_CLOEXEC | O_CLOFORK | O_NOFOLLOW | O_NONBLOCK).ok()?;
    let result = (|| {
        let stat = crate::fstat(fd).ok()?;
        if stat.st_uid != 0 || stat.st_mode & S_IFMT != S_IFREG || stat.st_mode & 0o022 != 0 || stat.st_size != 4 {
            return None;
        }
        let mut bytes = [0; 4];
        let mut used = 0;
        while used < bytes.len() {
            match crate::client::read_uncancellable(fd, &mut bytes[used..]) {
                Ok(0) => return None,
                Ok(count) => used += count,
                Err(crate::EINTR) => continue,
                Err(_) => return None,
            }
        }
        // Confirm EOF in case the file grew after fstat.
        let mut end = [0];
        loop {
            match crate::client::read_uncancellable(fd, &mut end) {
                Ok(0) => return Some(u32::from_le_bytes(bytes)),
                Err(crate::EINTR) => continue,
                _ => return None,
            }
        }
    })();
    let _ = crate::close(fd);
    result
}

/// Copy the guest's hostname, with a NUL if there is room after the name.
pub fn gethostname(output: &mut [u8]) -> Result<(), u32> {
    // The slice supplies a writable pointer and its capacity.
    unsafe { copy_hostname(output.as_mut_ptr(), output.len()) }
}

/// For nonzero length, the output must point to writable storage of that size.
pub(crate) unsafe fn copy_hostname(output: *mut u8, length: usize) -> Result<(), u32> {
    if length == 0 {
        return Ok(());
    }

    let identity = uname()?;
    let name = identity.nodename();
    let copied = name.len().min(length);
    // The destination may be uninitialized, as for a local char array in C.
    unsafe {
        output.copy_from_nonoverlapping(name.as_ptr(), copied);
        if copied < length {
            output.add(copied).write(0);
        }
    }
    Ok(())
}

/// The pointer must be writable for a full record or rejected by the kernel.
pub(crate) unsafe fn read_identity(output: *mut Utsname) -> Result<(), u32> {
    if output.is_null() { return Err(crate::EFAULT); }
    unsafe {crate::transport::call_buffer(crate::protocol::UTS_UNAME, 0, output.cast(), Utsname::BYTES)}.map(|_| ())
}

#[cfg(target_arch = "dcpu32")]
pub(crate) fn kernel_identity() -> Result<Utsname, u32> {
    let mut output = core::mem::MaybeUninit::<Utsname>::uninit();
    let reply = crate::transport::invoke(SYSTEM_IDENTITY, output.as_mut_ptr() as u32, [0; 4]);
    match (reply.status, reply.words[0]) {
        (0, _) => Ok(unsafe {output.assume_init()}),
        (_, 0) => Err(crate::EIO),
        (_, errno) => Err(errno),
    }
}

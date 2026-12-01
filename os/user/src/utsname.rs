//! Identity of the running guest system.
pub use dcpu32_os_abi::utsname::Utsname;
use dcpu32_os_abi::utsname::SYSTEM_IDENTITY;

pub fn uname() -> Result<Utsname, u32> {
    let mut name = core::mem::MaybeUninit::uninit();
    unsafe {
        read_identity(name.as_mut_ptr())?;
        // SYSTEM_IDENTITY writes the entire record on success.
        Ok(name.assume_init())
    }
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
    let reply = crate::transport::invoke(SYSTEM_IDENTITY, output as u32, [0; 4]);
    match (reply.status, reply.words[0]) {
        (0, _) => Ok(()),
        (_, 0) => Err(crate::EIO),
        (_, errno) => Err(errno),
    }
}

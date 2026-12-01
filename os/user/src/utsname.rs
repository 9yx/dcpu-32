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

/// The pointer must be writable for a full record or rejected by the kernel.
pub(crate) unsafe fn read_identity(output: *mut Utsname) -> Result<(), u32> {
    let reply = crate::transport::invoke(SYSTEM_IDENTITY, output as u32, [0; 4]);
    match (reply.status, reply.words[0]) {
        (0, _) => Ok(()),
        (_, 0) => Err(crate::EIO),
        (_, errno) => Err(errno),
    }
}

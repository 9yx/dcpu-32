//! Userspace loading of DCPU32 ELF32 shared objects.

mod elf;
#[cfg(target_arch = "dcpu32")]
mod mapping;
#[cfg(target_arch = "dcpu32")]
mod program;
#[cfg(target_arch = "dcpu32")]
pub(crate) mod registry;
#[cfg(target_arch = "dcpu32")]
pub use mapping::Library;

/// Retain a live shared object handle acquired with dlopen.
#[cfg(target_arch = "dcpu32")]
pub fn retain_handle(handle: usize) -> Result<(), u32> {
    use registry::{with_registry, Failure};

    with_registry(|registry| registry.retain(handle)).map_err(|error| match error {
        Failure::InvalidHandle => crate::EBADF,
        Failure::Full => crate::EOVERFLOW,
        Failure::Module(Error::System(error)) => error,
        _ => crate::EIO,
    })
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    InvalidImage,
    Unsupported,
    UndefinedSymbol,
    System(u32),
}

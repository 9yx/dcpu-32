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

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    InvalidImage,
    Unsupported,
    UndefinedSymbol,
    System(u32),
}

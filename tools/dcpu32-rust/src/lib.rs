//! DCPU32's static ELF linker shared by the Cargo driver and GNU-style frontend.
mod archive;
mod arguments;
mod native_link;

pub use arguments::link_args;
pub use native_link::{link_files, Input, LinkOptions};

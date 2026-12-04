//! Machine-code formats, virtual hardware and host storage for DCPU-32.
#![forbid(unsafe_code)]
pub mod assembler;
pub mod board;
mod ethernet;
mod disk;
mod entropy;
pub use dcpu32_elf as elf;
mod speaker;
pub mod user;
pub use dcpu32_hgc as hgc;
pub mod virtio_gpu;

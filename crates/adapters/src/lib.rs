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
pub mod virtio_net;
pub(crate) mod virtio;
pub mod virtio_blk;
pub mod virtio_input;
pub mod virtio_sound;
pub mod virtio_9p;

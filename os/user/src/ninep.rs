//! User-mode 9P2000.L adapters, independent of kernel IPC.

mod archive;
mod boot;
mod attributes;
mod client;
mod devices;
mod exfat;
mod font_session;
mod graphics;
mod mount;
mod placed;
mod server;
mod terminal;
mod tmp_mount;
mod tmpfs;
mod wire;

pub use archive::ArchiveExport;
pub use boot::{BootExports, BootTrees};
pub use attributes::SetAttributes;
pub use client::{Client, DirectoryBatch, Fid, Opened, Walk};
pub use devices::StandardDevices;
pub use exfat::{ExfatExport, ExfatNodes};
pub use font_session::{FontRecordHeader, FONT_CATALOG_PATH, FONT_COMMAND_BYTES, FONT_CONTROL_PATH, FONT_RECORD_BYTES};
pub use graphics::{
    FrameSink, GraphicsExport, HgcControl, HGC_FRAME_BYTES, HGC_HEIGHT, HGC_STRIDE, HGC_WIDTH, LPT1_PATH,
};
pub use mount::ArchiveMount;
pub use placed::PlacedTree;
pub use server::{Create, HandleError, Session, Tree};
pub use terminal::TerminalConnection;
pub use tmpfs::TmpExport;
pub use wire::{DirectoryEntry, Qid, StatFs, MIN_MSIZE};

const READ_PADDING: usize = wire::READ_HEADER.next_multiple_of(4) - wire::READ_HEADER;

/// Storage that aligns the data in an Rread message to a DCPU-32 word.
#[repr(C, align(4))]
pub struct ReadFrameBuffer<const N: usize> {
    padding: [u8; READ_PADDING],
    pub bytes: [u8; N],
}

impl<const N: usize> ReadFrameBuffer<N> {
    pub const ZERO: Self = Self { padding: [0; READ_PADDING], bytes: [0; N] };
}

const EXFAT_SUPER_MAGIC: u32 = 0x2011_bab0;
const USTAR_SUPER_MAGIC: u32 = u32::from_le_bytes(*b"USTA");

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_data_is_word_aligned_at_the_wire_offset() {
        let buffer = ReadFrameBuffer::<4096>::ZERO;
        assert_eq!(buffer.bytes.len(), 4096);
        assert_eq!(wire::READ_HEADER, 11);
        assert_eq!(buffer.bytes[11..].as_ptr().addr() % 4, 0);
    }
}

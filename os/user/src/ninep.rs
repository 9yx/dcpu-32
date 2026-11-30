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

const EXFAT_SUPER_MAGIC: u32 = 0x2011_bab0;
const USTAR_SUPER_MAGIC: u32 = u32::from_le_bytes(*b"USTA");

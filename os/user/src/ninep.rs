//! User-mode 9P2000.L adapters, independent of kernel IPC.

mod archive;
mod boot;
mod attributes;
mod client;
mod clipboard_control;
mod devices;
mod exfat;
mod font_session;
mod graphics;
mod message_control;
mod mount;
mod network_mount;
mod placed;
mod pty;
mod server;
mod terminal;
mod viewer_control;
mod tmp_mount;
mod tmpfs;
mod wire;

pub use archive::ArchiveExport;
pub use boot::{BootExports, BootTrees};
pub use attributes::SetAttributes;
pub use client::{Client, DirectoryBatch, Fid, Opened, Walk};
pub use clipboard_control::{
    ClipboardCommand, CLIPBOARD_EMPTY_BYTES, CLIPBOARD_EMPTY_FINISH, CLIPBOARD_EMPTY_START, CLIPBOARD_INFO_BYTES,
    CLIPBOARD_INFO_PATH, CLIPBOARD_NATIVE_PATH, CLIPBOARD_PATH, CLIPBOARD_RENDER_BYTES, CLIPBOARD_RENDER_REQUEST,
};
pub use crate::clipboard::ClipboardOwner;
pub use viewer_control::{CLIPBOARD_VIEWER_BYTES, CLIPBOARD_VIEWER_PATH, CLIPBOARD_VIEWER_SET_REPLY_BYTES, CLIPBOARD_VIEWER_SET_SYNC};
pub use devices::{EntropySource, StandardDevices};
pub use exfat::{ExfatExport, ExfatNodes};
pub use font_session::{FontRecordHeader, FONT_CATALOG_PATH, FONT_COMMAND_BYTES, FONT_CONTROL_PATH, FONT_RECORD_BYTES};
pub use graphics::{
    FrameSink, GraphicsExport, HgcControl, HGC_FRAME_BYTES, HGC_HEIGHT, HGC_STRIDE, HGC_WIDTH, LPT1_PATH, USER_WINDOW_PATH,
    USER_EVENT_PATH,
};
pub use crate::session_messages::{PostedSessionMessage, SessionMessage, POSTED_USER_MESSAGE_BYTES, USER_MESSAGE_BYTES};
pub use crate::session_calls::{
    USER_SEND_PATH, USER_CALL_BYTES, USER_REPLY_BYTES, USER_RESULT_BYTES, USER_VIEWER_REMOVE_BYTES, USER_VIEWER_SEND_BYTES,
    USER_WINDOW_RELEASE, USER_WINDOW_RELEASE_BYTES,
};
pub use message_control::{clipboard_name_request, MESSAGE_CONTROL_PATH};
pub use crate::message_atoms::{FIRST_CLIPBOARD_NAME, MESSAGE_NAME_MAX};
pub use mount::ArchiveMount;
pub use network_mount::NetworkMount;
pub use crate::pty::PtyId;
pub use placed::PlacedTree;
pub use pty::{PtyExport, PtyNode};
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

/// Boot archive IPC storage. A frame crosses at most two guest pages.
#[repr(C, align(4096))]
pub struct ArchiveFrame(pub ReadFrameBuffer<{ dcpu32_os_abi::ARCHIVE_FRAME_MAX }>);

impl ArchiveFrame {
    pub const ZERO: Self = Self(ReadFrameBuffer::ZERO);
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

    #[test]
    fn large_archive_frames_fit_two_pages_and_keep_payloads_aligned() {
        let buffer = ArchiveFrame::ZERO;
        let bytes = &buffer.0.bytes;
        let page = dcpu32_os_abi::vm::PAGE_SIZE as usize;
        let offset = bytes.as_ptr().addr() % page;
        assert!(offset + bytes.len() <= 2 * page);
        assert_eq!(bytes[11..].as_ptr().addr() % 4, 0);
        assert_eq!(bytes[23..].as_ptr().addr() % 4, 0);
    }
}

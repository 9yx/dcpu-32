//! User-mode 9P2000.L adapters, independent of kernel IPC.

mod archive;
mod boot;
mod attributes;
mod client;
#[cfg(feature = "graphics")]
mod clipboard_control;
mod devices;
pub(crate) use devices::TYPED_RAM_QID;
#[cfg(feature = "exfat")]
mod exfat;
#[cfg(feature = "graphics")]
mod font_session;
#[cfg(feature = "graphics")]
mod gre_segments;
mod sysmem;
#[cfg(feature = "graphics")]
mod child_layers;
#[cfg(feature = "graphics")]
mod graphics;
#[cfg(feature = "graphics")]
pub use child_layers::{
    ChildLayers, USER_CHILD_LAYER_HEADER_BYTES, USER_CHILD_LAYER_MASKED,
    USER_CHILD_LAYER_MASKED_HEADER_BYTES,
};
#[cfg(feature = "graphics")]
mod message_control;
mod mount;
mod network_mount;
mod placed;
mod pty;
mod server;
mod terminal;
#[cfg(feature = "graphics")]
mod viewer_control;
mod tmp_mount;
mod tmpfs;
mod wire;
#[cfg(feature = "graphics")]
mod window_find;

pub use archive::ArchiveExport;
/// Decode only the authoritative proc export's generation-tagged process-directory QID.
pub(crate) fn proc_mount_owner(stat: crate::stat::Stat, link: bool) -> Option<u32> {
    let (tag, mode) = if link {(1<<44,crate::stat::S_IFLNK)} else {(1<<45,crate::stat::S_IFREG)};
    proc_namespace_owner(stat, tag, mode)
}

pub(crate) fn proc_net_owner(stat: crate::stat::Stat, link: bool) -> Option<u32> {
    let (tag, mode) = if link {(1<<46,crate::stat::S_IFLNK)} else {(1<<47,crate::stat::S_IFREG)};
    proc_namespace_owner(stat, tag, mode)
}

pub(crate) fn proc_kernel_namespace(stat: crate::stat::Stat) -> Option<(u32, u32)> {
    if stat.st_dev != boot::PROC_DEVICE || stat.st_mode & crate::stat::S_IFMT != crate::stat::S_IFREG { return None; }
    let kind = match stat.st_ino & !u64::from(u32::MAX) {
        boot::PID_NAMESPACE_INODE => crate::linux_process::CLONE_NEWPID,
        boot::USER_NAMESPACE_INODE => crate::linux_process::CLONE_NEWUSER,
        _ => return None,
    };
    Some((kind, stat.st_ino as u32))
}

pub(crate) fn proc_uts_owner(stat: crate::stat::Stat, link:bool) -> Option<u32> {
    let (tag, mode) = if link {(1<<39,crate::stat::S_IFLNK)} else {(1<<40,crate::stat::S_IFREG)};
    proc_namespace_owner(stat, tag, mode)
}

fn proc_namespace_owner(stat: crate::stat::Stat, tag:u64, mode:u32) -> Option<u32> {
    if stat.st_dev!=boot::PROC_DEVICE || stat.st_mode & crate::stat::S_IFMT!=mode || stat.st_ino & !u64::from(u32::MAX)!=(boot::PROC_QID|tag) {return None;}
    let pid=stat.st_ino as u32;
    dcpu32_os_abi::task_slot(pid).map(|_|pid)
}

pub(crate) fn proc_maps_file(stat: crate::stat::Stat) -> bool {
    stat.st_dev == boot::PROC_DEVICE && stat.st_mode & crate::stat::S_IFMT == crate::stat::S_IFREG
        && stat.st_ino >> 32 == (boot::PROC_QID | 1u64 << 36) >> 32
}

pub(crate) fn proc_fd_dir(stat:crate::stat::Stat)->Option<u32> {
    (stat.st_dev==boot::PROC_DEVICE && stat.st_mode & crate::stat::S_IFMT==crate::stat::S_IFDIR
     && stat.st_ino>>32==(boot::PROC_QID|1u64<<41)>>32).then_some(stat.st_ino as u32)
}
pub(crate) fn proc_magic(stat:crate::stat::Stat)->Option<(u32,Option<usize>)> {
    if stat.st_dev!=boot::PROC_DEVICE || stat.st_mode&crate::stat::S_IFMT!=crate::stat::S_IFLNK{return None}
    let tag=stat.st_ino>>32;
    if tag==(boot::PROC_QID|1u64<<43)>>32 {Some((stat.st_ino as u32,None))}
    else if tag & !31 == (boot::PROC_QID|1u64<<42)>>32 {Some((stat.st_ino as u32,Some((tag&31)as usize)))}
    else {None}
}

pub(crate) fn proc_directory_pid(stat: crate::stat::Stat) -> Option<u32> {
    if stat.st_dev != boot::PROC_DEVICE || stat.st_mode & crate::stat::S_IFMT != crate::stat::S_IFDIR {
        return None;
    }
    let member = stat.st_ino.checked_sub(boot::PROC_QID)?;
    if member & 1 != 0 { return None; }
    let pid = u32::try_from(member >> 1).ok()?;
    dcpu32_os_abi::task_slot(pid).map(|_| pid)
}

pub use boot::{BootExports, BootTrees, HostNodes, HostShare, ProcMapFile};
pub use attributes::SetAttributes;
pub use client::{Client, DirectoryBatch, Fid, Opened, Walk};
#[cfg(feature = "graphics")]
pub use clipboard_control::{
    ClipboardCommand, CLIPBOARD_EMPTY_BYTES, CLIPBOARD_EMPTY_FINISH, CLIPBOARD_EMPTY_START, CLIPBOARD_INFO_BYTES,
    CLIPBOARD_INFO_PATH, CLIPBOARD_NATIVE_PATH, CLIPBOARD_PATH, CLIPBOARD_RENDER_BYTES, CLIPBOARD_RENDER_REQUEST,
};
#[cfg(feature = "graphics")]
pub use crate::clipboard::{ClipboardOwner, CF_OWNERDISPLAY};
#[cfg(feature = "graphics")]
pub use viewer_control::{
    CLIPBOARD_VIEWER_BYTES, CLIPBOARD_VIEWER_PATH, CLIPBOARD_VIEWER_SET_REPLY_BYTES, CLIPBOARD_VIEWER_SET_SYNC,
    CLIPBOARD_VIEWER_SUCCESSOR,
};
pub use devices::{EntropySource, StandardDevices, TYPED_RAM_BYTES};
#[cfg(feature = "exfat")]
pub use exfat::{ExfatExport, ExfatNodes};
#[cfg(feature = "graphics")]
pub use gre_segments::{
    GRE_SEGMENT_ALLOCATE, GRE_SEGMENT_CONTROL_PATH, GRE_SEGMENT_DIRECTORY_PATH, GRE_SEGMENT_GRANT, GRE_SEGMENT_FLUSH,
};
#[cfg(feature = "graphics")]
pub use font_session::{FontRecordHeader, FONT_CATALOG_PATH, FONT_COMMAND_BYTES, FONT_CONTROL_PATH, FONT_RECORD_BYTES, GPI_FONT_CATALOG_PATH, GPI_FONT_CONTROL_PATH, GPI_FONT_REFERENCE_PATH};
/// Publish regions of a Sysmem allocation using the board display adapter.
pub trait ColorScanout {
    fn present(&mut self, layout: crate::sysmem::Layout, rect: [u32; 4]) -> Result<(), u32>;
    fn supports_overlay_move(&self) -> bool { false }
    /// Upload an XRGB8888 overlay source and show it, or hide the plane when
    /// `source` is `None`.
    fn overlay(
        &mut self,
        _plane: u32,
        _source: Option<(&crate::SharedRam, crate::sysmem::Layout, u32)>,
        _src: [u32; 4],
        _dst: [i32; 2],
        _size: [u32; 2],
        _opacity: u8,
    ) -> Result<(), u32> {
        Err(crate::ENOTSUP)
    }
    fn move_overlay(&mut self, _plane: u32, _origin: [i32; 2]) -> Result<(), u32> {
        Err(crate::ENOTSUP)
    }
    fn release(&mut self);
}

#[cfg(feature = "graphics")]
pub use graphics::{
    USER_LAYOUT_COUNTS_PATH,
    USER_SYSTEM_MENU_FLAGS_PATH,
    USER_SYSTEM_MENU_ITEMS_PATH,
    USER_SYSTEM_MENU_COMMANDS_PATH,
    USER_SYSTEM_MENU_REMOVE,
    USER_SYSTEM_MENU_MAX_WRITE,
    USER_SYSTEM_MENU_MAX_PAYLOAD,
    USER_SYSTEM_MENU_UPLOAD,
    FrameSink, GraphicsExport, HgcControl, HGC_FRAME_BYTES, HGC_HEIGHT, HGC_STRIDE, HGC_WIDTH, LPT1_CONTROL_PATH, LPT1_PATH, USER_WINDOW_PATH,
    OEM_MESSAGE_BEEP, SPEAKER_PATH,
    USER_CARET_BLINK_BYTES, USER_CARET_BLINK_PATH, USER_CARET_PATH,
    USER_TIMER_CLOCK_BYTES, USER_TIMER_CLOCK_PATH,
    USER_TIMER_CONTROL_PATH, USER_TIMER_MISSING, USER_TIMER_UPDATE_BYTES,
    USER_CAPTURE_PATH, USER_DOUBLE_CLICK_PATH, USER_MOUSE_SWAP_PATH, USER_EVENT_PATH, USER_FOCUS_PATH, USER_SYSTEM_MODAL_PATH, USER_SYSTEM_MODAL_REPLACE_BYTES, USER_SYSTEM_MODAL_TRANSFER_BYTES, USER_POINTER_MOVE, USER_POINTER_PATH, USER_TOP_LEVEL_NAMED, USER_TOP_LEVEL_NAMED_RECORD_BYTES, USER_TOP_LEVEL_PATH,
    USER_TOP_LEVEL_RAISE, USER_TOP_LEVEL_SNAPSHOT_BYTES,
    USER_TOP_LEVEL_TILE_ORIGINS, USER_TOP_LEVEL_TILE, USER_TOP_LEVEL_BOUNDS, USER_TOP_LEVEL_BOUNDS_BYTES, USER_TOP_LEVEL_CUSTOM_TEXT, USER_TOP_LEVEL_TEXT, USER_TOP_LEVEL_TEXT_RECORD_BYTES,
};
pub(crate) const USER_EVENT_RDEV: u32 = 3;
pub(crate) const USER_SEND_RDEV: u32 = 4;
pub(crate) const USER_KEYBOARD_RDEV: u32 = 5;
pub(crate) const USER_CAPTURE_RDEV: u32 = 7;
pub(crate) const USER_CARET_BLINK_RDEV: u32 = 6;
pub(crate) const PM_QUEUE_RDEV: u32 = 8;
pub mod pm_desktop;
#[cfg(feature = "graphics")]
pub mod pm_queue;
#[cfg(feature = "graphics")]
pub mod pm_window_dc;
#[cfg(feature = "graphics")]
pub use crate::session_timers::{USER_APPLICATION_TIMER_SLOTS, USER_TIMER_SLOTS};
#[cfg(feature = "graphics")]
pub use crate::session_windows::{USER_CLASS_RECORD_BYTES, USER_CLASS_SNAPSHOT_CLEAR, USER_CLASS_SNAPSHOT_LIMIT, USER_WINDOW_CAPTION_BYTES, USER_WINDOW_CLASS_BYTES};
#[cfg(feature = "graphics")]
pub use window_find::{
    USER_WINDOW_FIND_CANDIDATES, USER_WINDOW_FIND_LONG_CLASS, USER_WINDOW_FIND_OEM_CLASS, USER_WINDOW_FIND_POINT, USER_WINDOW_CANDIDATE_BYTES, USER_WINDOW_FIND_PATH,
    USER_WINDOW_FIND_REPLY_BYTES, USER_WINDOW_NAME_WILDCARD,
};
#[cfg(feature = "graphics")]
pub use crate::session_input::{SessionInput, SessionKey, SessionPointer, SESSION_KEY_BYTES, USER_INPUT_PATH, USER_KEYBOARD_PATH, USER_KEYBOARD_STATE_PATH};
#[cfg(feature = "graphics")]
pub use crate::session_messages::{PostedSessionMessage, SessionControlSource, SessionMessage, SessionMessageStamp, POSTED_USER_MESSAGE_BYTES, USER_CONTROL_COMMAND, USER_POST_CONTROL_SOURCE_BYTES, USER_MESSAGE_BYTES, USER_POST_QUEUE_BYTES, USER_POST_QUEUE_RESERVE};
#[cfg(feature = "graphics")]
pub use crate::session_calls::{
    USER_SEND_PATH, USER_CALL_BYTES, USER_CLIPBOARD_NAME_MAX, USER_CLIPBOARD_PAINT_MAX,
    USER_CLIPBOARD_PAINT_RESULT_BYTES, USER_CLIPBOARD_RECT_BYTES, USER_CLIPBOARD_SCROLL_BYTES,
    USER_CLIPBOARD_SIZE_BYTES, USER_REPLY_BYTES, USER_RESULT_BYTES,
    USER_VIEWER_REMOVE_BYTES, USER_VIEWER_SEND_BYTES,
    USER_CLIENT_TO_SCREEN, USER_ENABLE_WINDOW, USER_SUSPEND_DIALOG_OWNER, USER_RESTORE_DIALOG_OWNER, USER_RECOVER_DIALOG_OWNER, USER_PREPARE_DIALOG_OWNER, USER_GET_CLASS_NAME, USER_GET_WINDOW_TEXT, USER_GET_WINDOW_TEXT_LENGTH,
    USER_CLIENT_RECT_SCREEN, USER_QUERY_CLIENT_RECT, USER_QUERY_EDIT_RECT, USER_GET_EDIT_LINE, USER_GET_EDIT_SELECTION, USER_GET_LISTBOX_TEXT, USER_REPLACE_EDIT_SELECTION, USER_SET_EDIT_RECT, USER_SET_EDIT_REDRAW, USER_SET_EDIT_SELECTION, USER_SET_WINDOW_TEXT, USER_SET_WINDOW_TEXT_PREFIX, USER_SCROLL_EDIT, USER_SCROLL_EDIT_VERTICAL,
    USER_PARENT_CLIENT_CHANGED, USER_CLIENT_BOUNDS_UPDATE, USER_CHILD_POINTER_BOUNDS_UPDATE, USER_CHILD_RAISE, USER_CLIENT_BOUNDS_RECORD_BYTES,
    USER_BASE_COVERAGE, USER_BASE_COVERAGE_LIMIT, USER_POINTER_REPLY,
    USER_POPUP_OWNER_UPDATE, USER_POPUP_OWNER_VISIBILITY, USER_POPUP_OWNER_OPENED, USER_POPUP_OWNER_CLOSED, USER_WINDOW_RELATION_UPDATE,
    USER_SIZE_BOX_COMMAND,
    USER_DESTROY_ORPHANED_CHILD, USER_QUERY_FOREIGN_CHILD, USER_QUERY_SESSION_ANCESTOR, USER_QUERY_WINDOW_AT_POINT, USER_QUERY_WINDOW_CHILD, USER_QUERY_WINDOW_ENABLED,
    USER_QUERY_CHILDREN, USER_QUERY_WINDOW_EXISTS, USER_QUERY_WINDOW_PARENT, USER_PARENT_IDENTITY, USER_QUERY_WINDOW_RECT, USER_QUERY_WINDOW_VISIBILITY, USER_REFRESH_WINDOW_TREE, USER_QUERY_REFRESH_ROOT,
    USER_UPDATE_WINDOW, USER_UPDATE_FLAGS, USER_UPDATE_VALIDATE, USER_UPDATE_FRAME, USER_UPDATE_ERASE,
    USER_SCREEN_TO_CLIENT, USER_ADD_LISTBOX_STRING, USER_INSERT_LISTBOX_STRING, USER_SELECT_LISTBOX_STRING, USER_CHILD_SLOTS, USER_WINDOW_RECT_BYTES, USER_WINDOW_TEXT_BYTES,
    USER_WINDOW_RELEASE, USER_WINDOW_RELEASE_BYTES, USER_MODAL_WINDOW_RELEASE_BYTES,
};
#[cfg(feature = "graphics")]
pub use crate::session_windows::USER_SESSION_WINDOW_LIMIT;
#[cfg(feature = "graphics")]
pub use message_control::{clipboard_name_request, MESSAGE_CONTROL_PATH, PROPERTY_ATOM_LOOKUP_PREFIX};
#[cfg(feature = "graphics")]
pub use crate::message_atoms::{FIRST_CLIPBOARD_NAME, MESSAGE_NAME_MAX};
pub use mount::ArchiveMount;
pub use network_mount::{NetworkMount, NetworkNamespaces};
pub use crate::pty::PtyId;
pub use placed::PlacedTree;
pub use pty::{PtyExport, PtyNode};
pub use server::{Connection, Create, HandleError, Session, Tree};
pub use terminal::TerminalConnection;
pub use tmpfs::TmpExport;
pub(crate) fn host_export_inode(dev: u32, inode: u64) -> bool {
    dev == boot::HOST_DEVICE && inode & boot::HOST_QID != 0 && inode != boot::HOST_QID * 2 - 1
}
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

#[cfg(feature = "graphics")]
pub use crate::session_windows::{USER_PROPERTY_ATOM_PROCESS_LIMIT, USER_PROPERTY_ATOM_UPDATE};

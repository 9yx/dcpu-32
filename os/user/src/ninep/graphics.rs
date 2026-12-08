//! The framebuffer export, independent of MMIO and kernel transport.

extern crate alloc;

use core::num::NonZeroU32;
mod pointer;
mod hit_test;
mod planes;
mod track;
use hit_test::{PointerHitTest, PointerRoute};
use pointer::{DesktopPointer, PointerOverlay};
use dcpu32_gdi::Rect;

use super::{
    clipboard_control::{
        ClipboardControl, CLIPBOARD_EMPTY_BYTES, CLIPBOARD_EMPTY_FINISH, CLIPBOARD_EMPTY_START,
        CLIPBOARD_RENDER_BYTES, CLIPBOARD_RENDER_REQUEST,
    },
    devices::{decimal_id, DeviceNode}, font_session::FontSession, gre_segments::GreSegments, message_control::MessageControl,
    viewer_control::{chain_change, ViewerControl},
    window_find::WindowFind,
    pm_queue, DirectoryEntry, Qid, StandardDevices, Tree, PM_QUEUE_RDEV, USER_CAPTURE_RDEV, USER_CARET_BLINK_RDEV,
    USER_EVENT_RDEV, USER_KEYBOARD_RDEV, USER_SEND_RDEV,
};
use crate::{
    session_windows::cursor::{self, Cursor, CursorShape},
    clipboard::{
        pm_format, pm_only, pm_storage_format, ClipboardOwner, WM_ASKCBFORMATNAME, WM_CHANGECBCHAIN, WM_DESTROYCLIPBOARD, WM_DRAWCLIPBOARD,
        WM_HSCROLLCLIPBOARD, WM_PAINTCLIPBOARD, WM_RENDERFORMAT, WM_SIZECLIPBOARD, WM_VSCROLLCLIPBOARD,
    },
    dirent::DT_CHR,
    session_calls::{
        CallResult, SessionCalls, CALL_SLOTS, USER_CALL_BYTES, USER_CLIPBOARD_NAME_MAX, USER_CLIPBOARD_PAINT_MAX,
        USER_CLIPBOARD_PAINT_RESULT_BYTES, USER_CLIPBOARD_RECT_BYTES, USER_CLIPBOARD_SCROLL_BYTES,
        USER_CLIPBOARD_SIZE_BYTES, USER_REPLY_BYTES, USER_RESULT_BYTES,
        USER_CLIENT_TO_SCREEN, USER_ENABLE_WINDOW, USER_SUSPEND_DIALOG_OWNER, USER_RESTORE_DIALOG_OWNER, USER_PREPARE_DIALOG_OWNER, USER_GET_CLASS_NAME, USER_GET_EDIT_LINE, USER_GET_LISTBOX_TEXT, USER_GET_WINDOW_TEXT, USER_GET_WINDOW_TEXT_LENGTH,
        USER_BASE_COVERAGE, USER_CHILD_POINTER_BOUNDS_UPDATE, USER_CHILD_RAISE, USER_CLIENT_BOUNDS_UPDATE, USER_POINTER_REPLY, USER_WINDOW_RECT_BYTES, USER_CLIENT_RECT_SCREEN, USER_QUERY_CLIENT_RECT, USER_QUERY_EDIT_RECT, USER_GET_EDIT_SELECTION, USER_SET_EDIT_RECT, USER_SET_EDIT_SELECTION, USER_SET_WINDOW_TEXT_PREFIX,
        USER_QUERY_FOREIGN_CHILD, USER_QUERY_SESSION_ANCESTOR, USER_QUERY_WINDOW_AT_POINT, USER_QUERY_WINDOW_CHILD, USER_QUERY_WINDOW_ENABLED,
        USER_QUERY_CHILDREN, USER_QUERY_WINDOW_EXISTS, USER_QUERY_WINDOW_PARENT, USER_PARENT_IDENTITY, USER_QUERY_WINDOW_RECT, USER_QUERY_WINDOW_VISIBILITY, USER_REFRESH_WINDOW_TREE, USER_QUERY_REFRESH_ROOT,
        USER_UPDATE_WINDOW, USER_UPDATE_FLAGS,
        USER_SCREEN_TO_CLIENT, USER_SCROLL_EDIT, USER_SCROLL_EDIT_VERTICAL, USER_SET_EDIT_REDRAW, USER_VIEWER_REMOVE_BYTES,
        USER_VIEWER_SEND_BYTES, USER_WINDOW_RELEASE,
        USER_WINDOW_RELEASE_BYTES, USER_MODAL_WINDOW_RELEASE_BYTES, USER_WINDOW_TEXT_BYTES,
    },
    session_input::{pm_key_params, PhysicalKeyboard, PointerAttempts, SessionDeviceInput, SessionInput, SessionKey, SessionPointer, NO_POINTER_ATTEMPTS, SESSION_KEY_BYTES},
    session_messages::{SessionControlSource, SessionMessage, SessionMessageStamp, SessionMessages, USER_POST_CONTROL_SOURCE_BYTES, USER_POST_QUEUE_BYTES, USER_POST_QUEUE_RESERVE, USER_MESSAGE_BYTES},
    session_timers::{SessionTimers, TimerOwner, USER_TIMER_SLOTS},
    session_windows::{atoms::{SessionAtoms, SYSTEM_TABLE}, settings::{SystemColors, SystemValues}, PmWindowSpec, SessionWindows, TopLevelUpdate, WindowLabels, HWND_THREADCAPTURE, MAX_WINDOWS, PM_HWND, USER_CLASS_SNAPSHOT_CLEAR, USER_WINDOW_CAPTION_BYTES, USER_WINDOW_CLASS_BYTES},
    stat::{Stat, S_IFCHR},
    EACCES, EAGAIN, EBADF, EBUSY, EINVAL, ENOENT, ENOSPC, ENOTDIR, EPERM, O_RDONLY, O_RDWR, O_WRONLY,
};

pub const HGC_WIDTH: usize = 720;
pub const HGC_HEIGHT: usize = 348;
pub const HGC_STRIDE: usize = HGC_WIDTH / 8;
pub const HGC_FRAME_BYTES: usize = HGC_STRIDE * HGC_HEIGHT;
use super::child_layers::ChildLayers;
pub const LPT1_CONTROL_PATH: &[u8] = b"/dev/lpt1ctl";
pub const LPT1_PATH: &[u8] = b"/dev/lpt1";
pub const SPEAKER_PATH: &[u8] = b"/dev/speaker";
/// The two SOUND.17 speaker words encode duration in milliseconds and PIT divisor.
pub const OEM_MESSAGE_BEEP: [u32; 2] = [(33 << 16) | 0x0533, (47 << 16) | 0x0633];
pub const USER_WINDOW_PATH: &[u8] = b"/dev/userwindow";
pub const USER_TOP_LEVEL_PATH: &[u8] = b"/dev/usertoplevel";
pub const USER_LAYOUT_COUNTS_PATH: &[u8] = b"/dev/userlayout";
pub const USER_SYSTEM_MENU_FLAGS_PATH: &[u8] = b"/dev/usermenuflags";
pub const USER_SYSTEM_MENU_ITEMS_PATH: &[u8] = b"/dev/usermenuitems";
pub const USER_SYSTEM_MENU_COMMANDS_PATH: &[u8] = b"/dev/usermenucommands";
pub const USER_SYSTEM_MENU_MAX_WRITE: usize = dcpu32_os_abi::IO_BUFFER_MAX - 23;
pub const USER_SYSTEM_MENU_MAX_PAYLOAD: usize = 64 * 1024;
pub const USER_SYSTEM_MENU_UPLOAD: u8 = 0x80;
const SYSTEM_MENU_MAX_REQUEST: usize = USER_SYSTEM_MENU_MAX_PAYLOAD + 24 + 96;
const SYSTEM_MENU_UPLOAD_HEADER: usize = 5;
pub const USER_SYSTEM_MENU_REMOVE: u32 = 1 << 31;
const SYSTEM_MENU_FLAG_COUNT: usize = 6;
const SYSTEM_MENU_FLAG_MASK: u32 = 0xeb;
const SYSTEM_MENU_LABEL_BYTES: usize = 96;

const SYSTEM_MENU_MAX_ITEMS: usize = 24;
const SYSTEM_MENU_ORDER_RECORD_BYTES: usize = 110;
const SYSTEM_MENU_ORDER_END: u32 = u32::MAX;

#[derive(Clone, Copy)]
struct InsertedSystemMenuItem {
    flags: u32,
    kind: [u8; 5],
    label: [u8; SYSTEM_MENU_LABEL_BYTES],
    label_len: u8,
}

#[derive(Clone, Copy)]
struct SystemMenuOrderEntry {
    id: u32,
    item: Option<InsertedSystemMenuItem>,
}

struct SystemMenuPayload {
    id: u32,
    bytes: crate::SharedRam,
}

impl Drop for SystemMenuPayload {
    fn drop(&mut self) {
        let _ = self.bytes.release();
    }
}

struct SystemMenuUpload {
    request: crate::SharedRam,
    written: usize,
}

impl Drop for SystemMenuUpload {
    fn drop(&mut self) {
        let _ = self.request.release();
    }
}

struct SystemMenuOrder {
    entries: [[Option<SystemMenuOrderEntry>; SYSTEM_MENU_MAX_ITEMS]; 2],
    payloads: [Option<SystemMenuPayload>; 2 * SYSTEM_MENU_MAX_ITEMS],
    allocate_payload: Option<fn(usize) -> Result<crate::SharedRam, u32>>,
    next_id: u32,
}

impl SystemMenuOrder {
    const fn new() -> Self {
        let mut entries = [[None; SYSTEM_MENU_MAX_ITEMS]; 2];
        let mut index = 0;
        while index < SYSTEM_MENU_FLAG_COUNT {
            let child = index == SYSTEM_MENU_FLAG_COUNT - 1;
            entries[child as usize][if child { 0 } else { index }] =
                Some(SystemMenuOrderEntry { id: index as u32, item: None });
            index += 1;
        }
        Self {
            entries,
            payloads: [const { None }; 2 * SYSTEM_MENU_MAX_ITEMS],
            allocate_payload: None,
            next_id: SYSTEM_MENU_FLAG_COUNT as u32,
        }
    }

    fn remove_at(entries: &mut [Option<SystemMenuOrderEntry>; SYSTEM_MENU_MAX_ITEMS], index: usize) {
        entries.copy_within(index + 1.., index);
        entries[SYSTEM_MENU_MAX_ITEMS - 1] = None;
    }

    fn remove_builtin(&mut self, slot: usize) {
        let child = slot == SYSTEM_MENU_FLAG_COUNT - 1;
        let entries = &mut self.entries[usize::from(child)];
        if let Some(index) = entries.iter().position(|entry| entry.is_some_and(|entry| entry.id == slot as u32)) {
            Self::remove_at(entries, index);
        }
    }

    fn clear(&mut self) {
        let mut defaults = Self::new();
        defaults.allocate_payload = self.allocate_payload;
        defaults.next_id = self.next_id;
        *self = defaults;
    }

    fn payload(&self, id: u32) -> Option<&crate::SharedRam> {
        self.payloads.iter().flatten().find(|payload| payload.id == id).map(|payload| &payload.bytes)
    }

    fn edit(
        &mut self, child: bool, bytes: &[u8], builtin: Option<InsertedSystemMenuItem>,
    ) -> Result<((u32, u32), Option<InsertedSystemMenuItem>), u32> {
        let (header, payload) = bytes.split_at_checked(5).ok_or(EINVAL)?;
        let id = u32::from_le_bytes(header[1..].try_into().unwrap());
        let entries = &mut self.entries[usize::from(child)];
        let matching = entries.iter().position(|entry| entry.is_some_and(|entry| entry.id == id));
        if header[0] == 1 && payload.is_empty() {
            let index = matching.ok_or(ENOENT)?;
            if id < SYSTEM_MENU_FLAG_COUNT as u32 {
                return Err(EINVAL);
            }
            let item = entries[index].and_then(|entry| entry.item);
            Self::remove_at(entries, index);
            if let Some(item) = item {
                Self::remove_payload(&mut self.payloads, item.kind);
            }
            return Ok(((id, 0), None));
        }
        if header[0] == 2 {
            let &[a, b, c, d, e, f, g, h] = payload else { return Err(EINVAL) };
            let previous = u32::from_le_bytes([a, b, c, d]);
            let next = u32::from_le_bytes([e, f, g, h]);
            if (previous | next) & !SYSTEM_MENU_FLAG_MASK != 0 {
                return Err(EINVAL);
            }
            let item = entries[matching.ok_or(ENOENT)?].as_mut()
                .and_then(|entry| entry.item.as_mut()).ok_or(EINVAL)?;
            if item.flags != previous {
                return Err(crate::EAGAIN);
            }
            item.flags = next;
            return Ok(((id, 0), None));
        }
        let (expected, payload) = match header[0] {
            0 => (None, payload),
            3 => {
                let (expected, payload) = payload.split_at_checked(9).ok_or(EINVAL)?;
                (Some(expected), payload)
            }
            _ => return Err(EINVAL),
        };
        let (fields, payload) = payload.split_at_checked(9).ok_or(EINVAL)?;
        let flags = u32::from_le_bytes(fields[..4].try_into().unwrap());
        let mut kind: [u8; 5] = fields[4..].try_into().unwrap();
        let (label, data) = if matches!(kind, [4..=6, 0, 0, 0, 0]) {
            let (&len, rest) = payload.split_first().ok_or(EINVAL)?;
            let (label, data) = rest.split_at_checked(usize::from(len)).ok_or(EINVAL)?;
            validate_system_menu_payload(kind[0], label, data)?;
            (label, Some(data))
        } else {
            let (tag, _) = decode_system_menu_command(&kind)?.ok_or(EINVAL)?;
            if matches!(tag, 2 | 3) && (flags != 2 || !payload.is_empty()) {
                return Err(EINVAL);
            }
            (payload, None)
        };
        if flags & !SYSTEM_MENU_FLAG_MASK != 0 || label.len() > SYSTEM_MENU_LABEL_BYTES || label.contains(&0) {
            return Err(EINVAL);
        }
        let len = entries.iter().position(Option::is_none).unwrap_or(entries.len());
        let (position, old) = if let Some(expected) = expected {
            let position = matching.ok_or(ENOENT)?;
            let old = entries[position].and_then(|entry| entry.item).or(builtin).ok_or(EINVAL)?;
            if old.flags.to_le_bytes() != expected[..4] || old.kind != expected[4..] {
                return Err(crate::EAGAIN);
            }
            (position, Some(old))
        } else {
            let position = if id == SYSTEM_MENU_ORDER_END { len } else { matching.ok_or(ENOENT)? };
            if len == SYSTEM_MENU_MAX_ITEMS || self.next_id == SYSTEM_MENU_ORDER_END {
                return Err(ENOSPC);
            }
            (position, None)
        };

        // Create the new immutable payload before retiring the old one.
        let mut next = self.next_id;
        let entry_id = if old.is_some() {
            id
        } else {
            next += 1;
            self.next_id
        };
        let published_payload = if let Some(packet) = data {
            let payload_id = next;
            next = next.checked_add(1).ok_or(ENOSPC)?;
            let replacement_slot = old.and_then(|item| Self::payload_slot(&self.payloads, item.kind));
            let slot = replacement_slot.or_else(|| self.payloads.iter().position(Option::is_none)).ok_or(ENOSPC)?;
            let ram = self.allocate_payload.ok_or(crate::ENOTSUP)?(packet.len())?;
            ram.write(0, packet);
            self.payloads[slot] = Some(SystemMenuPayload { id: payload_id, bytes: ram });
            kind[1..].copy_from_slice(&payload_id.to_le_bytes());
            payload_id
        } else {
            if let Some(item) = old {
                Self::remove_payload(&mut self.payloads, item.kind);
            }
            0
        };

        let mut name = [0; SYSTEM_MENU_LABEL_BYTES];
        name[..label.len()].copy_from_slice(label);
        let replacement = InsertedSystemMenuItem { flags, kind, label: name, label_len: label.len() as u8 };
        if old.is_none() {
            entries.copy_within(position..len, position + 1);
        }
        let builtin = if builtin.is_some() && old.is_some() {
            Some(replacement)
        } else {
            entries[position] = Some(SystemMenuOrderEntry { id: entry_id, item: Some(replacement) });
            None
        };
        self.next_id = next;
        Ok(((entry_id, published_payload), builtin))
    }

    fn payload_slot(payloads: &[Option<SystemMenuPayload>], kind: [u8; 5]) -> Option<usize> {
        let [tag, a, b, c, d] = kind;
        let id = u32::from_le_bytes([a, b, c, d]);
        if !matches!(tag, 4..=6) {
            return None;
        }
        payloads.iter().position(|payload| payload.as_ref().is_some_and(|payload| payload.id == id))
    }

    fn remove_payload(payloads: &mut [Option<SystemMenuPayload>], kind: [u8; 5]) {
        if let Some(slot) = Self::payload_slot(payloads, kind) {
            payloads[slot] = None;
        }
    }

}


fn validate_system_menu_payload(tag: u8, label: &[u8], data: &[u8]) -> Result<(), u32> {
    if data.is_empty() || data.len() > USER_SYSTEM_MENU_MAX_PAYLOAD {
        return Err(EINVAL);
    }
    if tag == 4 {
        return Ok(());
    }
    if !label.is_empty() {
        return Err(EINVAL);
    }
    let (header, bytes) = data.split_first_chunk::<4>().ok_or(EINVAL)?;
    let bitmap = if tag == 6 {
        let len = u32::from_le_bytes(*header) as usize;
        let (bitmap, submenu) = bytes.split_at_checked(len).ok_or(EINVAL)?;
        if submenu.is_empty() {
            return Err(EINVAL);
        }
        bitmap
    } else {
        bytes
    };
    let (info, _) = dcpu32_gdi::decode_bitmap_packet(bitmap).map_err(|_| EINVAL)?;
    if !matches!((info.planes, info.bits_per_pixel), (1, 1 | 24 | 32) | (3, 1)) {
        return Err(EINVAL);
    }
    Ok(())
}

fn decode_system_menu_command(bytes: &[u8]) -> Result<Option<(u8, u32)>, u32> {
    let &[tag, a, b, c, d] = bytes else { return Err(EINVAL) };
    let id = u32::from_le_bytes([a, b, c, d]);
    match (tag, id) {
        (0, 0) => Ok(None),
        (1 | 3, _) | (2, 0) => Ok(Some((tag, id))),
        _ => Err(EINVAL),
    }
}
pub const USER_CAPTURE_PATH: &[u8] = b"/dev/usercapture";
pub const USER_SYSTEM_MODAL_REPLACE_BYTES: usize = 8;
pub const USER_SYSTEM_MODAL_TRANSFER_BYTES: usize = 12;
pub const USER_SYSTEM_MODAL_PATH: &[u8] = b"/dev/usersysmodal";
pub const USER_FOCUS_PATH: &[u8] = b"/dev/userfocus";
pub const USER_MOUSE_SWAP_PATH: &[u8] = b"/dev/usermouseswap";
pub const USER_DOUBLE_CLICK_PATH: &[u8] = b"/dev/userdblclick";
pub const USER_CARET_BLINK_PATH: &[u8] = b"/dev/usercaretblink";
pub const USER_CARET_BLINK_BYTES: usize = 20;
pub const USER_CARET_PATH: &[u8] = b"/dev/usercaret";
pub const USER_TIMER_CLOCK_PATH: &[u8] = b"/dev/usertimer";
pub const USER_TIMER_CLOCK_BYTES: usize = 16;
pub const USER_TIMER_CONTROL_PATH: &[u8] = b"/dev/usertimerctl";
pub const USER_TIMER_UPDATE_BYTES: usize = 11;
pub const USER_TIMER_MISSING: u32 = u32::MAX;
pub const USER_TOP_LEVEL_SNAPSHOT_BYTES: usize = 4 + MAX_WINDOWS * 16;
pub const USER_TOP_LEVEL_RAISE: u32 = 1 << 31;
pub const USER_TOP_LEVEL_NAMED: u32 = 1 << 31;
pub const USER_TOP_LEVEL_NAMED_RECORD_BYTES: usize = 10 + USER_WINDOW_CLASS_BYTES + USER_WINDOW_CAPTION_BYTES;
pub const USER_TOP_LEVEL_TEXT: u32 = 1 << 30;
pub const USER_TOP_LEVEL_TEXT_RECORD_BYTES: usize = USER_TOP_LEVEL_NAMED_RECORD_BYTES + USER_WINDOW_CAPTION_BYTES;
pub const USER_TOP_LEVEL_BOUNDS: u32 = 1 << 29;
pub const USER_TOP_LEVEL_TILE_ORIGINS: u32 = 1 << 28;
pub const USER_TOP_LEVEL_TILE: u32 = 1 << 30;
pub const USER_TOP_LEVEL_BOUNDS_BYTES: usize = 16;
pub const USER_TOP_LEVEL_CUSTOM_TEXT: u8 = 0x80;
pub const USER_EVENT_PATH: &[u8] = b"/dev/userevent";
pub const USER_POINTER_PATH: &[u8] = b"/dev/userpointer";
pub const USER_POINTER_MOVE: u8 = 1;
const POINTER_SCREEN: Rect = Rect::new(0, 0, HGC_WIDTH as i32, HGC_HEIGHT as i32);
const WM_SYSTEMERROR: u32 = 0x0017;
const WM_QUERYENDSESSION: u32 = 0x0011;
const WM_ENDSESSION: u32 = 0x0016;
const WM_USER: u32 = 0x0400;
const SB_THUMBPOSITION: u32 = 4;
const DEFAULT_DOUBLE_CLICK_TIME: u32 = 500;

#[derive(Clone, Copy)]
#[repr(u8)]
pub enum HgcControl {
    Blank = 0,
    Unblank = 1,
    Text = 2,
    Graphics = 3,
    EndSession = 4,
    InitializePm = 5,
    LockPmStartInput = 6,
}

/// A complete, row-major 1-bit framebuffer becomes visible on present.
pub trait FrameSink {
    fn stage(&mut self, offset: usize, bytes: &[u8]);
    fn read_visible_row(&self, y: usize, row: &mut [u8; HGC_STRIDE]);
    fn write_visible_row(&mut self, y: usize, row: &[u8; HGC_STRIDE]);

    fn read_visible_span(&self, y: usize, start: usize, bytes: &mut [u8]) {
        let mut row = [0; HGC_STRIDE];
        self.read_visible_row(y, &mut row);
        bytes.copy_from_slice(&row[start..start + bytes.len()]);
    }

    fn write_visible_span(&mut self, y: usize, start: usize, bytes: &[u8]) {
        let mut row = [0; HGC_STRIDE];
        self.read_visible_row(y, &mut row);
        row[start..start + bytes.len()].copy_from_slice(bytes);
        self.write_visible_row(y, &row);
    }

    fn present(&mut self);
    fn set_output_enabled(&mut self, enabled: bool);
    fn graphics_mode(&self) -> bool;
    fn set_graphics_mode(&mut self, graphics: bool);

    /// Changed monochrome bounds as [first byte, first row, byte end, row end].
    fn take_output_damage(&mut self) -> Option<[usize; 4]> { None }

    fn mouse_present(&self) -> bool {
        false
    }

    fn set_pointer_managed(&mut self, _managed: bool) {}
}

struct PmColorFrame {
    ram: crate::SharedRam,
    layout: crate::sysmem::Layout,
    previous: alloc::vec::Vec<u8>,
    initialized: bool,
    plane: Option<planes::ActivePlane>,
    planes_disabled: bool,
}

/// A color scanout consumes a sysmem allocation directly through the board DMA aperture.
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

pub struct GraphicsExport<'a, D> {
    standard: StandardDevices,
    display: D,
    resume: DisplayResume,
    scanout: Option<u32>,
    // Offset for the pre-Sysmem fixtures below.
    #[cfg(test)]
    writer: Option<u64>,
    writer_process: Option<u32>,
    child_layers: Option<&'a mut ChildLayers>,
    session_ended: bool,
    double_click_time: u32,
    mouse_button_swap: i32,
    pm_system_values: SystemValues,
    pm_system_colors: SystemColors,
    pm_desktop_notifications: [Option<DesktopNotification>; CALL_SLOTS],
    pm_window_dc_reads: [Option<PmWindowDcRead>; crate::session_windows::PM_WINDOW_DC_SLOTS],
    pm_cursor: Cursor,
    pm_cursor_overlay: Option<(dcpu32_gdi::Rect, u32)>,
    pm_track: Option<track::TrackingRect>,
    pm_track_overlay: Option<track::TrackingOverlay>,
    pm_track_clip: dcpu32_gdi::Region,
    pm_cursor_clip: dcpu32_gdi::Region,
    pm_cursor_deadline: Option<u64>,
    pm_pointer_level: Option<u32>,
    pm_pointer: DesktopPointer,
    pm_pointer_managed: bool,
    pm_pointer_overlay: Option<PointerOverlay>,
    pm_pointer_hit_tests: [Option<PointerHitTest>; CALL_SLOTS],
    pm_call_transfers: [Option<PmCallTransfer>; CALL_SLOTS],
    system_menu_flags: [u32; SYSTEM_MENU_FLAG_COUNT],
    system_menu_labels: [Option<([u8; SYSTEM_MENU_LABEL_BYTES], u8)>; SYSTEM_MENU_FLAG_COUNT],
    removed_system_items: [bool; SYSTEM_MENU_FLAG_COUNT],
    system_menu_order: SystemMenuOrder,
    system_menu_commands: [Option<(u8, u32)>; SYSTEM_MENU_FLAG_COUNT],
    caret_blink_time: u32,
    caret_blink_revision: u32,
    caret_blink_changed_at: u32,
    session_timer_origin: Option<u64>,
    timers: SessionTimers,
    timer_replies: [TimerReply; USER_TIMER_SLOTS],
    exchange_replies: [ExchangeReply; 16],
    system_menu_uploads: [Option<SystemMenuUpload>; 16],
    gre_registrations: [Option<(u32, u32)>; dcpu32_os_abi::MAX_TASKS],
    next_gre_registration: u32,
    gre_segments: Option<GreSegments>,
    color: Option<&'a mut dyn ColorScanout>,
    color_allocate: Option<fn(usize) -> Result<crate::SharedRam, u32>>,
    color_lease: Option<u32>,
    pm_color: Option<PmColorFrame>,
    fonts: Option<FontSession<'a>>,
    gpi_fonts: Option<FontSession<'a>>,
    messages: Option<MessageControl<'a>>,
    clipboard: Option<ClipboardControl<'a>>,
    viewers: ViewerControl,
    windows: SessionWindows,
    atoms: SessionAtoms,
    pm_data_allocate: Option<fn(usize) -> Result<crate::SharedRam, u32>>,
    window_find: WindowFind,
    events: SessionMessages,
    pm_queues: pm_queue::Queues,
    input: SessionDeviceInput,
    physical_keyboard: PhysicalKeyboard,
    physical_input_enabled: bool,
    pm_initialized: bool,
    pm_start_input_lock: Option<(u32, u32)>,
    modifier_scans: [u8; 2],
    pointer: [i32; 2],
    routed_pointer: [i32; 2],
    pointer_clip: Rect,
    pointer_buttons: u8,
    pointer_output: Option<fn(u16, u16)>,
    calls: SessionCalls<'a>,
    message_clock: fn() -> Result<u64, u32>,
    timer_clock: Option<fn() -> Result<u64, u32>>,
    parallel: Option<ParallelPort>,
    input_events: Option<fn(&mut [u8]) -> Result<usize, u32>>,
    audio_output: Option<fn(&[u8]) -> Result<usize, u32>>,
    speaker: Option<fn(u32, u32) -> Result<(), u32>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PmTransferKind {
    SetText,
    QueryText,
    SavedPositions,
}

struct PmCallTransfer {
    source: u32,
    window: u32,
    length: usize,
    received: usize,
    kind: PmTransferKind,
    chunk_reply: Option<(usize, usize)>,
    ram: crate::SharedRam,
}

impl Drop for PmCallTransfer {
    fn drop(&mut self) {
        let _ = self.ram.release();
    }
}

#[derive(Clone, Copy)]
struct PmWindowDcRead {
    lease: NonZeroU32,
    position: [i32; 2],
    length: usize,
}

#[derive(Clone, Copy)]
struct DesktopNotification {
    process: u32,
    enumeration: u32,
    source: u32,
    kind: DesktopNotificationKind,
}

#[derive(Clone, Copy)]
enum DesktopNotificationKind {
    SystemColors { changed: bool },
    WindowDestroying { destroyed: u32 },
    Broadcast { id: u16, first: u32, second: u32 },
}

impl DesktopNotificationKind {
    fn message(self) -> (u16, u32, u32) {
        match self {
            Self::SystemColors { .. } => (pm_queue::WM_SYSCOLORCHANGE, 0, 0),
            Self::WindowDestroying { destroyed } => (pm_queue::WM_OTHERWINDOWDESTROYED, destroyed, 0),
            Self::Broadcast { id, first, second } => (id, first, second),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DisplayResume {
    Closed,
    Open,
    Pending,
    Complete(u8),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TimerReply {
    Free,
    Waiting,
    Ready(u32),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ExchangeReply {
    Free,
    Waiting,
    Ready { values: (u32, u32), request_bytes: u32 },
}

struct ParallelPort {
    send: fn(&[u8]) -> Result<usize, u32>,
    reset: fn(),
    owner: Option<u32>,
}

impl<'a, D: FrameSink> GraphicsExport<'a, D> {
    /// Accept a board key using the graphical session's focus.
    pub fn enqueue_hardware_key(&mut self, virtual_key: u32, scan: u32, modifiers: u32) -> Result<(), u32> {
        self.enqueue_key(virtual_key, scan, modifiers, true)
    }

    fn enqueue_key(&mut self, virtual_key: u32, scan: u32, modifiers: u32, physical: bool) -> Result<(), u32> {
        if virtual_key == 0 || virtual_key > 0xff || scan > 0xff || modifiers & !3 != 0 {
            return Err(EINVAL);
        }
        let previous_flags = self.physical_keyboard.bios_flags();
        let previous_key = physical.then(|| self.physical_keyboard.update(virtual_key, scan));
        if self.display.graphics_mode() {
            if physical {
                match virtual_key {
                    0x11 => self.modifier_scans[0] = scan as u8,
                    0x12 => self.modifier_scans[1] = scan as u8,
                    _ => {}
                }
                if !self.physical_input_enabled || self.pm_start_input_lock.is_some() { return Ok(()); }
            }
            let modal = self.windows.pm_system_modal();
            if let Some((was_down, lone)) = previous_key {
                if let Some(queue) = self.pm_track.as_ref().map(|track| track.queue) {
                    let time = (self.message_clock)()?;
                    let bios = self.physical_keyboard.bios_flags();
                    let mods = self.pm_input_modifiers()
                        | (modifiers as u16 & 1) << 3 | (modifiers as u16 & 2) << 3;
                    let (first, second) = pm_key_params(virtual_key, scan, mods, bios & 0x40 != 0, was_down, lone);
                    return self.post_pm_input_to(queue, 0, pm_queue::WM_CHAR, first, second, time);
                }
                let focus = self.windows.pm_focus();
                let target = modal.map(|root| {
                    if self.windows.pm_in_subtree(root, focus)
                        && self.windows.pm_visible(focus) && self.windows.pm_enabled(focus)
                    {
                        focus
                    } else {
                        root
                    }
                }).or_else(|| {
                    (self.windows.system_modal().is_none() && self.windows.focus().is_none()
                        && self.windows.pm_visible(focus) && self.windows.pm_enabled(focus)).then_some(focus)
                });
                if let Some(window) = target {
                    if self.windows.pm_queue(window).is_some() {
                        let time_us = (self.message_clock)()?;
                        let bios = self.physical_keyboard.bios_flags();
                        let mods = self.pm_input_modifiers()
                            | (modifiers as u16 & 1) << 3 | (modifiers as u16 & 2) << 3;
                        let (first, second) = pm_key_params(virtual_key, scan, mods, bios & 0x40 != 0, was_down, lone);
                        self.post_pm_input(window, pm_queue::WM_CHAR, first, second, time_us)?;
                    }
                    return Ok(());
                }
            }
            if modal.is_some() {
                return Ok(());
            }
            if let Some((process, window)) = self.windows.focus()
                .filter(|&(process, _)| self.windows.accepts_hardware_input(process))
                .or_else(|| self.windows.system_modal())
            {
                let time_us = (self.message_clock)()?;
                let mut key = SessionKey { process, window, virtual_key, scan, modifiers, time_us };
                if let Some((was_down, _)) = previous_key {
                    key = key.with_hardware_context(previous_flags, was_down);
                }
                self.push_device_input(SessionInput::Key(key), physical)?;
            }
        }
        Ok(())
    }

    /// Resolve session capture or the frontmost published window at this point.
    pub fn enqueue_hardware_pointer(&mut self, x: u16, y: u16, action: u8, buttons: u8) -> Result<(), u32> {
        self.enqueue_pointer(x, y, action, buttons, true)
    }

    fn enqueue_pointer(&mut self, x: u16, y: u16, action: u8, buttons: u8, hardware: bool) -> Result<(), u32> {
        if x >= HGC_WIDTH as u16 || y >= HGC_HEIGHT as u16 || action > 6 || buttons > 7 {
            return Err(EINVAL);
        }
        if self.display.graphics_mode() {
            let time_us = (self.message_clock)()?;
            self.pointer_buttons = buttons;
            self.pointer = self.clip_pointer([x.into(), y.into()]);
            self.routed_pointer = self.pointer;
            if !hardware || self.physical_input_enabled && self.pm_start_input_lock.is_none() {
                self.route_pointer(action, time_us, true)?;
            }
        }
        Ok(())
    }

    fn route_pointer(&mut self, action: u8, time_us: u64, physical: bool) -> Result<(), u32> {
        let [x, y] = self.pointer;
        let capture = self.windows.pm_capture();
        let modal = self.windows.pm_system_modal();
        if physical || capture.is_some() || modal.is_some() {
            if let Some((queue, window, root)) = self.pm_pointer_receiver(x, y, capture, modal) {
                let screen_y = HGC_HEIGHT as i32 - 1 - y;
                let [dx, dy] = self.windows.pm_map_offset(1, window).unwrap_or_default();
                let first = u32::from((x + dx) as u16) | (u32::from((screen_y + dy) as u16) << 16);
                let ids = if self.mouse_button_swap != 0 {
                    [0x70, 0x74, 0x75, 0x71, 0x72, 0x77, 0x78]
                } else {
                    [0x70, 0x71, 0x72, 0x74, 0x75, 0x77, 0x78]
                };
                let second = u32::from(self.pm_input_modifiers()) << 16;
                let message = pm_queue::Message {
                    window, id: ids[usize::from(action)], first, second, time: (time_us / 1_000) as u32,
                    x, y: screen_y,
                };
                self.route_pm_pointer(PointerRoute { queue, root, message })?;
                return Ok(());
            }
        }
        if capture.is_some() || modal.is_some() { return Ok(()); }
        if let Some((process, target, target_subtree)) = self.pointer_receiver(x, y, NO_POINTER_ATTEMPTS) {
            self.push_device_input(SessionInput::Pointer(SessionPointer {
                process, capture: 0, target, target_subtree, x: x as u16, y: y as u16,
                action, buttons: self.pointer_buttons, time_us,
                swapped: self.mouse_button_swap != 0,
            }), physical)?;
        } else if physical && action == 0 && self.pm_pointer_level.is_some() {
            self.pm_pointer.reset();
        }
        Ok(())
    }

    fn pm_pointer_receiver(
        &self, x: i32, y: i32, capture: Option<(u32, u32)>, modal: Option<u32>,
    ) -> Option<(u32, u32, Option<u32>)> {
        if let Some(track) = &self.pm_track { return Some((track.queue, 0, None)); }
        if let Some((queue, window)) = capture.filter(|&(queue, window)| {
            modal.is_none_or(|root| {
                if window == HWND_THREADCAPTURE {
                    self.windows.pm_queue(root) == Some(queue)
                } else {
                    self.windows.pm_in_subtree(root, window)
                }
            })
        }) {
            return match window {
                HWND_THREADCAPTURE => Some((queue, 0, None)),
                pm_queue::HWND_OBJECT => None,
                _ => Some((queue, window, None)),
            };
        }

        let height = HGC_HEIGHT as i32;
        if modal.is_none() && (self.windows.capture().is_some() || self.windows.system_modal().is_some()) {
            return None;
        }
        let root = modal.unwrap_or(1);
        let [dx, dy] = self.windows.pm_map_offset(1, root)?;
        let point = [x + dx, height - 1 - y + dy];
        let picked = self.windows.pm_window_from_point(root, point, true, [HGC_WIDTH as i32, height]);
        let target = picked.or(modal)?;
        Some((self.windows.pm_queue(target)?, target, picked.map(|_| root)))
    }

    fn pm_input_modifiers(&self) -> u16 {
        let bios = self.physical_keyboard.bios_flags();
        (u16::from(bios & 3 != 0) << 3) | (u16::from(bios & 0x0c) << 2)
    }

    fn post_pm_input(&mut self, window: u32, id: u16, first: u32, second: u32, time_us: u64) -> Result<(), u32> {
        let Some(queue) = self.windows.pm_queue(window) else { return Ok(()); };
        self.post_pm_input_to(queue, window, id, first, second, time_us)
    }

    fn post_pm_input_to(&mut self, queue: u32, window: u32, id: u16, first: u32, second: u32, time_us: u64) -> Result<(), u32> {
        let [x, y] = self.pointer;
        let message = pm_queue::Message {
            window, id: u32::from(id), first, second, time: (time_us / 1_000) as u32,
            x, y: HGC_HEIGHT as i32 - 1 - y,
        };
        self.post_pm_input_message(queue, message)
    }

    fn post_pm_input_message(&mut self, queue: u32, message: pm_queue::Message) -> Result<(), u32> {
        match self.pm_queues.post_input(queue, message) {
            Err(EAGAIN) => {
                if let Some(speaker) = self.speaker {
                    let [first, second] = OEM_MESSAGE_BEEP;
                    let _ = speaker(first, second);
                }
                Ok(())
            }
            result => result,
        }
    }

    fn push_device_input(&mut self, input: SessionInput, physical: bool) -> Result<(), u32> {
        if !physical {
            return self.input.push(input);
        }
        let speaker = self.speaker;
        self.input.push_hardware(input, || {
            if let Some(speaker) = speaker {
                let [first, second] = OEM_MESSAGE_BEEP;
                let _ = speaker(first, second);
            }
        })
    }

    fn pointer_receiver(&self, x: i32, y: i32, attempts: PointerAttempts) -> Option<(u32, u32, bool)> {
        if self.windows.pm_capture().is_some() { return None; }
        let attempted = |process, id| self.windows.pointer_slot(process, id)
            .is_some_and(|slot| attempts[slot / 32] & (1 << (slot % 32)) != 0);
        self.windows.capture()
            .filter(|&(process, _)| self.windows.accepts_hardware_input(process))
            .map(|(process, _)| (process, 0, false))
            .or_else(|| {
                let mut roots = self.windows.top_levels_at(x, y);
                let root = roots.find(|&(process, id)| !attempted(process, id))?;
                let layers = self.child_layers.as_deref();
                let mut foreign = self.windows.foreign_pointer_candidates(root, x, y, |window| {
                    layers.is_none_or(|layers| layers.covers_pointer(window, x, y))
                }).peekable();
                if foreign.peek().is_none() {
                    if attempts == NO_POINTER_ATTEMPTS && !roots.any(|(process, _)| process != root.0) {
                        return Some((root.0, 0, false));
                    }
                    return Some((root.0, root.1, true));
                }
                let local = layers.into_iter()
                    .flat_map(|layers| layers.base_point_candidates(&self.windows, root, x, y))
                    .filter(|&(_, id, process)| !attempted(process, id)
                        && self.windows.child_accepts_pointer(process, id, x, y));
                let candidate = foreign.filter(|&(_, id, process)| !attempted(process, id))
                    .chain(local).max_by(|&left, &right| self.windows.compare_branches(left, right));
                Some(candidate.map_or((root.0, root.1, false), |(_, id, process)| (process, id, false)))
            })
            .or_else(|| {
                (attempts == NO_POINTER_ATTEMPTS).then_some(self.writer_process).flatten()
                    .map(|process| (process, 0, false))
            })
            .filter(|&(process, _, _)| {
            process != 0 && self.windows.accepts_hardware_input(process)
        })
    }

    fn reply_pointer_offer(&mut self, process: u32, bytes: &[u8]) -> Result<(), u32> {
        let (&[declined, 0, 0, 0], packet) = bytes.split_first_chunk::<4>().ok_or(EINVAL)?
        else { return Err(EINVAL) };
        let SessionInput::Pointer(sample) = SessionInput::from_bytes(packet.try_into().map_err(|_| EINVAL)?)
            .ok_or(EINVAL)? else { return Err(EINVAL) };
        if sample.process != process {
            return Err(EPERM);
        }
        if declined > 1 {
            return Err(EINVAL);
        }
        let (index, attempts) = self.input.pointer_offer(sample).ok_or(ENOENT)?;
        let target = if declined == 1 {
            self.pointer_receiver(sample.x.into(), sample.y.into(), attempts)
                .map(|(process, target, target_subtree)| SessionPointer { process, target, target_subtree, ..sample })
        } else {
            None
        };
        self.input.resolve_pointer_offer(index, target);
        Ok(())
    }

    fn move_pointer(&mut self, x: i32, y: i32, route: bool) -> Result<(), u32> {
        if route && self.display.graphics_mode() {
            self.enqueue_pointer(x as u16, y as u16, 0, self.pointer_buttons, false)?;
            if let Some(move_pointer) = self.pointer_output {
                move_pointer(self.pointer[0] as u16, self.pointer[1] as u16);
            }
        } else {
            self.pointer = self.clip_pointer([x, y]);
            self.routed_pointer = self.pointer;
        }
        Ok(())
    }

    fn clip_pointer(&self, [x, y]: [i32; 2]) -> [i32; 2] {
        [
            x.clamp(self.pointer_clip.left, self.pointer_clip.right - 1),
            y.clamp(self.pointer_clip.top, self.pointer_clip.bottom - 1),
        ]
    }

    pub const fn new(display: D, message_clock: fn() -> Result<u64, u32>) -> Self {
        Self {
            standard: StandardDevices::EMPTY,
            display,
            resume: DisplayResume::Closed,
            scanout: None,
            #[cfg(test)]
            writer: None,
            writer_process: None,
            child_layers: None,
            session_ended: false,
            double_click_time: DEFAULT_DOUBLE_CLICK_TIME,
            mouse_button_swap: 0,
            pm_system_values: SystemValues::new(),
            pm_system_colors: SystemColors::new(),
            pm_desktop_notifications: [None; CALL_SLOTS],
            pm_window_dc_reads: [None; crate::session_windows::PM_WINDOW_DC_SLOTS],
            pm_cursor: Cursor::new(),
            pm_cursor_overlay: None,
            pm_track: None,
            pm_track_overlay: None,
            pm_track_clip: dcpu32_gdi::Region::EMPTY,
            pm_cursor_clip: dcpu32_gdi::Region::EMPTY,
            pm_cursor_deadline: None,
            pm_pointer_level: None,
            pm_pointer: DesktopPointer::new(),
            pm_pointer_managed: false,
            pm_pointer_overlay: None,
            pm_pointer_hit_tests: [const { None }; CALL_SLOTS],
            pm_call_transfers: [const { None }; CALL_SLOTS],
            system_menu_flags: [0; SYSTEM_MENU_FLAG_COUNT],
            system_menu_labels: [None; SYSTEM_MENU_FLAG_COUNT],
            removed_system_items: [false; SYSTEM_MENU_FLAG_COUNT],
            system_menu_order: SystemMenuOrder::new(),
            system_menu_commands: [None; SYSTEM_MENU_FLAG_COUNT],
            caret_blink_time: 500,
            caret_blink_revision: 0,
            caret_blink_changed_at: 0,
            session_timer_origin: None,
            timers: SessionTimers::new(),
            timer_replies: [TimerReply::Free; USER_TIMER_SLOTS],
            exchange_replies: [ExchangeReply::Free; 16],
            system_menu_uploads: [const { None }; 16],
            gre_registrations: [None; dcpu32_os_abi::MAX_TASKS],
            next_gre_registration: 1,
            gre_segments: None,
            color: None, color_allocate: None, color_lease: None, pm_color: None,
            fonts: None,
            gpi_fonts: None,
            messages: None,
            clipboard: None,
            viewers: ViewerControl::new(),
            windows: SessionWindows::new(),
            atoms: SessionAtoms::new(),
            window_find: WindowFind::new(),
            events: SessionMessages::new(),
            pm_queues: pm_queue::Queues::new(),
            pm_data_allocate: None,
            input: SessionDeviceInput::new(),
            pointer: [0; 2],
            routed_pointer: [0; 2],
            pointer_clip: POINTER_SCREEN,
            physical_keyboard: PhysicalKeyboard::new(),
            physical_input_enabled: true,
            pm_initialized: false,
            pm_start_input_lock: None,
            modifier_scans: [0x80; 2],
            pointer_buttons: 0,
            pointer_output: None,
            calls: SessionCalls::new(),
            message_clock,
            timer_clock: None,
            parallel: None,
            input_events: None,
            audio_output: None,
            speaker: None,
        }
    }

    pub const fn with_child_layers(mut self, layers: &'a mut ChildLayers) -> Self {
        self.child_layers = Some(layers);
        self
    }

    pub fn pm_cursor_deadline(&self) -> Option<u64> { self.pm_cursor_deadline }

    /// Remove the overlay before processing a request that may read or replace visible pels.
    pub fn erase_pm_cursor_overlay(&mut self) {
        if let Some(overlay) = self.pm_pointer_overlay.take() {
            overlay.erase(&mut self.display);
        }
        if let Some((shape, flags)) = self.pm_cursor_overlay.take() {
            xor_pm_cursor(&mut self.display, &self.pm_cursor_clip, shape, flags);
        }
        self.erase_pm_track_rect();
    }

    pub fn compose_pm_cursor_overlay(&mut self) {
        self.compose_pm_track_rect();
        self.compose_pm_caret();
        let managed = self.pm_pointer_level.is_some() && self.display.graphics_mode();
        if self.pm_pointer_managed != managed {
            self.display.set_pointer_managed(managed);
            self.pm_pointer_managed = managed;
        }
        if managed && self.pm_pointer_level == Some(0) && self.pm_pointer_overlay.is_none() {
            self.pm_pointer_overlay = self.pm_pointer.shape()
                .and_then(|shape| PointerOverlay::compose(&mut self.display, self.pointer, &shape));
        }
    }

    fn compose_pm_caret(&mut self) {
        use dcpu32_gdi::Rect;
        use super::pm_window_dc::{PSF_CLIPCHILDREN, PSF_CLIPSIBLINGS};

        self.pm_cursor_deadline = None;
        if self.pm_cursor_overlay.is_some() || !self.display.graphics_mode() { return; }
        let Some(cursor) = self.pm_cursor.shape() else { return; };
        if self.pm_queues.paint_hides_cursor(cursor.window) { return; }
        let Ok(now) = (self.message_clock)() else { return; };
        let (visible, deadline) = self.pm_cursor.phase(now, self.caret_blink_time);
        self.pm_cursor_deadline = deadline;
        if !visible { return; }
        let screen = [HGC_WIDTH as i32, HGC_HEIGHT as i32];
        let Ok(geometry) = self.windows.pm_window_dc_geometry(cursor.window, true,
            Some(PSF_CLIPCHILDREN | PSF_CLIPSIBLINGS), screen, &mut self.pm_cursor_clip) else { return; };
        let [ox, oy] = geometry.origin;
        let [x, y, width, height] = cursor.bounds;
        let [x, y] = [x.saturating_add(ox), y.saturating_add(oy)];
        let shape = Rect::new(x, y, x.saturating_add(width), y.saturating_add(height));
        self.pm_cursor_clip.intersect_rect(shape);
        if let Some([l, b, r, t]) = cursor.clip {
            self.pm_cursor_clip.intersect_rect(Rect::new(l.saturating_add(ox), b.saturating_add(oy),
                r.saturating_add(ox), t.saturating_add(oy)));
        }
        if self.pm_cursor_clip.rectangles().is_empty() { return; }
        xor_pm_cursor(&mut self.display, &self.pm_cursor_clip, shape, cursor.flags);
        self.pm_cursor_overlay = Some((shape, cursor.flags));
    }

    fn redraw_child_layers(&mut self, force: bool) {
        if let Some(layers) = self.child_layers.as_mut() {
            if self.display.graphics_mode() && (force || layers.has_layers()) {
                layers.present(&self.windows, &mut self.display);
            }
        }
    }

    fn refresh_window_relation(&mut self, process: u32, id: u32, old_parent: Option<(u32, u32)>) {
        let changed = self.windows.structural_parent((process, id)) != old_parent;
        let removed = changed && self.child_layers.as_mut().is_some_and(|layers| layers.remove_window(id));
        self.redraw_child_layers(removed);
    }

    pub const fn with_timer_clock(mut self, clock: fn() -> Result<u64, u32>) -> Self {
        self.timer_clock = Some(clock);
        self
    }

    pub const fn with_entropy(mut self, source: super::EntropySource) -> Self {
        self.standard = self.standard.entropy_source(source);
        self
    }

    pub const fn with_terminal_clock(
        mut self, clock: fn() -> Result<crate::stat::Timespec, u32>,
    ) -> Self {
        self.standard = self.standard.with_clock(clock);
        self
    }

    pub const fn with_ptys(mut self, ptys: &'static mut super::PtyExport) -> Self {
        self.standard = self.standard.with_ptys(ptys);
        self
    }

    pub const fn with_fonts(mut self, storage: &'a mut [u8]) -> Self {
        self.fonts = Some(FontSession::new(storage));
        self
    }

    pub const fn with_gpi_fonts(mut self, storage: &'a mut [u8]) -> Self {
        self.gpi_fonts = Some(FontSession::with_validator(storage, |module| {
            dcpu32_gpi::font::visit_image_fonts(module, |_| Ok(())).is_ok()
        }));
        self
    }

    fn font_session(&mut self, os2: bool) -> Result<&mut FontSession<'a>, u32> {
        if os2 { self.gpi_fonts.as_mut() } else { self.fonts.as_mut() }.ok_or(ENOENT)
    }

    fn commit_system_menu_order(&mut self, child: bool, bytes: &[u8]) -> Result<(u32, u32), u32> {
        let builtin_slot = bytes.get(1..5)
            .map(|field| u32::from_le_bytes(field.try_into().unwrap()) as usize)
            .filter(|&slot| slot < SYSTEM_MENU_FLAG_COUNT);
        let builtin = builtin_slot.map(|slot| {
            let (tag, id) = self.system_menu_commands[slot].unwrap_or_default();
            let [a, b, c, d] = id.to_le_bytes();
            InsertedSystemMenuItem {
                flags: self.system_menu_flags[slot], kind: [tag, a, b, c, d],
                label: [0; SYSTEM_MENU_LABEL_BYTES], label_len: 0,
            }
        });
        let (values, updated) = self.system_menu_order.edit(child, bytes, builtin)?;
        if let Some((slot, updated)) = builtin_slot.zip(updated) {
            let [tag, a, b, c, d] = updated.kind;
            self.system_menu_flags[slot] = updated.flags;
            self.system_menu_commands[slot] = Some((tag, u32::from_le_bytes([a, b, c, d])));
            self.system_menu_labels[slot] = Some((updated.label, updated.label_len));
        }
        Ok(values)
    }

    pub const fn with_system_menu_trees(mut self, allocate: fn(usize) -> Result<crate::SharedRam, u32>) -> Self {
        self.system_menu_order.allocate_payload = Some(allocate);
        self
    }

    pub const fn with_gre_segments(mut self, allocate: fn(usize) -> Result<crate::SharedRam, u32>) -> Self {
        self.gre_segments = Some(GreSegments::new(allocate));
        self
    }

    pub const fn with_sysmem(mut self, allocate: fn(usize) -> Result<crate::SharedRam, u32>) -> Self {
        self.pm_data_allocate = Some(allocate);
        self.standard = self.standard.with_sysmem(allocate);
        self
    }

    pub const fn with_typed_ram(mut self, allocate: fn(usize) -> Result<crate::SharedRam, u32>) -> Self {
        self.standard = self.standard.with_typed_ram(super::TYPED_RAM_BYTES, allocate);
        self
    }

    pub fn attach_input(&mut self, read: fn(&mut [u8]) -> Result<usize, u32>) {
        self.input_events = Some(read);
    }

    pub fn attach_audio(&mut self, write: fn(&[u8]) -> Result<usize, u32>) {
        self.audio_output = Some(write);
    }

    pub fn attach_color(&mut self, sink: &'a mut dyn ColorScanout, allocate: fn(usize) -> Result<crate::SharedRam, u32>) {
        self.color = Some(sink);
        self.color_allocate = Some(allocate);
    }

    fn scanout_active(&self) -> bool {
        #[cfg(test)]
        if self.writer.is_some() {
            return true;
        }
        self.scanout.is_some()
    }

    fn release_scanout(&mut self) {
        if let Some(layers) = self.child_layers.as_mut() {
            layers.reset_display();
        }
        self.scanout = None;
        self.writer_process = None;
        self.input.retain(|input, _| matches!(input, SessionInput::Key(_)));
        self.redraw_child_layers(false);
    }

    /// Only batch updates to an already established PM scanout.
    pub fn can_defer_pm_color(&self) -> bool {
        self.pm_initialized && self.display.graphics_mode() && self.color_lease.is_none()
            && self.pm_color.as_ref().is_some_and(|frame| frame.initialized)
    }

    /// Present the final monochrome composition through the optional GPU.
    /// The client-owned color scanout has priority while its lease is open.
    pub fn present_pm_color(&mut self) -> Result<(), u32> {
        use crate::sysmem::{Constraints, XRGB8888};

        let mut dirty = self.display.take_output_damage();
        if self.color_lease.is_some() { return Ok(()); }
        if !self.pm_initialized || !self.display.graphics_mode() {
            self.release_pm_color();
            return Ok(());
        }
        let (Some(sink), Some(allocate)) = (self.color.as_deref_mut(), self.color_allocate) else { return Ok(()); };
        if self.pm_color.is_none() {
            let constraints = Constraints::exact(XRGB8888, HGC_WIDTH as u32, HGC_HEIGHT as u32, 1);
            let layout = constraints.negotiate(constraints)?;
            let mut previous = alloc::vec::Vec::new();
            previous.try_reserve_exact(HGC_FRAME_BYTES).map_err(|_| crate::ENOMEM)?;
            previous.resize(HGC_FRAME_BYTES, 0);
            self.pm_color = Some(PmColorFrame {
                ram: allocate(layout.bytes as usize)?, layout, previous, initialized: false,
                plane: None, planes_disabled: false,
            });
        }
        let frame = self.pm_color.as_mut().unwrap();
        let overlay_allocate = self.standard.video_buffers.as_ref().map(|buffers| buffers.allocator());
        let candidate = if frame.initialized && !frame.planes_disabled && sink.supports_overlay_move()
            && overlay_allocate.is_some()
        {
            let pointer = self.pm_pointer_overlay.as_ref().map(PointerOverlay::bounds);
            let caret = self.pm_cursor_overlay.as_ref().map(|_| planes::screen_bounds(self.pm_cursor_clip.bounds()));
            let track = self.pm_track_overlay.as_ref().map(|_| planes::screen_bounds(self.pm_track_clip.bounds()));
            self.child_layers.as_ref().and_then(|layers| layers.front_pm_plane())
                .filter(|layer| [pointer, caret, track].into_iter().flatten()
                    .all(|bounds| !planes::overlaps(layer.bounds, bounds)))
        } else {
            None
        };
        let same_image = frame.plane.as_ref().zip(candidate.as_ref())
            .is_some_and(|(active, candidate)| active.same_image(candidate));
        let stable = frame.plane.as_ref().zip(candidate.as_ref())
            .filter(|(active, candidate)| same_image && active.bounds == candidate.bounds)
            .map(|(active, _)| active.bounds);
        if let Some(active) = &frame.plane {
            if stable.is_none() {
                dirty = Some(planes::restore_damage(dirty, active.bounds));
            }
        }
        let [x0, y0, x1, y1] = if !frame.initialized {
            [0, 0, HGC_STRIDE, HGC_HEIGHT]
        } else {
            dirty.unwrap_or([0; 4])
        };
        let mut row = [0; HGC_STRIDE];
        let mut pixels = [0; HGC_WIDTH * 4];
        let (mut left, mut top, mut right, mut bottom) = (HGC_STRIDE, HGC_HEIGHT, 0, 0);
        for y in y0..y1 {
            let old = &mut frame.previous[y * HGC_STRIDE..(y + 1) * HGC_STRIDE];
            for (start, end) in planes::primary_spans(x0, x1, y, stable) {
                if start == end { continue; }
                self.display.read_visible_span(y, start, &mut row[start..end]);
                let (first, last) = if frame.initialized {
                    if row[start..end] == old[start..end] { continue; }
                    let first = (start..end).find(|&index| row[index] != old[index]).unwrap();
                    let last = (first..end).rfind(|&index| row[index] != old[index]).unwrap() + 1;
                    (first, last)
                } else {
                    (start, end)
                };
                planes::expand_mono(&row[first..last], &mut pixels);
                frame.ram.write(y * frame.layout.stride as usize + first * 32, &pixels[..(last - first) * 32]);
                old[first..last].copy_from_slice(&row[first..last]);
                (left, top, right, bottom) = (left.min(first), top.min(y), right.max(last), bottom.max(y + 1));
            }
        }
        if top < bottom {
            let result = sink.present(frame.layout, [
                (left * 8) as u32, top as u32, ((right - left) * 8) as u32, (bottom - top) as u32,
            ]);
            frame.initialized = result.is_ok();
            if !frame.initialized { frame.plane = None; }
            result?;
        }
        if stable.is_none() {
            let result = match candidate {
                Some(candidate) if same_image => {
                    let [x, y, _, _] = candidate.bounds;
                    sink.move_overlay(planes::PM_PLANE, [x, y]).map(|()| {
                        frame.plane.as_mut().unwrap().bounds = candidate.bounds;
                    })
                }
                Some(candidate) => planes::ActivePlane::upload(sink, candidate, overlay_allocate.unwrap())
                    .map(|plane| frame.plane = Some(plane)),
                None if frame.plane.take().is_some() => {
                    sink.overlay(planes::PM_PLANE, None, [0; 4], [0; 2], [0; 2], 0)
                }
                None => Ok(()),
            };
            if result.is_err() {
                // A failed device update may have discarded the hardware plane.
                // The primary was synchronized above and can be presented alone.
                sink.release();
                frame.plane = None;
                frame.planes_disabled = true;
                let result = sink.present(frame.layout, [0, 0, HGC_WIDTH as u32, HGC_HEIGHT as u32]);
                frame.initialized = result.is_ok();
                result?;
            }
        }
        Ok(())
    }

    fn release_pm_color(&mut self) {
        if let Some(mut frame) = self.pm_color.take() {
            if let Some(sink) = self.color.as_mut() { sink.release(); }
            let _ = frame.ram.release();
        }
    }

    fn present_color(&mut self, id: u32, index: u32, rect: [u32;4]) -> Result<(), u32> {
        if self.color_lease != Some(id) { return Err(EACCES); }
        let (_, layout, _) = self.standard.video_buffers.as_ref().ok_or(ENOENT)?.frame(id, index)?;
        let [x, y, w, h] = rect;
        if w == 0 || h == 0 || w > layout.width || h > layout.height
            || x > layout.width - w || y > layout.height - h { return Err(EINVAL); }
        self.color.as_mut().ok_or(ENOENT)?.present(layout, rect)
    }

    /// The primary lease alone may drive overlay planes, and only for its own
    /// authenticated owner's buffers. Every check runs before any guest read.
    fn present_overlay(
        &mut self,
        id: u32,
        plane: u32,
        index: u32,
        source_id: u32,
        src: [u32; 4],
        dst: [i32; 2],
        size: [u32; 2],
        opacity: u8,
    ) -> Result<(), u32> {
        use crate::sysmem;
        if self.color_lease != Some(id) { return Err(EACCES); }
        let buffers = self.standard.video_buffers.as_ref().ok_or(ENOENT)?;
        let primary = buffers.owner(id)?;
        let (owner, ram, layout) = buffers.layer(source_id)?;
        if owner != primary || owner == 0 { return Err(EACCES); }
        let [x, y, width, height] = src;
        let [dst_w, dst_h] = size;
        if plane >= 4
            || layout.format != sysmem::XRGB8888
            || layout.count == 0
            || index >= layout.count
            || layout.stride % 4 != 0
            || layout.width > layout.stride / 4
            || layout.stride.checked_mul(layout.height) != Some(layout.frame_bytes)
            || width == 0
            || height == 0
            || width > 512
            || height > 512
            || x.checked_add(width).is_none_or(|right| right > layout.width)
            || y.checked_add(height).is_none_or(|bottom| bottom > layout.height)
            || dst_w == 0
            || dst_h == 0
        {
            return Err(EINVAL);
        }
        self.color.as_mut().ok_or(crate::ENOTSUP)?.overlay(
            plane,
            Some((ram, layout, index)),
            src,
            dst,
            size,
            opacity,
        )
    }

    fn hide_overlay(&mut self, id: u32, plane: u32) -> Result<(), u32> {
        if self.color_lease != Some(id) { return Err(EACCES); }
        self.color.as_mut().ok_or(crate::ENOTSUP)?.overlay(plane, None, [0; 4], [0; 2], [0; 2], 0)
    }

    fn present_sysmem(&mut self, id: u32, index: u32) -> Result<(), u32> {
        if self.scanout != Some(id) || !self.display.graphics_mode() {
            return Err(EBUSY);
        }
        let (ram, layout, start) = self.standard.video_buffers.as_ref().ok_or(ENOENT)?.frame(id, index)?;
        let mut row = [0; HGC_STRIDE];
        let mut pixels = [0; HGC_WIDTH * 4];
        for y in 0..HGC_HEIGHT {
            let source = start + y * layout.stride as usize;
            match layout.format {
                crate::sysmem::MONO1 => ram.read(source, &mut row),
                crate::sysmem::NV12 => {
                    // A monochrome sink uses the luma plane. Chroma stays in shared memory.
                    ram.read(source, &mut pixels[..HGC_WIDTH]);
                    for (dst, group) in row.iter_mut().zip(pixels[..HGC_WIDTH].chunks_exact(8)) {
                        *dst = group.iter().fold(0, |bits, &y| (bits << 1) | u8::from(y >= 128));
                    }
                }
                crate::sysmem::XRGB8888 => {
                    ram.read(source, &mut pixels);
                    for (dst, group) in row.iter_mut().zip(pixels.chunks_exact(32)) {
                        *dst = group.chunks_exact(4).fold(0, |bits, pixel| {
                            let luminance = 299 * u32::from(pixel[2])
                                + 587 * u32::from(pixel[1]) + 114 * u32::from(pixel[0]);
                            (bits << 1) | u8::from(luminance >= 128_000)
                        });
                    }
                }
                _ => return Err(EINVAL),
            }
            if let Some(layers) = self.child_layers.as_mut() {
                layers.stage_base(y * HGC_STRIDE, &row);
            } else {
                self.display.stage(y * HGC_STRIDE, &row);
            }
        }
        if let Some(layers) = self.child_layers.as_mut() {
            layers.present(&self.windows, &mut self.display);
        } else {
            self.display.present();
        }
        Ok(())
    }

    fn gre_segment_storage(&mut self) -> Result<&mut GreSegments, u32> {
        self.gre_segments.as_mut().ok_or(ENOENT)
    }

    pub const fn with_registered_messages(mut self, storage: &'a mut [u8]) -> Self {
        self.messages = Some(MessageControl::new(storage));
        self
    }

    pub const fn with_clipboard(mut self, bytes: &'a mut [u8], staging: &'a mut [u8]) -> Self {
        self.clipboard = Some(ClipboardControl::new(bytes, staging));
        self
    }

    pub const fn with_clipboard_paint_storage(mut self, bytes: &'a mut [u8]) -> Self {
        self.calls = self.calls.with_paint_storage(bytes);
        self
    }

    pub fn reset_process(&mut self, process: u32) {
        if self.pm_start_input_lock.is_some_and(|(owner, target)| process == owner || process == target) {
            self.pm_start_input_lock = None;
        }
        self.reset_track_rect(process);
        self.pm_pointer.detach(process);
        if let Some(segments) = self.gre_segments.as_mut() {
            segments.reset_process(process);
        }
        for entry in &mut self.gre_registrations {
            if entry.is_some_and(|(owner, _)| owner == process) {
                *entry = None;
            }
        }
        for slot in 0..self.pm_desktop_notifications.len() {
            if self.pm_desktop_notifications[slot].is_some_and(|batch| batch.process == process) {
                self.finish_pm_desktop_notification(slot as u8);
            }
        }
        let previous_modal = self.windows.system_modal();
        let had_layers = self.child_layers.as_ref().is_some_and(|layers| layers.has_layers());
        for queue in self.pm_queues.process_queues(process).into_iter().take_while(|&queue| queue != 0) {
            self.discard_pm_queue_windows(queue);
        }
        self.windows.reset_process(process);
        self.atoms.reset_process(process);
        if let Some(layers) = self.child_layers.as_mut() {
            layers.reset_process(process);
        }
        if had_layers {
            self.redraw_child_layers(true);
        }
        let restored_modal = self.windows.system_modal().filter(|&current| Some(current) != previous_modal);
        self.timers.remove_process(process);
        if self.writer_process == Some(process) {
            self.writer_process = None;
        }
        self.events.reset_process(process);
        self.pm_queues.reset_process(process);
        self.input.retain(|input, offered| input.process() != process
            && (offered || restored_modal.is_none_or(|(owner, _)| owner == input.process())));
        for (slot, transfer) in self.pm_call_transfers.iter_mut().enumerate() {
            if self.calls.sender(slot as u8).is_ok_and(|(owner, _)| owner == process) {
                *transfer = None;
            }
        }
        self.calls.reset_process(process);
        self.discard_viewers(|viewer| viewer.process == process);
        if self.clipboard.as_mut().is_some_and(|clipboard| clipboard.reset_process(process)) {
            self.enqueue_clipboard_draw(0);
        }
    }

    fn read_top_level(&self, output: &mut [u8]) -> Result<usize, u32> {
        let count = self.windows.top_level().count();
        let size = 4 + count * 16;
        let (header, records) = output.get_mut(..size).ok_or(EINVAL)?.split_at_mut(4);
        header.copy_from_slice(&(count as u32).to_le_bytes());
        for ((process, id, order), record) in self.windows.enumerated_top_level().zip(records.chunks_exact_mut(16)) {
            record[..4].copy_from_slice(&process.to_le_bytes());
            record[4..8].copy_from_slice(&id.to_le_bytes());
            record[8..12].copy_from_slice(&order.group.to_le_bytes());
            record[12..].copy_from_slice(&order.rank.to_le_bytes());
        }
        Ok(size)
    }

    fn read_layout_counts(&self, output: &mut [u8]) -> Result<usize, u32> {
        let output = output.get_mut(..8).ok_or(EINVAL)?;
        let (tiles, ordinary) = self.windows.layout_counts();
        output[..4].copy_from_slice(&tiles.to_le_bytes());
        output[4..].copy_from_slice(&ordinary.to_le_bytes());
        Ok(output.len())
    }

    fn write_top_level(&mut self, process: u32, offset: u64, bytes: &[u8]) -> Result<usize, u32> {
        let (header, entries) = bytes.split_at_checked(4).ok_or(EINVAL)?;
        let header = u32::from_le_bytes(header.try_into().unwrap());
        let named = header & USER_TOP_LEVEL_NAMED != 0;
        let text = header & USER_TOP_LEVEL_TEXT != 0;
        let bounds = header & USER_TOP_LEVEL_BOUNDS != 0;
        let tile_origins = header & USER_TOP_LEVEL_TILE_ORIGINS != 0;
        let count = (header & !(USER_TOP_LEVEL_NAMED | USER_TOP_LEVEL_TEXT | USER_TOP_LEVEL_BOUNDS | USER_TOP_LEVEL_TILE_ORIGINS)) as usize;
        let metadata_bytes = match (named, text) {
            (true, true) => USER_TOP_LEVEL_TEXT_RECORD_BYTES,
            (true, false) => USER_TOP_LEVEL_NAMED_RECORD_BYTES,
            (false, false) => 8,
            (false, true) => return Err(EINVAL),
        };
        let geometry_bytes = usize::from(bounds) * USER_TOP_LEVEL_BOUNDS_BYTES;
        let record_bytes = metadata_bytes + geometry_bytes + usize::from(tile_origins) * 8;
        if offset != 0 || count > MAX_WINDOWS || entries.len() != count * record_bytes {
            return Err(EINVAL);
        }
        let order = entries.chunks_exact(record_bytes).map(|entry| {
            let (entry, geometry) = entry.split_at(metadata_bytes);
            let (geometry, origin) = geometry.split_at(geometry_bytes);
            let pointer_bounds = if bounds {
                let edges: [i32; 4] = core::array::from_fn(|i| {
                    i32::from_le_bytes(geometry[4 * i..4 * i + 4].try_into().unwrap())
                });
                (edges != [0; 4]).then_some(edges)
            } else {
                None
            };
            let id = u32::from_le_bytes(entry[..4].try_into().unwrap());
            let placement = u32::from_le_bytes(entry[4..8].try_into().unwrap());
            let labels = if named {
                let (class, caption) = entry[10..USER_TOP_LEVEL_NAMED_RECORD_BYTES].split_at(USER_WINDOW_CLASS_BYTES);
                let custom_text = text && entry[9] & USER_TOP_LEVEL_CUSTOM_TEXT != 0;
                let length = usize::from(if text { entry[9] & !USER_TOP_LEVEL_CUSTOM_TEXT } else { entry[9] });
                let caption = caption.get(..length).ok_or(EINVAL)?;
                Some(WindowLabels {
                    class: class.get(..usize::from(entry[8])).ok_or(EINVAL)?,
                    caption,
                    raw_caption: if text {
                        &entry[USER_TOP_LEVEL_NAMED_RECORD_BYTES..][..length]
                    } else {
                        caption
                    },
                    custom_text,
                })
            } else {
                None
            };
            Ok(TopLevelUpdate {
                id,
                group: placement & !(USER_TOP_LEVEL_RAISE | USER_TOP_LEVEL_TILE),
                tile_origin: if placement & USER_TOP_LEVEL_TILE != 0 {
                    if !tile_origins { return Err(EINVAL); }
                    Some([i32::from_le_bytes(origin[..4].try_into().unwrap()), i32::from_le_bytes(origin[4..].try_into().unwrap())])
                } else { None },
                raise: placement & USER_TOP_LEVEL_RAISE != 0,
                labels,
                pointer_bounds,
            })
        });
        self.windows.replace_top_level(process, order)?;
        self.redraw_child_layers(false);
        Ok(bytes.len())
    }

    pub const fn with_parallel_port(mut self, send: fn(&[u8]) -> Result<usize, u32>, reset: fn()) -> Self {
        self.parallel = Some(ParallelPort { send, reset, owner: None });
        self
    }

    pub const fn with_speaker(mut self, submit: fn(u32, u32) -> Result<(), u32>) -> Self {
        self.speaker = Some(submit);
        self
    }

    pub const fn with_pointer_output(mut self, move_pointer: fn(u16, u16)) -> Self {
        self.pointer_output = Some(move_pointer);
        self
    }

    fn discard_viewers(&mut self, remove: impl Fn(ClipboardOwner) -> bool) {
        let events = &mut self.events;
        let clock = self.message_clock;
        let position = self.routed_pointer;
        let mut stamp = None;
        self.viewers.chain.discard(remove, |viewer, removed, next| {
            let stamp = *stamp.get_or_insert_with(|| SessionMessageStamp {
                time_us: clock().unwrap_or_default(), position,
            });
            events.change_viewer_link(viewer, removed, next, stamp);
        });
    }

    fn message_stamp(&self) -> Result<SessionMessageStamp, u32> {
        Ok(SessionMessageStamp { time_us: (self.message_clock)()?, position: self.routed_pointer })
    }

    fn pm_queue_time(&self, queue: u32) -> Result<u64, u32> {
        if self.pm_queues.has_timers(queue) { (self.message_clock)() } else { Ok(0) }
    }

    fn lock_pm_window(&mut self, process: u32, hwnd: u32, acquire: bool) -> Result<(), u32> {
        // A prepared scope freezes the hierarchy while WM_DESTROY runs.
        // Refuse further locks once destruction starts waiting for existing locks.
        if acquire && self.pm_queues.pending_destroys().any(|(queue, scope)| {
            self.pm_queues.pending_destroy(queue).is_some() && self.windows.pm_in_subtree(scope, hwnd)
        }) {
            return Err(EBUSY);
        }
        self.windows.lock_pm_window(process, hwnd, acquire)
    }

    fn pm_scope_contains(windows: &SessionWindows, queue: u32, scope: u32, hwnd: u32) -> bool {
        if scope == pm_queue::WHOLE_QUEUE_SCOPE {
            windows.pm_in_queue_scope(queue, hwnd)
        } else {
            windows.pm_in_subtree(scope, hwnd)
        }
    }

    fn pm_destruction_pending(queues: &pm_queue::Queues, windows: &SessionWindows, hwnd: u32) -> bool {
        queues.pending_destroys().any(|(queue, scope)| Self::pm_scope_contains(windows, queue, scope, hwnd))
    }

    fn pm_destruction_overlaps(&self, hwnd: u32, skip: Option<u32>) -> bool {
        self.pm_queues.pending_destroys().any(|(queue, scope)| {
            if Some(queue) == skip { return false; }
            if Self::pm_scope_contains(&self.windows, queue, scope, hwnd) { return true; }
            if scope == pm_queue::WHOLE_QUEUE_SCOPE {
                self.windows.pm_queue_scope(queue).into_iter().take_while(|&entry| entry != 0)
                    .any(|entry| self.windows.pm_in_subtree(hwnd, entry))
            } else {
                self.windows.pm_in_subtree(hwnd, scope)
            }
        })
    }

    fn rebind_pm_window_queue(&mut self, queue: u32, window: u32, target: u32) -> Result<(), u32> {
        let process = self.pm_queues.owner_for_window_request(queue)?;
        if self.pm_queues.bound_process(target)? != process { return Err(EPERM); }
        let previous = self.windows.pm_queue(window).ok_or(ENOENT)?;
        if target != previous && (self.pm_destruction_overlaps(window, None)
            || self.pm_queues.pending_destroys().any(|(queue, scope)| {
                queue == target && scope == pm_queue::WHOLE_QUEUE_SCOPE
            })
            || self.calls.pm_window_call_pending(window))
        {
            return Err(EBUSY);
        }
        self.windows.rebind_pm_window(process, window, target)
    }

    fn discard_pm_queue_windows(&mut self, queue: u32) {
        self.pm_cursor.remove_queue(queue);
        for hwnd in self.windows.reset_pm_queue(queue).into_iter().take_while(|&hwnd| hwnd != 0) {
            self.pm_queues.discard_window(hwnd);
            self.calls.remove_window(hwnd);
        }
        self.reap_pm_window_resources();
    }

    fn destroy_pm_window(&mut self, window: u32) -> Result<(), u32> {
        if self.windows.pm_subtree_locked(window) { return Err(EBUSY); }
        self.windows.expose_pm_parent(window)?;
        let children = self.windows.pm_window_snapshot(window, true)?;
        for hwnd in children.into_iter().rev().filter(|&hwnd| hwnd != 0).chain(core::iter::once(window)) {
            self.pm_cursor.remove_window(hwnd);
            self.pm_queues.discard_window(hwnd);
            self.calls.remove_window(hwnd);
            self.windows.release_pm(hwnd);
        }
        self.reap_pm_window_resources();
        Ok(())
    }

    fn pm_lock_ready(&self, queue: u32, request: crate::session_calls::PmLockRequest) -> bool {
        use crate::session_calls::PmLockRequest::*;
        match request {
            Update(window) => self.windows.pm_update_lock_available(queue)
                || window != 0 && !self.windows.pm_in_subtree(1, window),
            VisibleRegions(false) => true,
            VisibleRegions(true) | WaitForVisibleRegions => self.windows.pm_visibility_change(queue).is_ok(),
        }
    }

    // Keep the region scratch off the stack of unrelated 9P requests.
    #[inline(never)]
    fn read_pm_window_dc(&mut self, window: u32, cached: bool, lease: NonZeroU32, output: &mut [u8]) -> Result<usize, u32> {
        use super::pm_window_dc::{CLIP_RECTANGLE_BYTES, GEOMETRY_HEADER_BYTES};

        let (slot, dc) = self.windows.pm_window_dc_access(window, lease)?;
        let mut clip = dcpu32_gdi::Region::EMPTY;
        if let Some(read) = self.pm_window_dc_reads[slot].filter(|read| read.lease == lease) {
            let output = output.get_mut(..read.length).ok_or(EINVAL)?;
            self.pm_window_dc_reads[slot] = None;
            let geometry = self.pm_window_dc_span(window, cached, dc.clip_flags, read.position, read.length, &mut clip)?;
            let layers = self.child_layers.as_ref().ok_or(ENOENT)?;
            layers.read_pm_span(&self.display, geometry, read.position, &clip, output);
            return Ok(output.len());
        }
        let screen = [HGC_WIDTH as i32, HGC_HEIGHT as i32];
        let geometry = self.windows.pm_window_dc_geometry(window, cached, dc.clip_flags, screen, &mut clip)?;
        let clip = clip.rectangles();
        let length = GEOMETRY_HEADER_BYTES + clip.len() * CLIP_RECTANGLE_BYTES;
        let reply = output.get_mut(..length).ok_or(EINVAL)?;
        let [width, height] = geometry.size;
        let [x, y] = geometry.origin;
        for (field, value) in reply[..GEOMETRY_HEADER_BYTES].as_chunks_mut::<4>().0.iter_mut()
            .zip([width as u32, height as u32, x as u32, y as u32, clip.len() as u32, lease.get()])
        {
            *field = value.to_le_bytes();
        }
        for (record, rect) in reply[GEOMETRY_HEADER_BYTES..].chunks_exact_mut(CLIP_RECTANGLE_BYTES).zip(clip) {
            for (field, edge) in record.as_chunks_mut::<2>().0.iter_mut()
                .zip([rect.left, rect.top, rect.right, rect.bottom])
            {
                *field = (edge as u16).to_le_bytes();
            }
        }
        Ok(length)
    }

    #[inline(never)]
    fn write_pm_window_dc(&mut self, window: u32, cached: bool, lease: NonZeroU32, bytes: &[u8]) -> Result<usize, u32> {
        use super::pm_window_dc::{MAX_SPAN, READ_SPAN, SET_CACHE_CLIP, SPAN_HEADER_BYTES, WRITE_SPAN};

        let (slot, dc) = self.windows.pm_window_dc_access(window, lease)?;
        if self.pm_window_dc_reads[slot].is_some_and(|read| read.lease == lease) { return Err(EBUSY); }
        let (header, input) = bytes.split_first_chunk::<SPAN_HEADER_BYTES>().ok_or(EINVAL)?;
        let [op, x, y, length] = *header.as_chunks::<4>().0 else { unreachable!() };
        if u32::from_le_bytes(op) == SET_CACHE_CLIP && y == [0; 4] && length == [0; 4] && input.is_empty() {
            self.windows.set_pm_window_dc_clip(slot, u32::from_le_bytes(x))?;
            return Ok(bytes.len());
        }
        let position = [i32::from_le_bytes(x), i32::from_le_bytes(y)];
        let length = u32::from_le_bytes(length) as usize;
        if !(1..=MAX_SPAN).contains(&length) { return Err(EINVAL); }
        match u32::from_le_bytes(op) {
            READ_SPAN if input.is_empty() => {
                self.pm_window_dc_reads[slot] = Some(PmWindowDcRead { lease, position, length });
            }
            WRITE_SPAN if input.len() == length && input.iter().all(|&pel| pel <= 1) => {
                if !self.display.graphics_mode() { return Err(EBADF); }
                let mut clip = dcpu32_gdi::Region::EMPTY;
                let geometry = self.pm_window_dc_span(window, cached, dc.clip_flags, position, length, &mut clip)?;
                let layers = self.child_layers.as_mut().ok_or(ENOENT)?;
                layers.write_pm_span(
                    &self.windows, &mut self.display, dc.process, window, geometry, position, &clip, input,
                )?;
            }
            _ => return Err(EINVAL),
        }
        Ok(bytes.len())
    }

    fn pm_window_dc_span(
        &self, window: u32, cached: bool, flags: Option<u32>, [x, y]: [i32; 2], length: usize,
        clip: &mut dcpu32_gdi::Region,
    ) -> Result<crate::session_windows::PmWindowDcGeometry, u32> {
        let screen = [HGC_WIDTH as i32, HGC_HEIGHT as i32];
        let geometry = self.windows.pm_window_dc_geometry(window, cached, flags, screen, clip)?;
        let [width, height] = geometry.size;
        let valid = if geometry.parent_clip {
            let [ox, oy] = geometry.origin.map(i64::from);
            let screen_x = i64::from(x) + ox;
            let screen_y = i64::from(y) + oy;
            x.checked_add(length as i32).is_some()
                && screen_x >= 0 && screen_x + length as i64 <= i64::from(screen[0])
                && (0..i64::from(screen[1])).contains(&screen_y)
        } else {
            x >= 0 && y >= 0 && y < height && x < width && length <= (width - x) as usize
        };
        if !valid { return Err(EINVAL); }
        Ok(geometry)
    }

    fn pm_create_window(&mut self, queue: u32, data_bytes: u16, mut spec: PmWindowSpec<'_>) -> Result<u32, u32> {
        let process = self.pm_queues.owner_for_window_request(queue)?;
        if [spec.parent, spec.owner].into_iter().any(|window| {
            window != 0 && Self::pm_destruction_pending(&self.pm_queues, &self.windows, window)
        }) { return Err(EBUSY); }
        if data_bytes != 0 {
            let allocate = self.pm_data_allocate.ok_or(ENOSPC)?;
            let data = allocate(usize::from(data_bytes))?;
            data.zero(0, usize::from(data_bytes));
            spec.data = Some(data);
        }
        let hwnd = self.windows.reserve_pm_configured(process, queue, spec)?;
        self.pm_queues.set_reply(queue, hwnd);
        Ok(hwnd)
    }

    fn pm_clipboard_window(&self, window: u32) -> Result<Option<ClipboardOwner>, u32> {
        match window {
            0 => Ok(None),
            1 | pm_queue::HWND_OBJECT => Ok(Some(ClipboardOwner { process: 0, window })),
            _ => {
                if Self::pm_destruction_pending(&self.pm_queues, &self.windows, window) { return Err(EBUSY); }
                let target = self.windows.pm_queue(window).ok_or(ENOENT)?;
                let process = self.pm_queues.bound_process(target)?;
                Ok(Some(ClipboardOwner { process, window }))
            }
        }
    }

    fn pm_atom_request(&mut self, queue: u32, header: &[u8; 12], name: &[u8]) -> Result<usize, u32> {
        use pm_queue::*;

        let process = self.pm_queues.query_process(queue)?;
        let [arg, _, table] = header.as_chunks::<4>().0 else { unreachable!() };
        let [operation, atom] = arg.as_chunks::<2>().0 else { unreachable!() };
        let operation = u16::from_le_bytes(*operation);
        let atom = u16::from_le_bytes(*atom);
        let table = u32::from_le_bytes(*table);
        if !matches!(operation, ATOM_ADD_NAME | ATOM_FIND_NAME) && !name.is_empty() {
            return Err(EINVAL);
        }
        let reply = match operation {
            ATOM_CREATE_TABLE if table == 0 && atom == 0 => self.atoms.create(process)?,
            ATOM_SYSTEM_TABLE if table == 0 && atom == 0 => SYSTEM_TABLE,
            ATOM_DESTROY_TABLE if atom == 0 => {
                self.atoms.destroy(process, table)?;
                0
            }
            ATOM_ADD_NAME | ATOM_FIND_NAME if atom == 0 =>
                u32::from(self.atoms.resolve_name(process, table, name, operation == ATOM_ADD_NAME)?),
            ATOM_ADD_ID | ATOM_FIND_ID =>
                u32::from(self.atoms.resolve_id(process, table, atom, operation == ATOM_ADD_ID)?),
            ATOM_DELETE => {
                self.atoms.delete(process, table, atom)?;
                0
            }
            ATOM_USAGE => u32::from(self.atoms.usage(process, table, atom)?),
            ATOM_LENGTH => u32::from(self.atoms.length(process, table, atom)?),
            ATOM_NAME => {
                let name = self.atoms.name(process, table, atom)?;
                self.pm_queues.set_atom_name_reply(queue, name);
                return Ok(header.len());
            }
            _ => return Err(EINVAL),
        };
        self.pm_queues.set_reply(queue, reply);
        Ok(header.len() + name.len())
    }

    fn decode_pm_placement(record: &[u8; pm_queue::POSITION_FIELDS_BYTES]) -> Result<crate::session_windows::PmPlacement, u32> {
        use pm_queue::PmFramePlacement;
        let [flags, window, x, y, width, height, behind, restore_xy, restore_size] =
            *record.as_chunks::<4>().0 else { unreachable!() };
        let flags = u32::from_le_bytes(flags);
        let frame = match flags & !3 {
            0 => PmFramePlacement::Unchanged,
            mode @ (4 | 12) => {
                let [x, y] = restore_xy.as_chunks::<2>().0 else { unreachable!() };
                let [width, height] = restore_size.as_chunks::<2>().0 else { unreachable!() };
                let restore = [*x, *y, *width, *height].map(i16::from_le_bytes);
                if mode == 12 { PmFramePlacement::Minimize(restore) } else { PmFramePlacement::Maximize(restore) }
            }
            8 => PmFramePlacement::Restore,
            _ => return Err(EINVAL),
        };
        Ok(crate::session_windows::PmPlacement {
            window: u32::from_le_bytes(window), bounds: [x, y, width, height].map(i32::from_le_bytes),
            visible: flags & 1 != 0, redraw: flags & 2 != 0, behind: u32::from_le_bytes(behind),
            frame,
            copy: None,
        })
    }

    fn decode_resize_pm_placement(record: &[u8; pm_queue::RESIZE_POSITION_FIELDS_BYTES]) -> Result<crate::session_windows::PmPlacement, u32> {
        let (position, copy) = record.split_first_chunk::<{pm_queue::POSITION_FIELDS_BYTES}>().unwrap();
        let mut placement = Self::decode_pm_placement(position)?;
        placement.copy = pm_queue::PmResizeCopy::decode(copy.try_into().unwrap())?;
        Ok(placement)
    }

    fn decode_legacy_pm_placement(
        record: &[u8; pm_queue::LEGACY_POSITION_FIELDS_BYTES],
    ) -> Result<crate::session_windows::PmPlacement, u32> {
        if u32::from_le_bytes(record[..4].try_into().unwrap()) > 3 { return Err(EINVAL); }
        let mut extended = [0; pm_queue::POSITION_FIELDS_BYTES];
        extended[..pm_queue::LEGACY_POSITION_FIELDS_BYTES].copy_from_slice(record);
        Self::decode_pm_placement(&extended)
    }

    #[inline(never)]
    fn invalidate_pm_rect_with_scope(
        &mut self, queue: u32, window: u32, bounds: Option<[i32; 4]>, children: bool,
    ) -> Result<(), u32> {
        let region = bounds.map(|[left, bottom, right, top]| {
            dcpu32_gdi::Region::rectangle(dcpu32_gdi::Rect::new(left, bottom, right, top))
        });
        self.invalidate_pm_region(queue, window, region.as_ref(), children)
    }

    fn invalidate_pm_region(
        &mut self, queue: u32, window: u32, region: Option<&dcpu32_gdi::Region>, children: bool,
    ) -> Result<(), u32> {
        self.save_pm_invalidation(queue, window, region, children)?;
        self.pm_queues.set_window_reply(queue, pm_queue::WindowReply::SyncPaintScope);
        Ok(())
    }

    fn save_pm_invalidation(
        &mut self, queue: u32, window: u32, region: Option<&dcpu32_gdi::Region>, children: bool,
    ) -> Result<(), u32> {
        let descendants = self.windows.pm_window_snapshot(window, children)?;
        let scope = pm_queue::Queues::allocate_paint_scope(self.pm_data_allocate)?;
        let targets = self.windows.invalidate_pm_region(window, region, children, [HGC_WIDTH as i32, HGC_HEIGHT as i32])?;
        let ordered = core::iter::once(window).chain(descendants).filter(|target| {
            *target != 0 && targets.contains(target) && self.windows.pm_queue(*target) == Some(queue)
        });
        self.pm_queues.save_paint_scope(queue, Some(scope), ordered);
        Ok(())
    }

    #[inline(never)]
    fn scroll_pm_window(
        &mut self, queue: u32, window: u32, delta: dcpu32_gdi::Point, flags: u32,
        area: Option<dcpu32_gdi::Rect>, clip: Option<dcpu32_gdi::Rect>,
    ) -> Result<(), u32> {
        use crate::session_windows::{scroll::ScrollPlan, PmDamage};
        use dcpu32_gdi::{Rect, Region};

        self.pm_queues.owner_for_window_request(queue)?;
        if window != 1 && self.windows.pm_queue(window) != Some(queue) { return Err(EPERM); }
        let screen = [HGC_WIDTH as i32, HGC_HEIGHT as i32];
        let [width, height] = self.windows.pm_client_size(window, screen).ok_or(ENOENT)?;
        let backing = self.child_layers.as_ref().map_or_else(Rect::default, |layers| layers.pm_scroll_backing(window, height));
        let plan = ScrollPlan::new(Rect::new(0, 0, width, height), area, clip, delta);
        let mut copied = Region::EMPTY;
        let mut exposed = Region::EMPTY;
        plan.regions(backing, self.windows.pm_damage_rectangles(window)?, &mut copied, &mut exposed)?;
        let damage = PmDamage::from_rectangles(exposed.rectangles().iter().map(|rect| {
            [rect.left, rect.top, rect.right, rect.bottom]
        }))?;
        if flags & pm_queue::SW_INVALIDATERGN != 0 && !exposed.rectangles().is_empty() {
            self.save_pm_invalidation(queue, window, Some(&exposed), true)?;
        } else {
            self.pm_queues.save_paint_scope(queue, None, core::iter::empty());
        }
        if !self.windows.pm_output_locked(window) {
            if let Some(layers) = self.child_layers.as_mut() {
                layers.scroll_pm_surface(window, height, plan.delta, &copied);
            }
            if !copied.rectangles().is_empty() { self.redraw_child_layers(true); }
        }
        self.pm_cursor.translate(window, [delta.x, delta.y]);
        self.pm_queues.begin_damage_region(queue, damage, false)
    }

    fn pm_queue_request(&mut self, queue: u32, bytes: &[u8]) -> Result<usize, u32> {
        if let Some(op) = bytes.get(4..8).map(|op| u32::from_le_bytes(op.try_into().unwrap())) {
            if op == pm_queue::POINT_HIT_CANDIDATE {
                return self.pm_point_hit_candidate(queue, bytes);
            }
            if op == pm_queue::BEGIN_TRACK_RECT && bytes.len() >= pm_queue::TRACK_RECT_HEADER_BYTES
                || op == pm_queue::UPDATE_TRACK_RECT && bytes.len() == pm_queue::TRACK_RECT_UPDATE_BYTES
                || op == pm_queue::END_TRACK_RECT && bytes.len() == 8
            {
                return self.pm_track_request(queue, op, bytes);
            }
        }
        if let Ok(record) = <&[u8; pm_queue::SCROLL_WINDOW_BYTES]>::try_from(bytes) {
            let fields: [[u8; 4]; 14] = record.as_chunks::<4>().0.try_into().unwrap();
            let [flags, op, window, present, dx, dy, al, ab, ar, at, cl, cb, cr, ct] = fields.map(u32::from_le_bytes);
            if op == pm_queue::SCROLL_WINDOW {
                if present > 3 || flags & !(pm_queue::SW_SCROLLCHILDREN | pm_queue::SW_INVALIDATERGN) != 0 {
                    return Err(EINVAL);
                }
                let rect = |words: [u32; 4]| {
                    let [l, b, r, t] = words.map(|word| word as i32);
                    dcpu32_gdi::Rect::new(l, b, r, t)
                };
                self.scroll_pm_window(queue, window, dcpu32_gdi::Point::new(dx as i32, dy as i32), flags,
                    (present & 1 != 0).then(|| rect([al, ab, ar, at])),
                    (present & 2 != 0).then(|| rect([cl, cb, cr, ct])))?;
                return Ok(record.len());
            }
        }
        if let Ok(record) = <&[u8; pm_queue::FRAME_RECT_REPLY_BYTES]>::try_from(bytes) {
            let (header, rect) = record.split_first_chunk::<12>().unwrap();
            let [token, operation, result] = header.as_chunks::<4>().0 else { unreachable!() };
            if u32::from_le_bytes(*operation) == pm_queue::REPLY_FRAME_RECT {
                self.pm_queues.owner_for_window_request(queue)?;
                self.calls.reply_pm_rect(queue, u32::from_le_bytes(*token), pm_queue::PM_CALC_FRAME_RECT,
                    i32::from_le_bytes(*result), rect.try_into().unwrap())?;
                return Ok(bytes.len());
            }
        }
        if let Ok(record) = <&[u8; pm_queue::WINDOW_POS_REPLY_BYTES]>::try_from(bytes) {
            let (header, position) = record.split_first_chunk::<12>().unwrap();
            let [token, operation, result] = header.as_chunks::<4>().0 else { unreachable!() };
            if u32::from_le_bytes(*operation) == pm_queue::REPLY_WINDOW_POSITION {
                self.pm_queues.owner_for_window_request(queue)?;
                let token = u32::from_le_bytes(*token);
                if matches!(self.calls.pm_payload_argument(queue, token, pm_queue::PM_WINDOW_POSITIONS)?,
                    9 | pm_queue::PREPARE_WINDOW_POSITION | pm_queue::COLLECT_WINDOW_POSITIONS)
                { return Err(EINVAL); }
                self.calls.reply_pm_payload(queue, token, pm_queue::PM_WINDOW_POSITIONS, i32::from_le_bytes(*result), position)?;
                return Ok(record.len());
            }
        }
        if let Ok(record) = <&[u8; pm_queue::WINDOW_POS_PAIR_REPLY_BYTES]>::try_from(bytes) {
            let (header, positions) = record.split_first_chunk::<12>().unwrap();
            let [token, operation, result] = header.as_chunks::<4>().0 else { unreachable!() };
            if u32::from_le_bytes(*operation) == pm_queue::REPLY_WINDOW_POSITION_PAIR {
                self.pm_queues.owner_for_window_request(queue)?;
                let token = u32::from_le_bytes(*token);
                if self.calls.pm_payload_argument(queue, token, pm_queue::PM_WINDOW_POSITIONS)? != 9 { return Err(EINVAL); }
                self.calls.reply_pm_payload(queue, token, pm_queue::PM_WINDOW_POSITIONS, i32::from_le_bytes(*result), positions)?;
                return Ok(record.len());
            }
        }
        if let Some((header, payload)) = bytes.split_first_chunk::<12>() {
            let [token, operation, result] = header.as_chunks::<4>().0 else { unreachable!() };
            if u32::from_le_bytes(*operation) == pm_queue::REPLY_PREPARED_POSITION {
                self.pm_queues.owner_for_window_request(queue)?;
                let token = u32::from_le_bytes(*token);
                let result = i32::from_le_bytes(*result);
                if payload.len() != pm_queue::PREPARED_POSITION_BYTES || !matches!(result, 0 | 1)
                    || self.calls.pm_payload_argument(queue, token, pm_queue::PM_WINDOW_POSITIONS)? != pm_queue::PREPARE_WINDOW_POSITION
                { return Err(EINVAL); }
                self.calls.reply_pm_payload(queue, token, pm_queue::PM_WINDOW_POSITIONS, result, payload)?;
                return Ok(bytes.len());
            }
        }
        if let Ok(record) = <&[u8; pm_queue::CREATE_CURSOR_BYTES]>::try_from(bytes) {
            let [op, window, x, y, w, h, flags, clipped, l, b, r, t] = record.as_chunks::<4>().0 else { unreachable!() };
            if u32::from_le_bytes(*op) == pm_queue::CREATE_CURSOR {
                self.pm_queues.owner_for_window_request(queue)?;
                let window = u32::from_le_bytes(*window);
                if window != 1 && self.windows.pm_queue(window) != Some(queue) { return Err(EPERM); }
                let clip = match u32::from_le_bytes(*clipped) {
                    0 => None,
                    1 => Some([*l, *b, *r, *t].map(i32::from_le_bytes)),
                    _ => return Err(EINVAL),
                };
                let shape = CursorShape { window, bounds: [*x, *y, *w, *h].map(i32::from_le_bytes),
                    clip, flags: u32::from_le_bytes(*flags) };
                self.pm_cursor.create(queue, shape, [self.pm_sys_value(26), self.pm_sys_value(27)], (self.message_clock)()?)?;
                return Ok(bytes.len());
            }
        }
        if let Some((header, payload)) = bytes.split_first_chunk::<{pm_queue::TEXT_REQUEST_BYTES}>() {
            let [token, operation, offset, length] = header.as_chunks::<4>().0 else { unreachable!() };
            if u32::from_le_bytes(*operation) == pm_queue::WRITE_SAVED_POSITIONS {
                let (token, offset, length) = (u32::from_le_bytes(*token), u32::from_le_bytes(*offset) as usize,
                    u32::from_le_bytes(*length) as usize);
                if payload.len() != length || length % pm_queue::WINDOW_POS_BYTES != 0 { return Err(EINVAL); }
                self.pm_queues.owner_for_window_request(queue)?;
                let slot = self.pm_saved_positions_slot(queue, token)?;
                self.upload_pm_transfer_chunk(slot, PmTransferKind::SavedPositions, offset, payload)?;
                return Ok(bytes.len());
            }
            if operation == &pm_queue::WRITE_WINDOW_TEXT_CHUNK.to_le_bytes() {
                if u32::from_le_bytes(*length) as usize != payload.len() { return Err(EINVAL); }
                self.pm_queues.owner_for_window_request(queue)?;
                self.upload_pm_queried_text(queue, u32::from_le_bytes(*token), u32::from_le_bytes(*offset) as usize, payload)?;
                return Ok(bytes.len());
            }
        }
        if let Ok(request) = <&[u8; pm_queue::TEXT_REQUEST_BYTES]>::try_from(bytes) {
            let [token, operation, offset, length] = request.as_chunks::<4>().0 else { unreachable!() };
            if operation == &pm_queue::READ_WINDOW_TEXT_CHUNK.to_le_bytes() {
                let (token, offset, length) = (u32::from_le_bytes(*token), u32::from_le_bytes(*offset) as usize,
                    u32::from_le_bytes(*length) as usize);
                self.pm_queues.owner_for_window_request(queue)?;
                if !(1..=pm_queue::TEXT_CHUNK_BYTES).contains(&length) { return Err(EINVAL); }
                let slot = self.calls.pm_delivered_slot(queue, token, pm_queue::PM_SET_WINDOW_TEXT)?;
                let transfer = self.pm_call_transfers[slot].as_ref().ok_or(ENOENT)?;
                if offset > transfer.length || length > transfer.length - offset { return Err(EINVAL); }
                self.pm_queues.set_window_reply(queue, pm_queue::WindowReply::WindowTextChunk { token, offset, length });
                return Ok(request.len());
            }
        }
        if let Some((header, states)) = bytes.split_first_chunk::<12>() {
            if header == &pm_queue::window_relation(pm_queue::SET_KEY_STATE_TABLE, 1, 0) {
                let states = states.try_into().map_err(|_| EINVAL)?;
                self.pm_queues.set_key_state_table(queue, states)?;
                return Ok(bytes.len());
            }
        }
        if let Some((header, name)) = bytes.split_first_chunk::<12>() {
            if header[4..8] == pm_queue::ATOM_REQUEST.to_le_bytes() {
                return self.pm_atom_request(queue, header, name);
            }
        }
        if let Some((header, class)) = bytes.split_first_chunk::<20>() {
            let [id, operation, parent, style, owner] = *header.as_chunks::<4>().0 else { unreachable!() };
            let operation = u32::from_le_bytes(operation);
            if matches!(operation, pm_queue::CREATE_NAMED_WINDOW | pm_queue::CREATE_HIT_TEST_WINDOW) {
                if class.is_empty() || class.len() >= pm_queue::CLASS_NAME_BYTES || class.contains(&0) {
                    return Err(EINVAL);
                }
                let [child_id, data_bytes] = id.as_chunks::<2>().0 else { unreachable!() };
                let (child_id, data_bytes) = (u16::from_le_bytes(*child_id), u16::from_le_bytes(*data_bytes));
                let window = self.pm_create_window(queue, data_bytes, PmWindowSpec {
                    parent: u32::from_le_bytes(parent), owner: u32::from_le_bytes(owner),
                    child_id, style: u32::from_le_bytes(style), class, data: None,
                })?;
                if operation == pm_queue::CREATE_HIT_TEST_WINDOW { self.windows.enable_pm_hit_test(window); }
                return Ok(bytes.len());
            }
        }
        if let Ok(record) = <&[u8; 20]>::try_from(bytes) {
            let [flags, op, hwnd, x, y] = record.as_chunks::<4>().0 else { unreachable!() };
            let flags = u32::from_le_bytes(*flags);
            let operation = u32::from_le_bytes(*op);
            let hwnd = u32::from_le_bytes(*hwnd);
            if operation == pm_queue::SET_WINDOW_BITS && flags <= u32::from(u16::MAX) {
                let process = self.pm_queues.query_process(queue)?;
                let index = flags as i16;
                let mask = u32::from_le_bytes(*y);
                let current = self.windows.query_pm_data(hwnd, index, 4)?;
                let value = (current & !mask) | (u32::from_le_bytes(*x) & mask);
                if index == -2 && (current ^ value) & (1 << 31) != 0 {
                    self.windows.pm_visibility_change(queue)?;
                }
                if index == -4 {
                    self.rebind_pm_window_queue(queue, hwnd, value)?;
                } else {
                    self.windows.set_pm_data(process, hwnd, index, 4, value)?;
                }
                if index == -2 { self.redraw_child_layers(false); }
                self.pm_queues.set_reply(queue, 1);
                return Ok(record.len());
            }
            if operation == pm_queue::RESERVE_ICON_POSITION {
                if flags > 1 { return Err(EINVAL); }
                let process = self.pm_queues.owner_for_window_request(queue)?;
                if Self::pm_destruction_pending(&self.pm_queues, &self.windows, hwnd) { return Err(EBUSY); }
                let preferred = (flags != 0).then(|| [i32::from_le_bytes(*x), i32::from_le_bytes(*y)]);
                let screen = [HGC_WIDTH as i32, HGC_HEIGHT as i32];
                let icon = [self.pm_sys_value(38), self.pm_sys_value(39)];
                let placement = self.windows.reserve_pm_icon_position(process, hwnd, preferred, screen, icon)?;
                self.pm_queues.set_rect_reply(queue, placement);
                return Ok(record.len());
            }
            if operation != pm_queue::WINDOW_FROM_POINT || flags > 3 {
                return Err(EINVAL);
            }
            let process = self.pm_queues.query_process(queue)?;
            let point = [*x, *y].map(|coord| i32::from(i32::from_le_bytes(coord) as i16));
            let hit = self.windows.pm_window_from_point(hwnd, point, flags & 1 != 0, [HGC_WIDTH as i32, HGC_HEIGHT as i32]);
            if let Some(window) = hit.filter(|_| flags & 2 != 0) {
                self.lock_pm_window(process, window, true)?;
            }
            self.pm_queues.set_reply(queue, hit.unwrap_or_default());
            return Ok(record.len());
        }
        if let Some(fields) = bytes.strip_prefix(&pm_queue::POSITION_BATCH_HEADER) {
            let (records, tail) = fields.as_chunks::<{pm_queue::LEGACY_POSITION_FIELDS_BYTES}>();
            if records.is_empty() || !tail.is_empty() { return Err(EINVAL); }
            self.pm_queues.owner_for_window_request(queue)?;
            self.windows.pm_visibility_change(queue)?;
            self.windows.position_pm_batch(queue, records.iter().map(Self::decode_legacy_pm_placement))?;
            self.redraw_child_layers(false);
            return Ok(bytes.len());
        }
        if let Some(fields) = bytes.strip_prefix(&pm_queue::FRAME_POSITION_BATCH_HEADER) {
            let (records, tail) = fields.as_chunks::<{pm_queue::POSITION_FIELDS_BYTES}>();
            if records.is_empty() || !tail.is_empty() { return Err(EINVAL); }
            self.pm_queues.owner_for_window_request(queue)?;
            self.windows.pm_visibility_change(queue)?;
            let screen = [HGC_WIDTH as i32, HGC_HEIGHT as i32];
            let icon = [self.pm_sys_value(38), self.pm_sys_value(39)];
            self.windows.position_pm_batch_with_icons(queue, records.iter().map(Self::decode_pm_placement), screen, icon,
                crate::session_windows::PmPlacementAccess::Queue)?;
            self.redraw_child_layers(false);
            return Ok(bytes.len());
        }
        if let Some(fields) = bytes.strip_prefix(&pm_queue::REGION_CHUNK) {
            if let Some(upload) = self.pm_queues.append_region(queue, fields)? {
                if !upload.invalidate && upload.window != 1 && self.windows.pm_queue(upload.window) != Some(queue) {
                    return Err(EPERM);
                }
                let region = dcpu32_gdi::Region::from_disjoint_rects(upload.rectangles.records().map(|record| {
                    let [left, bottom, right, top] = core::array::from_fn(|i| {
                        i32::from_le_bytes(record.as_chunks::<4>().0[i])
                    });
                    dcpu32_gdi::Rect::new(left, bottom, right, top)
                })).map_err(|_| EINVAL)?;
                if upload.invalidate {
                    self.invalidate_pm_region(queue, upload.window, Some(&region), upload.children)?;
                } else {
                    self.windows.validate_pm_region(upload.window, &region, upload.children)?;
                }
            }
            return Ok(bytes.len());
        }
        if let Some(fields) = bytes.strip_prefix(&pm_queue::POSITION_BATCH_CHUNK) {
            self.windows.pm_visibility_change(queue)?;
            if let Some(upload) = self.pm_queues.append_positions(queue, fields)? {
                let screen = [HGC_WIDTH as i32, HGC_HEIGHT as i32];
                let icon = [self.pm_sys_value(38), self.pm_sys_value(39)];
                use crate::session_windows::PmPlacementAccess;
                let access = match upload.scope() {
                    pm_queue::OWNED_POSITION_BATCH_VERSION => PmPlacementAccess::Owned,
                    pm_queue::PROCESS_POSITION_BATCH_VERSION => PmPlacementAccess::Process(self.pm_queues.owner_for_window_request(queue)?),
                    pm_queue::SESSION_POSITION_BATCH_VERSION => PmPlacementAccess::Siblings { parent: upload.parent },
                    _ => PmPlacementAccess::Queue,
                };
                let mut layers = self.child_layers.as_deref_mut();
                self.windows.position_pm_batch_preserving_pixels(
                    queue, upload.records.records().map(|record| Self::decode_resize_pm_placement(&record)),
                    screen, icon, access, |window, old_height, size, copy, dirty| {
                        layers.as_deref_mut()?.resize_pm_surface(window, old_height, size, copy, dirty)
                    },
                )?;
                self.redraw_child_layers(false);
            }
            return Ok(bytes.len());
        }
        if bytes == pm_queue::CANCEL_POSITION_BATCH {
            self.pm_queues.cancel_position_batch(queue)?;
            return Ok(bytes.len());
        }
        if let Ok(record) = <&[u8; 32]>::try_from(bytes) {
            let [flags, op, hwnd, x, y, width, height, behind] = *record.as_chunks::<4>().0 else { unreachable!() };
            let hwnd = u32::from_le_bytes(hwnd);
            let flags = u32::from_le_bytes(flags);
            let bounds = [x, y, width, height].map(i32::from_le_bytes);
            if u32::from_le_bytes(op) != pm_queue::POSITION_WINDOW || flags & !3 != 0
                || bounds[2] < 0 || bounds[3] < 0
            {
                return Err(EINVAL);
            }
            self.pm_queues.owner_for_window_request(queue)?;
            if self.windows.pm_queue(hwnd) != Some(queue) { return Err(EPERM); }
            if flags & 1 != 0 || !self.windows.pm_initial_hidden_position(hwnd) {
                self.windows.pm_visibility_change(queue)?;
            }
            self.windows.position_pm(hwnd, bounds, flags & 1 != 0, flags & 2 != 0, u32::from_le_bytes(behind))?;
            self.redraw_child_layers(false);
            return Ok(record.len());
        }
        if let Ok(record) = <&[u8; 28]>::try_from(bytes) {
            let [mode, op, hwnd, left, bottom, right, top] = *record.as_chunks::<4>().0 else { unreachable!() };
            let hwnd = u32::from_le_bytes(hwnd);
            let mode = u32::from_le_bytes(mode);
            let operation = u32::from_le_bytes(op);
            if !matches!(operation, pm_queue::INVALIDATE_WINDOW | pm_queue::VALIDATE_WINDOW)
                || mode > (3 | pm_queue::INVALIDATE_RECT_PAINT_SCOPE)
                || (operation == pm_queue::VALIDATE_WINDOW && mode > 3)
            {
                return Err(EINVAL);
            }
            self.pm_queues.owner_for_window_request(queue)?;
            if !matches!(hwnd, 1 | 2) && self.windows.pm_queue(hwnd) != Some(queue) {
                return Err(EPERM);
            }
            let bounds = (mode & 1 != 0).then(|| [left, bottom, right, top].map(i32::from_le_bytes));
            match operation {
                pm_queue::INVALIDATE_WINDOW => {
                    let children = mode & 2 != 0;
                    let want_scope = mode & pm_queue::INVALIDATE_RECT_PAINT_SCOPE != 0;
                    if want_scope && self.windows.pm_has_synchronous_damage_target(hwnd, children) {
                        self.invalidate_pm_rect_with_scope(queue, hwnd, bounds, children)?;
                    } else {
                        if hwnd == 1 {
                            self.windows.invalidate_pm_desktop_rect(bounds, children, [HGC_WIDTH as i32, HGC_HEIGHT as i32])?;
                        } else {
                            self.windows.invalidate_pm(hwnd, bounds, children)?;
                        }
                        if want_scope {
                            self.pm_queues.save_paint_scope(queue, None, core::iter::empty());
                            self.pm_queues.set_window_reply(queue, pm_queue::WindowReply::SyncPaintScope);
                        }
                    }
                }
                pm_queue::VALIDATE_WINDOW if bounds.is_some() => self.windows.validate_pm_rect(hwnd, bounds, mode & 2 != 0)?,
                _ => return Err(EINVAL),
            }
            return Ok(record.len());
        }
        if let Ok(record) = <&[u8; 16]>::try_from(bytes) {
            let [id, operation, window, interval] = *record.as_chunks::<4>().0 else { unreachable!() };
            let operation = u32::from_le_bytes(operation);
            let window = u32::from_le_bytes(window);
            if matches!(operation, pm_queue::CREATE_WINDOW | pm_queue::SET_WINDOW_DATA) {
                let [first, last] = id.as_chunks::<2>().0 else { unreachable!() };
                let (first, last) = (u16::from_le_bytes(*first), u16::from_le_bytes(*last));
                let value = u32::from_le_bytes(interval);
                if operation == pm_queue::CREATE_WINDOW {
                    self.pm_create_window(queue, last, PmWindowSpec {
                        parent: window, child_id: first, style: value, ..PmWindowSpec::default()
                    })?;
                } else {
                    let process = self.pm_queues.query_process(queue)?;
                    if (first as i16, last) == (-2, 4)
                        && (self.windows.query_pm_data(window, -2, 4)? ^ value) & (1 << 31) != 0
                    {
                        self.windows.pm_visibility_change(queue)?;
                    }
                    if (first as i16, last) == (-4, 4) {
                        self.rebind_pm_window_queue(queue, window, value)?;
                    } else {
                        self.windows.set_pm_data(process, window, first as i16, usize::from(last), value)?;
                    }
                    if (first as i16, last) == (-2, 4) { self.redraw_child_layers(false); }
                    self.pm_queues.set_reply(queue, 1);
                }
                return Ok(record.len());
            }
            if operation == pm_queue::SET_WINDOW_PARENT {
                self.pm_queues.query_process(queue)?;
                let redraw = u32::from_le_bytes(id);
                let parent = u32::from_le_bytes(interval);
                if redraw > 1 { return Err(EINVAL); }
                if self.pm_destruction_overlaps(window, None)
                    || Self::pm_destruction_pending(&self.pm_queues, &self.windows, parent)
                {
                    return Err(EBUSY);
                }
                self.windows.pm_visibility_change(queue)?;
                self.windows.reparent_pm_window(window, parent, redraw != 0)?;
                self.redraw_child_layers(false);
                self.pm_queues.set_reply(queue, 1);
                return Ok(record.len());
            }
            if operation == pm_queue::ENUM_DIALOG_ITEM {
                let process = self.pm_queues.query_process(queue)?;
                let [code, lock] = id.as_chunks::<2>().0 else { unreachable!() };
                let (code, lock) = (u16::from_le_bytes(*code), u16::from_le_bytes(*lock));
                if lock > 1 { return Err(EINVAL); }
                let item = self.windows.enum_pm_dialog_item(window, u32::from_le_bytes(interval), code);
                if let Some(hwnd) = item.filter(|_| lock != 0) {
                    self.lock_pm_window(process, hwnd, true)?;
                }
                self.pm_queues.set_reply(queue, item.unwrap_or_default());
                return Ok(record.len());
            }
            if operation != pm_queue::START_TIMER { return Err(EINVAL); }
            self.pm_queues.owner_for_window_request(queue)?;
            if window != 0 && self.windows.pm_queue(window) != Some(queue) {
                return Err(EPERM);
            }
            let id = u16::try_from(u32::from_le_bytes(id)).map_err(|_| EINVAL)?;
            let id = self.pm_queues.start_timer(queue, window, id, u32::from_le_bytes(interval), (self.message_clock)()?)?;
            self.pm_queues.set_reply(queue, u32::from(id));
            return Ok(record.len());
        }
        let window = match <&[u8; 12]>::try_from(bytes) {
            Ok(record) => {
                let [range, operation, window] = *record.as_chunks::<4>().0 else { unreachable!() };
                let operation = u32::from_le_bytes(operation);
                let window = u32::from_le_bytes(window);
                if operation == pm_queue::SUPPRESS_PAINT_CURSOR {
                    let owner = u32::from_le_bytes(range);
                    if !matches!(window, 1 | 2) && self.windows.pm_queue(window) != Some(owner) {
                        return Err(EPERM);
                    }
                    self.pm_queues.hold_paint_cursor(queue, owner, window)?;
                    return Ok(record.len());
                }
                if operation == pm_queue::QUERY_CURSOR && range == [0; 4] {
                    self.pm_queues.query_process(queue)?;
                    if window != 1 { return Err(EINVAL); }
                    let shape = self.pm_cursor.shape().ok_or(ENOENT)?;
                    let [x, y, w, h] = shape.bounds;
                    let [l, b, r, t] = shape.clip.unwrap_or_default();
                    let mut reply = [0; pm_queue::CURSOR_INFO_BYTES];
                    for (dst, word) in reply.as_chunks_mut::<4>().0.iter_mut().zip([
                        shape.window, x as u32, y as u32, w as u32, h as u32, shape.flags, l as u32, b as u32, r as u32, t as u32,
                    ]) {
                        *dst = word.to_le_bytes();
                    }
                    self.pm_queues.set_window_reply(queue, pm_queue::WindowReply::CursorInfo(reply));
                    return Ok(record.len());
                }
                if matches!(operation, pm_queue::QUERY_UPDATE_REGION | pm_queue::QUERY_EXCLUDED_DAMAGE) && range == [0; 4] {
                    self.pm_queues.query_process(queue)?;
                    let whole = operation == pm_queue::QUERY_EXCLUDED_DAMAGE
                        && self.windows.pm_damage_covers_client(window, [HGC_WIDTH as i32, HGC_HEIGHT as i32]);
                    let damage = if whole {
                        crate::session_windows::PmDamage::Empty
                    } else {
                        self.windows.snapshot_pm_damage(window)?
                    };
                    self.pm_queues.begin_damage_region(queue, damage, whole)?;
                    return Ok(record.len());
                }
                if operation == pm_queue::SYNC_PAINT_READY {
                    let scope = u32::from_le_bytes(range);
                    if scope > 1 { return Err(EINVAL); }
                    self.pm_queues.owner_for_window_request(queue)?;
                    let ready = (scope == 1 || self.windows.pm_queue(window) == Some(queue))
                        && self.windows.pm_sync_paint_ready(window, [HGC_WIDTH as i32, HGC_HEIGHT as i32]);
                    self.pm_queues.set_reply(queue, u32::from(ready));
                    return Ok(record.len());
                }
                if matches!(operation, pm_queue::BEGIN_VALIDATE_REGION | pm_queue::BEGIN_INVALIDATE_REGION) {
                    self.pm_queues.owner_for_window_request(queue)?;
                    let invalidate = operation == pm_queue::BEGIN_INVALIDATE_REGION;
                    if invalidate {
                        if !self.windows.pm_exists(window) { return Err(ENOENT); }
                    } else if !matches!(window, 1 | 2) && self.windows.pm_queue(window) != Some(queue) {
                        return Err(EPERM);
                    }
                    let fields = range.as_chunks::<2>().0;
                    let children = u16::from_le_bytes(fields[0]);
                    let count = u16::from_le_bytes(fields[1]);
                    let whole = invalidate && count == pm_queue::WHOLE_UPDATE_REGION;
                    if children > 1 || (!whole && usize::from(count) > dcpu32_gdi::Region::RECTANGLE_LIMIT) {
                        return Err(EINVAL);
                    }
                    let entries = if whole { 0 } else { usize::from(count) };
                    self.pm_queues.begin_region_upload(queue, window, children != 0, invalidate, entries, self.pm_data_allocate)?;
                    if whole {
                        self.invalidate_pm_region(queue, window, None, children != 0)?;
                    } else if invalidate && count == 0 {
                        self.pm_queues.set_paint_scope(queue, None, core::iter::empty());
                    }
                    return Ok(record.len());
                }
                if operation == pm_queue::BEGIN_POSITION_BATCH {
                    let [count, version] = range.as_chunks::<2>().0 else { unreachable!() };
                    let version = u16::from_le_bytes(*version);
                    let scope = version & !pm_queue::RESIZE_POSITION_BATCH;
                    if scope > pm_queue::SESSION_POSITION_BATCH_VERSION || (scope == 0 && version != 0)
                        || (scope == pm_queue::SESSION_POSITION_BATCH_VERSION) != (window != 0)
                        || (window != 0 && !self.windows.pm_exists(window))
                    { return Err(EINVAL); }
                    self.pm_queues.begin_position_batch(queue, u16::from_le_bytes(*count), version, window,
                        self.pm_data_allocate.ok_or(ENOSPC)?)?;
                    return Ok(record.len());
                }
                if operation == pm_queue::QUERY_QUEUE_INFO && range == [0; 4] {
                    self.pm_queues.query_info(queue, window)?;
                    return Ok(record.len());
                }
                if operation == pm_queue::QUERY_QUEUE_CODE_PAGE && range == [0; 4] {
                    self.pm_queues.query_code_page(queue, window)?;
                    return Ok(record.len());
                }
                if operation == pm_queue::SET_QUEUE_CODE_PAGE {
                    self.pm_queues.set_code_page(queue, window, u32::from_le_bytes(range))?;
                    return Ok(record.len());
                }
                if operation == pm_queue::PHYSICAL_INPUT {
                    if window != 1 { return Err(EINVAL); }
                    self.pm_queues.query_process(queue)?;
                    let previous = self.physical_input_enabled;
                    match u32::from_le_bytes(range) {
                        pm_queue::PHYS_INPUT_QUERY => {}
                        pm_queue::PHYS_INPUT_DISABLE => self.physical_input_enabled = false,
                        pm_queue::PHYS_INPUT_ENABLE => self.physical_input_enabled = true,
                        _ => return Err(EINVAL),
                    }
                    self.pm_queues.set_reply(queue, u32::from(previous));
                    return Ok(record.len());
                }
                if operation == pm_queue::QUERY_HUNG_PROCESS && window == 0 && range == [0; 4] {
                    self.pm_queues.query_process(queue)?;
                    let now = ((self.message_clock)()? / 1_000) as u32;
                    let owner = self.pm_queues.hung_input_owner(now);
                    self.pm_queues.set_pair_reply(queue, owner);
                    return Ok(record.len());
                }
                if operation == pm_queue::BEGIN_SHUTDOWN && window == 0 && range == [0; 4] {
                    let [x, y] = self.pointer;
                    let time = ((self.message_clock)()? / 1_000) as u32;
                    let stamp = pm_queue::Message { time, x, y: HGC_HEIGHT as i32 - 1 - y, ..pm_queue::Message::default() };
                    self.pm_queues.begin_shutdown(queue, stamp, self.windows.pm_desktop_queues())?;
                    self.pm_queues.set_reply(queue, 1);
                    return Ok(record.len());
                }
                if operation == pm_queue::CANCEL_SHUTDOWN {
                    let mode = u32::from_le_bytes(range);
                    if mode > 1 { return Err(EINVAL); }
                    let acknowledged = self.pm_queues.cancel_shutdown(queue, window, mode != 0)?;
                    let active = self.windows.pm_active_window();
                    let owned = acknowledged && self.windows.pm_queue(active) == Some(queue);
                    self.pm_queues.set_reply(queue, if owned { active } else { 1 });
                    return Ok(record.len());
                }
                if matches!(operation, pm_queue::SET_POINTER_POS | pm_queue::QUERY_POINTER_POS) {
                    self.pm_queues.query_process(queue)?;
                    if window != 1 { return Err(EINVAL); }
                    let height = HGC_HEIGHT as i32;
                    if operation == pm_queue::SET_POINTER_POS {
                        let [x, y] = range.as_chunks::<2>().0 else { unreachable!() };
                        let x = i32::from(i16::from_le_bytes(*x)).clamp(0, HGC_WIDTH as i32 - 1);
                        let y = i32::from(i16::from_le_bytes(*y)).clamp(0, height - 1);
                        self.move_pointer(x, height - 1 - y, true)?;
                        self.pm_queues.set_reply(queue, 1);
                    } else {
                        if range != [0; 4] { return Err(EINVAL); }
                        let [x, y] = self.pointer;
                        self.pm_queues.set_pair_reply(queue, [x as u32, (height - 1 - y) as u32]);
                    }
                    return Ok(record.len());
                }
                if operation == pm_queue::QUERY_CLIPBOARD_OWNER && window == 0 && u32::from_le_bytes(range) <= 1 {
                    let process = self.pm_queues.query_process(queue)?;
                    let owner = self.clipboard.as_ref().ok_or(ENOENT)?.owner()
                        .filter(|owner| owner.process == 0 || self.windows.pm_queue(owner.window).is_some());
                    let hwnd = owner.map_or(0, |owner| owner.window);
                    if hwnd != 0 && range[0] != 0 { self.lock_pm_window(process, hwnd, true)?; }
                    self.pm_queues.set_reply(queue, hwnd);
                    return Ok(record.len());
                }
                if operation == pm_queue::QUERY_CLIPBOARD_VIEWER && window == 0 && u32::from_le_bytes(range) <= 1 {
                    let process = self.pm_queues.query_process(queue)?;
                    self.clipboard.as_ref().ok_or(ENOENT)?;
                    let hwnd = self.viewers.chain.pm_viewer().map_or(0, |viewer| viewer.window);
                    if hwnd != 0 && range[0] != 0 { self.lock_pm_window(process, hwnd, true)?; }
                    self.pm_queues.set_reply(queue, hwnd);
                    return Ok(record.len());
                }
                if operation == pm_queue::SET_CLIPBOARD_OWNER && range == [0; 4] {
                    self.pm_queues.query_process(queue)?;
                    let owner = self.pm_clipboard_window(window)?;
                    self.clipboard.as_mut().ok_or(ENOENT)?.set_pm_owner(owner)?;
                    self.pm_queues.set_reply(queue, 1);
                    return Ok(record.len());
                }
                if operation == pm_queue::GET_KEY_STATE && window == 1 && u32::from_le_bytes(range) <= 255 {
                    let state = self.pm_queues.logical_key_state(queue, range[0])?;
                    self.pm_queues.set_reply(queue, u32::from(state));
                    return Ok(record.len());
                }
                if operation == pm_queue::QUERY_KEY_STATE_TABLE && window == 1 && range == [0; 4] {
                    self.pm_queues.query_key_state_table(queue)?;
                    return Ok(record.len());
                }
                if operation == pm_queue::QUERY_CAPTURE && window == 1 && u32::from_le_bytes(range) <= 1 {
                    let process = self.pm_queues.query_process(queue)?;
                    let capture = self.windows.pm_capture().map_or(0, |(_, hwnd)| hwnd);
                    let hwnd = if capture == HWND_THREADCAPTURE { 0 } else { capture };
                    if hwnd != 0 && range[0] != 0 { self.lock_pm_window(process, hwnd, true)?; }
                    self.pm_queues.set_reply(queue, hwnd);
                    return Ok(record.len());
                }
                if operation == pm_queue::SET_CAPTURE && window == 1 {
                    if self.pm_track.is_some() { return Err(EBUSY); }
                    let process = self.pm_queues.owner_for_window_request(queue)?;
                    let target = u32::from_le_bytes(range);
                    if Self::pm_destruction_pending(&self.pm_queues, &self.windows, target) { return Err(EBUSY); }
                    let motion_time = if target == 0 && self.windows.pm_capture().is_some() && self.display.graphics_mode() {
                        Some((self.message_clock)()?)
                    } else { None };
                    let released = self.windows.set_pm_capture(process, queue, target)?;
                    if target != 0 {
                        self.input.retain(|input, offered| offered || !matches!(input, SessionInput::Pointer(_)));
                    }
                    if let Some(time) = motion_time.filter(|_| released) {
                        // A full input queue cannot undo a successful capture release.
                        let _ = self.route_pointer(0, time, true);
                    }
                    self.pm_queues.set_reply(queue, 1);
                    return Ok(record.len());
                }
                if operation == pm_queue::REGISTER_WINDOW_DESTROY && u32::from_le_bytes(range) <= 1 {
                    self.pm_queues.query_process(queue)?;
                    if Self::pm_destruction_pending(&self.pm_queues, &self.windows, window) { return Err(EBUSY); }
                    self.windows.register_pm_destroy(window, range[0] != 0)?;
                    self.pm_queues.set_reply(queue, 1);
                    return Ok(record.len());
                }
                if operation == pm_queue::QUERY_SYS_MODAL && window == 1 && u32::from_le_bytes(range) <= 1 {
                    let process = self.pm_queues.query_process(queue)?;
                    let modal = self.windows.pm_system_modal().unwrap_or_default();
                    if modal != 0 && range[0] != 0 { self.lock_pm_window(process, modal, true)?; }
                    self.pm_queues.set_reply(queue, modal);
                    return Ok(record.len());
                }
                if operation == pm_queue::SET_SYS_MODAL && window == 1 {
                    self.pm_queues.query_process(queue)?;
                    let target = u32::from_le_bytes(range);
                    if Self::pm_destruction_pending(&self.pm_queues, &self.windows, target) { return Err(EBUSY); }
                    self.windows.set_pm_system_modal(target)?;
                    if target != 0 {
                        self.input.retain(|_, offered| offered);
                        self.pm_queues.retain_input(|window| self.windows.pm_in_subtree(target, window));
                    }
                    self.pm_queues.set_reply(queue, 1);
                    return Ok(record.len());
                }
                if matches!(operation, pm_queue::QUERY_FOCUS | pm_queue::QUERY_ACTIVE_WINDOW)
                    && window == 1 && u32::from_le_bytes(range) <= 1
                {
                    let process = self.pm_queues.query_process(queue)?;
                    let result = if operation == pm_queue::QUERY_FOCUS { self.windows.pm_focus() }
                        else { self.windows.pm_active_window() };
                    if result != 0 && range[0] != 0 { self.lock_pm_window(process, result, true)?; }
                    self.pm_queues.set_reply(queue, result);
                    return Ok(record.len());
                }
                if operation == pm_queue::QUERY_ENABLED && range == [0; 4] {
                    self.pm_queues.query_process(queue)?;
                    self.pm_queues.set_reply(queue, u32::from(self.windows.pm_enabled(window)));
                    return Ok(record.len());
                }
                if operation == pm_queue::ENABLE_WINDOW && u32::from_le_bytes(range) <= 1 {
                    self.pm_queues.query_process(queue)?;
                    let changed = self.windows.set_pm_enabled(window, range[0] != 0)?;
                    self.pm_queues.set_reply(queue, 1 + u32::from(changed));
                    return Ok(record.len());
                }
                if operation == pm_queue::ENABLE_WINDOW_UPDATE && u32::from_le_bytes(range) <= 1 {
                    self.pm_queues.query_process(queue)?;
                    if self.windows.enable_pm_update(window, range[0] != 0)? { self.redraw_child_layers(false); }
                    self.pm_queues.set_reply(queue, 1);
                    return Ok(record.len());
                }
                if operation == pm_queue::QUERY_CLASS_NAME && range == [0; 4] {
                    self.pm_queues.query_process(queue)?;
                    self.windows.pm_class_name(window).ok_or(ENOENT)?;
                    self.pm_queues.set_window_reply(queue, pm_queue::WindowReply::ClassName(window));
                    return Ok(record.len());
                }
                if matches!(operation, pm_queue::QUERY_WINDOW_DC | pm_queue::WINDOW_FROM_DC)
                    && range == [0; 4]
                {
                    let process = self.pm_queues.query_process(queue)?;
                    let value = if operation == pm_queue::QUERY_WINDOW_DC {
                        self.windows.query_pm_window_dc(process, window).map(NonZeroU32::get)
                    } else {
                        self.windows.pm_window_from_dc(process, window)
                    };
                    self.pm_queues.set_reply(queue, value.unwrap_or_default());
                    return Ok(record.len());
                }
                if operation == pm_queue::QUERY_WINDOW_PROCESS && range == [0; 4] {
                    self.pm_queues.query_process(queue)?;
                    let creator = if matches!(window, 1 | 2) {
                        [dcpu32_os_abi::GRAPHICS_PID, 1]
                    } else {
                        self.pm_queues.window_creator(self.windows.pm_queue(window).ok_or(ENOENT)?)?
                    };
                    self.pm_queues.set_pair_reply(queue, creator);
                    return Ok(record.len());
                }
                if operation == pm_queue::SET_WINDOW_OWNER {
                    let process = self.pm_queues.query_process(queue)?;
                    self.windows.set_pm_owner(process, window, u32::from_le_bytes(range))?;
                    self.pm_queues.set_reply(queue, 1);
                    return Ok(record.len());
                }
                if operation == pm_queue::QUERY_WINDOW_DATA {
                    self.pm_queues.query_process(queue)?;
                    let [index, bytes] = range.as_chunks::<2>().0 else { unreachable!() };
                    let value = self.windows.query_pm_data(
                        window, i16::from_le_bytes(*index), usize::from(u16::from_le_bytes(*bytes)),
                    )?;
                    self.pm_queues.set_reply(queue, value);
                    return Ok(record.len());
                }
                if operation == pm_queue::QUERY_APPLIED_PLACEMENT && u32::from_le_bytes(range) <= 1 {
                    self.pm_queues.query_process(queue)?;
                    let (bounds, style) = if range == [0; 4] && window == 1 {
                        ([0, 0, HGC_WIDTH as i32, HGC_HEIGHT as i32], 1 << 31)
                    } else {
                        self.windows.pm_placement(window).ok_or(ENOENT)?
                    };
                    let behind = (range[0] == 1).then(|| self.windows.query_pm_window(window, 1).unwrap_or(3));
                    self.pm_queues.set_placement_reply(queue, style, bounds, behind);
                    return Ok(record.len());
                }
                if operation == pm_queue::QUERY_FRAME_ACTIVATION_BEHIND && range == [0; 4] {
                    self.pm_queues.query_process(queue)?;
                    let behind = self.windows.pm_activation_behind(window).ok_or(ENOENT)?;
                    self.pm_queues.set_reply(queue, behind);
                    return Ok(record.len());
                }
                if operation == pm_queue::PREVIEW_ICON_POSITION && range == [0; 4] {
                    self.pm_queues.query_process(queue)?;
                    let screen = [HGC_WIDTH as i32, HGC_HEIGHT as i32];
                    let icon = [self.pm_sys_value(38), self.pm_sys_value(39)];
                    let bounds = self.windows.plan_pm_icon_position(window, screen, icon, &[])?;
                    self.pm_queues.set_rect_reply(queue, bounds);
                    return Ok(record.len());
                }
                if operation == pm_queue::WINDOWS_FROM_IDS {
                    self.pm_queues.query_process(queue)?;
                    let [first, last] = range.as_chunks::<2>().0 else { unreachable!() };
                    let (first, last) = (u16::from_le_bytes(*first), u16::from_le_bytes(*last));
                    if first > last { return Err(EINVAL); }
                    self.pm_queues.set_window_reply(queue, pm_queue::WindowReply::ChildIds { parent: window, first, last });
                    return Ok(record.len());
                }
                if operation == pm_queue::CANCEL_DESTROY_WINDOW && range == [0; 4] {
                    if self.windows.pm_queue(window) != Some(queue)
                        && !(window == pm_queue::WHOLE_QUEUE_SCOPE && self.pm_queues.destroy_scope(queue) == Some(window))
                    {
                        return Err(EPERM);
                    }
                    self.pm_queues.clear_destroy(queue, window)?;
                    return Ok(record.len());
                }
                if matches!(operation, pm_queue::IS_WINDOW | pm_queue::IS_CHILD | pm_queue::MAP_OFFSET
                    | pm_queue::LOCK_WINDOW | pm_queue::QUERY_LOCK_COUNT | pm_queue::QUERY_WINDOW | pm_queue::QUERY_PARENT_SIZE)
                {
                    let process = self.pm_queues.query_process(queue)?;
                    let related = u32::from_le_bytes(range);
                    match operation {
                        pm_queue::IS_WINDOW if related == 0 => {
                            self.pm_queues.set_reply(queue, u32::from(self.windows.pm_exists(window)));
                        }
                        pm_queue::IS_CHILD => {
                            self.pm_queues.set_reply(queue, u32::from(self.windows.pm_in_subtree(related, window)));
                        }
                        pm_queue::MAP_OFFSET => {
                            let point = self.windows.pm_map_offset(window, related).ok_or(ENOENT)?;
                            self.pm_queues.set_pair_reply(queue, point.map(|coord| coord as u32));
                        }
                        pm_queue::QUERY_PARENT_SIZE if related == 0 => {
                            let screen = [HGC_WIDTH as i32, HGC_HEIGHT as i32];
                            let size = self.windows.pm_parent_size(window, screen).ok_or(ENOENT)?;
                            self.pm_queues.set_pair_reply(queue, size.map(|value| value as u32));
                        }
                        pm_queue::LOCK_WINDOW if related <= 1 => {
                            self.lock_pm_window(process, window, related != 0)?;
                            self.pm_queues.set_reply(queue, window);
                        }
                        pm_queue::QUERY_LOCK_COUNT if related == 0 => {
                            self.pm_queues.set_reply(queue, self.windows.pm_lock_count(window));
                        }
                        pm_queue::QUERY_WINDOW if related >> 16 <= 1 => {
                            let found = self.windows.query_pm_window(window, related as u16);
                            if let Some(hwnd) = found.filter(|_| related >> 16 != 0) {
                                self.lock_pm_window(process, hwnd, true)?;
                            }
                            self.pm_queues.set_reply(queue, found.unwrap_or_default());
                        }
                        _ => return Err(EINVAL),
                    }
                    return Ok(record.len());
                }
                if matches!(operation, pm_queue::WINDOW_FROM_ID | pm_queue::BEGIN_WINDOW_ENUM
                    | pm_queue::NEXT_WINDOW_ENUM | pm_queue::END_WINDOW_ENUM)
                {
                    let process = self.pm_queues.query_process(queue)?;
                    let argument = u32::from_le_bytes(range);
                    let reply = match operation {
                        pm_queue::WINDOW_FROM_ID if argument <= u32::from(u16::MAX) =>
                            self.windows.pm_window_from_id(window, argument as u16).unwrap_or_default(),
                        pm_queue::BEGIN_WINDOW_ENUM if argument == 0 =>
                            self.windows.begin_pm_enumeration(process, window)?,
                        pm_queue::NEXT_WINDOW_ENUM if argument == 0 => self.windows
                            .next_pm_enumeration_window(process, window, |windows, hwnd| {
                                Self::pm_destruction_pending(&self.pm_queues, windows, hwnd)
                            })?.unwrap_or_default(),
                        pm_queue::END_WINDOW_ENUM if argument == 0 =>
                            u32::from(self.windows.end_pm_enumeration(process, window)),
                        _ => return Err(EINVAL),
                    };
                    self.pm_queues.set_reply(queue, reply);
                    return Ok(record.len());
                }
                let process = self.pm_queues.owner_for_window_request(queue)?;
                let argument = u32::from_le_bytes(range);
                match operation {
                    pm_queue::DESTROY_CURSOR if range == [0; 4] => {
                        self.pm_cursor.destroy(queue, window)?;
                        return Ok(record.len());
                    }
                    pm_queue::SHOW_CURSOR if u32::from_le_bytes(range) <= 1 => {
                        self.pm_cursor.show(queue, window, range[0] != 0, (self.message_clock)()?)?;
                        return Ok(record.len());
                    }
                    pm_queue::READ_FRAME_RECT if window == 0 => {
                        let rect = self.calls.pm_rect(queue, u32::from_le_bytes(range), pm_queue::PM_CALC_FRAME_RECT)?;
                        self.pm_queues.set_window_reply(queue, pm_queue::WindowReply::FrameRectangle(rect));
                        return Ok(record.len());
                    }
                    pm_queue::READ_WINDOW_POSITIONS if window == 0 => {
                        let data = self.calls.pm_payload(queue, argument, pm_queue::PM_WINDOW_POSITIONS)?;
                        self.pm_queues.set_window_reply(queue, pm_queue::WindowReply::WindowPositions(data));
                        return Ok(record.len());
                    }
                    pm_queue::QUERY_QUEUE_STATUS if window == 1 && range == [0; 4] => {
                        let now = self.pm_queue_time(queue)?;
                        let paint = self.windows.pending_pm_paint(queue);
                        let send = self.calls.newest_pending_pm(queue);
                        let status = self.pm_queues.queue_status(queue, now, paint, send)?;
                        self.pm_queues.set_reply(queue, status);
                        return Ok(record.len());
                    }
                    pm_queue::BEGIN_FOCUS | pm_queue::COMMIT_FOCUS
                        if argument <= u32::from(u16::MAX) && (operation == pm_queue::BEGIN_FOCUS || argument == 0) =>
                    {
                        if window != 0 && Self::pm_destruction_pending(&self.pm_queues, &self.windows, window) {
                            return Err(EBUSY);
                        }
                        let reply = if operation == pm_queue::BEGIN_FOCUS {
                            self.windows.begin_pm_focus_with_flags(process, queue, window, argument as u16)?
                        } else {
                            self.windows.commit_pm_focus(queue, window)?;
                            1
                        };
                        self.pm_queues.set_reply(queue, reply);
                        return Ok(record.len());
                    }
                    pm_queue::BEGIN_ACTIVATION if argument & !(u32::from(pm_queue::ACTIVATION_NO_RAISE)
                        | (u32::from(pm_queue::ACTIVATION_REPLACE) << 16)) == 0 =>
                    {
                        let target = if argument >> 16 == 0 {
                            self.windows.pm_activation_target(window)?
                        } else {
                            self.windows.pm_deactivation_target(window)?
                        };
                        if target != 0 && Self::pm_destruction_pending(&self.pm_queues, &self.windows, target) {
                            return Err(EBUSY);
                        }
                        let previous = self.windows.begin_pm_focus_with_flags(process, queue, target, argument as u16)?;
                        self.pm_queues.set_pair_reply(queue, [previous, target]);
                        return Ok(record.len());
                    }
                    pm_queue::APPLY_FRAME_FOCUS if argument as u16 <= 1 => {
                        let result = self.windows.apply_pm_frame_focus(queue, window, range[0] != 0, (argument >> 16) as u16)?;
                        self.pm_queues.set_pair_reply(queue, result);
                        return Ok(record.len());
                    }
                    pm_queue::END_FOCUS if range == [0; 4] && window == 0 => {
                        self.windows.end_pm_focus(queue)?;
                        return Ok(record.len());
                    }
                    pm_queue::QUERY_VISIBLE if range == [0; 4] => {
                        self.pm_queues.set_reply(queue, u32::from(self.windows.pm_visible(window)));
                        return Ok(record.len());
                    }
                    pm_queue::VALIDATE_WINDOW if u32::from_le_bytes(range) <= 1 => {
                        if !matches!(window, 1 | 2) && self.windows.pm_queue(window) != Some(queue) { return Err(EPERM); }
                        self.windows.validate_pm(window, range[0] != 0)?;
                        return Ok(record.len());
                    }
                    pm_queue::WINDOW_UPDATE_SCOPE if range == [0; 4] => {
                        if window != 1 && self.windows.pm_queue(window) != Some(queue) { return Err(EPERM); }
                        self.pm_queues.set_window_reply(queue, pm_queue::WindowReply::UpdateScope(window));
                        return Ok(record.len());
                    }
                    pm_queue::SCROLL_PAINT_SCOPE if range == [0; 4] && window == 0 => {
                        self.pm_queues.owner_for_window_request(queue)?;
                        self.pm_queues.set_window_reply(queue, pm_queue::WindowReply::SyncPaintScope);
                        return Ok(record.len());
                    }
                    pm_queue::WINDOW_UPDATE_TARGET => {
                        let root = u32::from_le_bytes(range);
                        let ready = self.windows.pm_queue(window) == Some(queue)
                            && self.windows.pm_in_subtree(root, window)
                            && self.windows.pm_ready_for_update(window, [HGC_WIDTH as i32, HGC_HEIGHT as i32]);
                        self.pm_queues.set_reply(queue, u32::from(ready));
                        return Ok(record.len());
                    }
                    pm_queue::QUERY_DAMAGE | pm_queue::TAKE_DAMAGE if range == [0; 4] => {
                        if !matches!(window, 1 | 2) && self.windows.pm_queue(window) != Some(queue) { return Err(EPERM); }
                        if operation == pm_queue::TAKE_DAMAGE {
                            let [width, height] = self.windows.pm_client_size(window, [HGC_WIDTH as i32, HGC_HEIGHT as i32]).ok_or(EINVAL)?;
                            let coordinates = 0..=i32::from(u16::MAX);
                            if !coordinates.contains(&width) || !coordinates.contains(&height) {
                                return Err(EINVAL);
                            }
                            self.pm_queues.set_window_reply(queue, pm_queue::WindowReply::PaintDamage(window));
                        } else {
                            let bounds = self.windows.pm_damage(window)?.unwrap_or_default();
                            self.pm_queues.set_rect_reply(queue, bounds);
                        }
                        return Ok(record.len());
                    }
                    pm_queue::STOP_TIMER => {
                        let id = u16::try_from(u32::from_le_bytes(range)).map_err(|_| EINVAL)?;
                        let stopped = self.pm_queues.stop_timer(queue, window, id);
                        if stopped.is_err() && window != 0 && self.windows.pm_queue(window) != Some(queue) {
                            return Err(EPERM);
                        }
                        stopped?;
                        return Ok(record.len());
                    }
                    pm_queue::TIMER_WAIT if range == [0; 4] && window == 0 => {
                        let delay = self.pm_queues.timer_wait(queue, self.pm_queue_time(queue)?, |parent, hwnd| {
                            self.windows.pm_in_subtree(parent, hwnd)
                        })?;
                        self.pm_queues.set_reply(queue, delay);
                        return Ok(record.len());
                    }
                    pm_queue::BEGIN_SAVED_POSITIONS | pm_queue::REPLY_SAVED_POSITIONS => {
                        self.pm_queues.owner_for_window_request(queue)?;
                        let slot = self.pm_saved_positions_slot(queue, argument)?;
                        if operation == pm_queue::BEGIN_SAVED_POSITIONS {
                            self.begin_saved_positions(slot, window)?;
                        } else {
                            self.finish_saved_positions(queue, argument, slot, window)?;
                        }
                        return Ok(record.len());
                    }
                    pm_queue::REPLY_SENT => {
                        let token = u32::from_le_bytes(range);
                        if let Ok(slot) = self.calls.pm_delivered_slot(queue, token, pm_queue::PM_QUERY_WINDOW_TEXT) {
                            let transfer = self.pm_call_transfers[slot].as_mut().ok_or(ENOENT)?;
                            if window == pm_queue::WINDOW_TEXT_TRANSFER_FAILED {
                                transfer.received = 0;
                            } else {
                                if (window >> 16) as usize != transfer.received { return Err(EINVAL); }
                                if let Some(last) = transfer.received.checked_sub(1) {
                                    let mut terminator = [0];
                                    transfer.ram.read(last, &mut terminator);
                                    if terminator != [0] { return Err(EINVAL); }
                                }
                            }
                        }
                        self.calls.reply_pm(queue, token, window as i32)?;
                        self.advance_pm_pointer_routes();
                        return Ok(record.len());
                    }
                    pm_queue::PREPARE_QUEUE_DESTROY if range == [0; 4] && window == 0 => {
                        let scope = self.windows.pm_queue_scope(queue);
                        if scope[0] != 0 { self.windows.pm_visibility_change(queue)?; }
                        if scope.into_iter().take_while(|&hwnd| hwnd != 0).any(|hwnd| self.pm_destruction_overlaps(hwnd, None)) {
                            return Err(EBUSY);
                        }
                        self.pm_queues.prepare_destroy(queue, pm_queue::WHOLE_QUEUE_SCOPE)?;
                        return Ok(record.len());
                    }
                    pm_queue::PREPARE_WINDOW_DESTROY if range == [0; 4] => {
                        if self.windows.pm_queue(window) != Some(queue) { return Err(EPERM); }
                        if self.pm_destruction_overlaps(window, None) { return Err(EBUSY); }
                        self.windows.pm_visibility_change(queue)?;
                        self.pm_queues.prepare_destroy(queue, window)?;
                        return Ok(record.len());
                    }
                    pm_queue::CREATE_WINDOW if range[2..] == [0; 2] => {
                        if Self::pm_destruction_pending(&self.pm_queues, &self.windows, window) { return Err(EBUSY); }
                        let child_id = u16::from_le_bytes([range[0], range[1]]);
                        let hwnd = self.windows.reserve_pm(process, queue, window, child_id)?;
                        self.pm_queues.set_reply(queue, hwnd);
                        return Ok(record.len());
                    }
                    pm_queue::DESTROY_WINDOW if u32::from_le_bytes(range) <= 1 => {
                        if self.windows.pm_queue(window) != Some(queue) {
                            return Err(EPERM);
                        }
                        let prepared = self.pm_queues.destroy_scope(queue);
                        if prepared.is_some_and(|root| root != window) || self.pm_destruction_overlaps(window, prepared.map(|_| queue)) {
                            return Err(EBUSY);
                        }
                        if range[0] == 0 {
                            self.windows.pm_visibility_change(queue)?;
                            self.destroy_pm_window(window)?;
                        } else {
                            self.pm_queues.begin_destroy(queue, window);
                        }
                        return Ok(record.len());
                    }
                    pm_queue::PEEK | pm_queue::GET | pm_queue::WAIT | pm_queue::PEEK_WITH_SOURCE | pm_queue::GET_WITH_SOURCE => {
                        if window != 0 {
                            let owner = self.windows.pm_queue(window).ok_or(ENOENT)?;
                            if self.pm_queues.bound_process(owner)? != self.pm_queues.owner_for_window_request(queue)? {
                                return Err(ENOENT);
                            }
                        }
                    }
                    _ => return Err(EINVAL),
                }
                window
            }
            Err(_) => 0,
        };
        let request = if bytes.len() == 12 { &bytes[..8] } else { bytes };
        if bytes == pm_queue::select(0, 0, pm_queue::DESTROY) && self.windows.pm_queue_scope(queue)[0] != 0 {
            self.windows.pm_visibility_change(queue)?;
        }
        let size = self.pm_queues.request(queue, request, window)?;
        if bytes == pm_queue::select(0, 0, pm_queue::DESTROY) {
            self.discard_pm_queue_windows(queue);
            self.calls.close_pm_queue(queue);
            self.reap_pm_window_resources();
        }
        Ok(size + (bytes.len() - request.len()))
    }

    fn pm_paint(&self, queue: u32) -> Option<u32> {
        self.windows.pm_paint(queue, self.pm_queues.paint_filter(queue)?)
    }

    fn reap_pm_window_resources(&mut self) {
        self.advance_pm_pointer_routes();
        self.reap_track_rect();
        if self.viewers.chain.pm_viewer().is_some_and(|viewer| !self.windows.pm_exists(viewer.window)) {
            self.viewers.chain.set_pm_viewer(None);
        }
        let removed_owner = self.clipboard.as_ref().and_then(ClipboardControl::owner).filter(|owner| {
            owner.window & PM_HWND != 0 && !self.windows.pm_exists(owner.window)
        });
        if let Some(owner) = removed_owner {
            if self.clipboard.as_mut().unwrap().window_destroyed(owner.window) {
                self.enqueue_clipboard_draw(0);
            }
        }
        if self.child_layers.as_mut().is_some_and(|layers| layers.remove_closed_pm_windows(&self.windows)) {
            self.redraw_child_layers(true);
        }
    }

    fn reserve_window(&mut self, process: u32) -> Result<u32, u32> {
        let result = self.windows.reserve(process);
        if result == Err(ENOSPC) && self.windows.first_published(process).is_none() {
            if let Ok(stamp) = self.message_stamp() {
                for (process, window, _) in self.windows.top_level() {
                    let _ = self.events.post(SessionMessage {
                        process, window, id: WM_SYSTEMERROR, wparam: 8, lparam: 0,
                    }, stamp);
                }
            }
        }
        result
    }

    fn check_registration(&self, process: u32, registration: u32) -> Result<(), u32> {
        if self.windows.owns(process, registration) { Ok(()) } else { Err(EBADF) }
    }

    fn check_input_registration(&self, process: u32, registration: NonZeroU32) -> Result<(), u32> {
        if self.windows.process_registration(process) == Some(registration) { Ok(()) } else { Err(EBADF) }
    }

    fn notify_clipboard_closed(&mut self, closed: Option<(u32, bool, Option<u8>)>) {
        let Some((lease, dirty, empty_call)) = closed else { return; };
        if let Some(slot) = empty_call {
            self.calls.cancel(slot);
        }
        let viewer = self.viewers.chain.head().filter(|_| dirty);
        let owner = self.clipboard.as_ref().unwrap().owner_window();
        let message = viewer.map(|viewer| SessionMessage {
            process: viewer.process, window: viewer.window, id: WM_DRAWCLIPBOARD, wparam: owner, lparam: 0,
        });
        if !self.calls.clipboard_closed(lease, message) && dirty {
            self.enqueue_win_clipboard_draw(owner);
        }
        let pm = dirty.then(|| self.pm_clipboard_draw()).flatten();
        if !self.calls.pm_clipboard_closed(lease, pm) && dirty {
            self.enqueue_pm_clipboard_draw(pm);
        }
    }

    fn pm_clipboard_draw(&self) -> Option<(u32, SessionMessage)> {
        let viewer = self.viewers.chain.pm_viewer()?;
        let queue = self.windows.pm_queue(viewer.window)?;
        Some((queue, Self::pm_clipboard_draw_message(viewer)))
    }

    fn pm_clipboard_draw_message(viewer: ClipboardOwner) -> SessionMessage {
        SessionMessage {
            process: viewer.process, window: viewer.window, id: u32::from(pm_queue::WM_DRAWCLIPBOARD),
            wparam: 0, lparam: 0,
        }
    }

    fn enqueue_clipboard_draw(&mut self, owner: u32) {
        self.enqueue_win_clipboard_draw(owner);
        self.enqueue_pm_clipboard_draw(self.pm_clipboard_draw());
    }

    fn enqueue_win_clipboard_draw(&mut self, owner: u32) {
        if let (Some(viewer), Ok(stamp)) = (self.viewers.chain.head(), self.message_stamp()) {
            self.events.draw_clipboard(viewer, owner, stamp);
        }
    }

    fn enqueue_pm_clipboard_draw(&mut self, target: Option<(u32, SessionMessage)>) {
        if let (Some((queue, message)), Ok(stamp)) = (target, self.message_stamp()) {
            let record = pm_queue::post(queue, pm_queue::WM_DRAWCLIPBOARD, 0, 0);
            let [x, y] = stamp.position;
            let _ = self.pm_queues.post(&record, Some((queue, message.window)),
                (stamp.time_us / 1_000) as u32, x, self.pointer_clip.bottom - 1 - y);
        }
    }

    fn release_window(
        &mut self, process: u32, window: u32, modal_predecessor: Option<(u32, u32)>,
    ) -> Result<bool, u32> {
        let prior_modal = self.windows.system_modal();
        if !self.windows.remove(process, window, modal_predecessor)? {
            return Ok(false);
        }
        if let Some((owner, _)) = self.windows.system_modal().filter(|&current| Some(current) != prior_modal) {
            self.input.retain(|input, offered| offered || input.process() == owner);
        }
        let removed_layer = self.child_layers.as_mut().is_some_and(|layers| layers.remove_window(window));
        self.redraw_child_layers(removed_layer);
        self.events.remove_window(window);
        self.timers.remove_window(process, window);
        let process_has_windows = self.windows.first_published(process).is_some();
        self.input.retain(|input, offered| (process_has_windows || input.process() != process)
            && (offered || input.window() != window));
        self.calls.remove_window(window);
        self.discard_viewers(|viewer| viewer.window == window);
        if !process_has_windows {
            self.events.reset_process(process);
            self.timers.remove_process(process);
        }
        Ok(self.clipboard.as_mut().is_some_and(|clipboard| clipboard.window_destroyed(window)))
    }

    fn set_pm_system_colors(
        &mut self, slot: u8, source: u32, data: &[u8; pm_queue::SYSTEM_COLOR_BYTES + 4],
    ) -> Result<(), u32> {
        if self.session_ended { return Err(EBADF); }
        let (process, _) = self.calls.sender(slot)?;
        if source != 0 && self.pm_queues.owner_for_window_request(source)? != process { return Err(EPERM); }
        self.calls.notify(slot, None, 0)?;
        let enumeration = self.windows.begin_pm_enumeration(process, 1)?;
        let changed = self.pm_system_colors.update(data);
        self.pm_desktop_notifications[usize::from(slot)] = Some(DesktopNotification {
            process, enumeration, source, kind: DesktopNotificationKind::SystemColors { changed },
        });
        self.next_pm_desktop_notification(slot)
    }

    fn broadcast_pm(&mut self, slot: u8, request: &[u8; pm_queue::BROADCAST_BYTES]) -> Result<(), u32> {
        use pm_queue::{BMSG_DESCENDANTS, BMSG_FRAMEONLY, BMSG_POSTQUEUE, BMSG_SEND};
        let [source, _, parent, id, first, second, flags] = request.as_chunks::<4>().0 else { unreachable!() };
        let (source, parent, id, first, second, flags) = (
            u32::from_le_bytes(*source), u32::from_le_bytes(*parent), u32::from_le_bytes(*id),
            u32::from_le_bytes(*first), u32::from_le_bytes(*second), u32::from_le_bytes(*flags),
        );
        let id = u16::try_from(id).map_err(|_| EINVAL)?;
        let (process, _) = self.calls.sender(slot)?;
        if flags & !(BMSG_SEND | BMSG_POSTQUEUE | BMSG_DESCENDANTS | BMSG_FRAMEONLY) != 0
            || flags & (BMSG_SEND | BMSG_POSTQUEUE) == (BMSG_SEND | BMSG_POSTQUEUE)
        {
            return Err(EINVAL);
        }
        if self.pm_queues.owner_for_window_request(source)? != process { return Err(EPERM); }

        self.calls.notify(slot, None, 0)?;
        if flags & BMSG_POSTQUEUE != 0 {
            let stamp = self.message_stamp()?;
            let [x, y] = stamp.position;
            let y = self.pointer_clip.bottom - 1 - y;
            let record = pm_queue::post(0, id, first, second);
            let accepted = self.pm_queues.post_to_every_queue(record, (stamp.time_us / 1_000) as u32, x, y);
            return self.calls.replace_local_result(slot, i32::from(accepted));
        }

        let mut windows = self.windows.pm_window_snapshot(parent, flags & BMSG_DESCENDANTS != 0)?;
        if flags & BMSG_FRAMEONLY != 0 {
            let mut retained = 0;
            for index in 0..windows.len() {
                let window = windows[index];
                if window == 0 { break; }
                if self.windows.pm_class_name(window) == Some(b"#1") {
                    windows[retained] = window;
                    retained += 1;
                }
            }
            windows[retained..].fill(0);
        }
        if flags & BMSG_SEND != 0 {
            let enumeration = self.windows.begin_pm_snapshot(process, windows)?;
            self.pm_desktop_notifications[usize::from(slot)] = Some(DesktopNotification {
                process, enumeration, source, kind: DesktopNotificationKind::Broadcast { id, first, second },
            });
            return self.next_pm_desktop_notification(slot);
        }

        let stamp = self.message_stamp()?;
        let [x, y] = stamp.position;
        let y = self.pointer_clip.bottom - 1 - y;
        let time = (stamp.time_us / 1000) as u32;
        let record = pm_queue::post(0, id, first, second);
        let mut accepted = true;
        for window in windows.into_iter().take_while(|&window| window != 0) {
            if let Some(queue) = self.windows.pm_queue(window) {
                accepted &= self.pm_queues.post(&record, Some((queue, window)), time, x, y).is_ok();
            }
        }
        self.calls.replace_local_result(slot, i32::from(accepted))
    }

    fn resolve_pm_target(&self, slot: u8, source: u32, window: u32) -> Result<(u32, u32), u32> {
        let (caller, _) = self.calls.sender(slot)?;
        if source != 0 && self.pm_queues.owner_for_window_request(source)? != caller {
            return Err(EPERM);
        }
        let target = self.windows.pm_queue(window).ok_or(ENOENT)?;
        if target == source { return Err(EINVAL); }
        Ok((self.pm_queues.bound_process(target)?, target))
    }

    fn set_pm_window_text(&mut self, slot: u8, source: u32, window: u32, length: u32) -> Result<(), u32> {
        let (process, target) = self.resolve_pm_target(slot, source, window)?;
        if self.pm_call_transfers[usize::from(slot)].is_some() { return Err(EBUSY); }
        if length == 0 || length == pm_queue::NULL_WINDOW_TEXT {
            return self.calls.initiate_pm(slot, source, target, SessionMessage {
                process, window, id: pm_queue::PM_SET_WINDOW_TEXT, wparam: length, lparam: 0,
            });
        }
        let length = usize::from(u16::try_from(length).map_err(|_| EINVAL)?);
        let allocate = self.pm_data_allocate.ok_or(ENOSPC)?;
        let ram = allocate(length)?;
        self.pm_call_transfers[usize::from(slot)] = Some(PmCallTransfer {
            source, window, length, received: 0, kind: PmTransferKind::SetText, chunk_reply: None, ram,
        });
        Ok(())
    }

    fn query_pm_window_text(&mut self, slot: u8, source: u32, window: u32, capacity: u32, substitution: i32) -> Result<(), u32> {
        let (process, target) = self.resolve_pm_target(slot, source, window)?;
        let length = usize::from(u16::try_from(capacity).map_err(|_| EINVAL)?);
        if length > i16::MAX as usize { return Err(EINVAL); }
        if self.pm_call_transfers[usize::from(slot)].is_some() { return Err(EBUSY); }
        let allocate = self.pm_data_allocate.ok_or(ENOSPC)?;
        let ram = allocate(length.max(1))?;
        let transfer = PmCallTransfer {
            source, window, length, received: 0, kind: PmTransferKind::QueryText, chunk_reply: None, ram,
        };
        self.calls.initiate_pm(slot, source, target, SessionMessage {
            process, window, id: pm_queue::PM_QUERY_WINDOW_TEXT, wparam: capacity, lparam: substitution,
        })?;
        self.pm_call_transfers[usize::from(slot)] = Some(transfer);
        Ok(())
    }

    fn pm_saved_positions_slot(&self, queue: u32, token: u32) -> Result<usize, u32> {
        if self.calls.pm_payload_argument(queue, token, pm_queue::PM_WINDOW_POSITIONS)? != pm_queue::COLLECT_WINDOW_POSITIONS {
            return Err(EINVAL);
        }
        self.calls.pm_delivered_slot(queue, token, pm_queue::PM_WINDOW_POSITIONS)
    }

    fn begin_saved_positions(&mut self, slot: usize, count: u32) -> Result<(), u32> {
        if self.pm_call_transfers[slot].is_some() { return Err(EBUSY); }
        let length = usize::from(u16::try_from(count).map_err(|_| EINVAL)?) * pm_queue::WINDOW_POS_BYTES;
        if length == 0 { return Err(EINVAL); }
        let allocate = self.pm_data_allocate.ok_or(ENOSPC)?;
        self.pm_call_transfers[slot] = Some(PmCallTransfer {
            source: 0, window: 0, length, received: 0, kind: PmTransferKind::SavedPositions,
            chunk_reply: None, ram: allocate(length)?,
        });
        Ok(())
    }

    fn finish_saved_positions(&mut self, queue: u32, token: u32, slot: usize, count: u32) -> Result<(), u32> {
        if count == u32::MAX {
            self.pm_call_transfers[slot] = None;
        } else {
            let length = usize::from(u16::try_from(count).map_err(|_| EINVAL)?) * pm_queue::WINDOW_POS_BYTES;
            match &self.pm_call_transfers[slot] {
                None if length == 0 => (),
                Some(transfer) if transfer.kind == PmTransferKind::SavedPositions
                    && transfer.length == length && transfer.received == length => (),
                _ => return Err(EINVAL),
            }
        }
        self.calls.reply_pm_payload(queue, token, pm_queue::PM_WINDOW_POSITIONS, count as i32, &[])
    }

    fn upload_pm_queried_text(&mut self, queue: u32, token: u32, offset: usize, bytes: &[u8]) -> Result<(), u32> {
        let slot = self.calls.pm_delivered_slot(queue, token, pm_queue::PM_QUERY_WINDOW_TEXT)?;
        self.upload_pm_transfer_chunk(slot, PmTransferKind::QueryText, offset, bytes)
    }

    fn upload_pm_transfer_chunk(
        &mut self, slot: usize, kind: PmTransferKind, offset: usize, bytes: &[u8],
    ) -> Result<(), u32> {
        let transfer = self.pm_call_transfers[slot].as_mut().filter(|transfer| transfer.kind == kind).ok_or(ENOENT)?;
        if offset != transfer.received || bytes.is_empty() || bytes.len() > pm_queue::TEXT_CHUNK_BYTES
            || bytes.len() > transfer.length - transfer.received
        {
            return Err(EINVAL);
        }
        transfer.ram.write(offset, bytes);
        transfer.received += bytes.len();
        Ok(())
    }

    fn prepare_pm_transfer_chunk(
        &mut self, slot: u8, kind: PmTransferKind, offset: usize, expected: usize,
    ) -> Result<(), u32> {
        let CallResult::Returned(0, result) = self.calls.result(slot)? else { return Err(EINVAL); };
        let transfer = self.pm_call_transfers[usize::from(slot)].as_mut().filter(|transfer| transfer.kind == kind).ok_or(ENOENT)?;
        let copied = match kind {
            PmTransferKind::QueryText => (result as u32 >> 16) as usize,
            PmTransferKind::SavedPositions => usize::from(u16::try_from(result).map_err(|_| EINVAL)?) * pm_queue::WINDOW_POS_BYTES,
            PmTransferKind::SetText => return Err(EINVAL),
        };
        if transfer.chunk_reply.is_some() || copied != transfer.received || offset > copied || expected > copied - offset
            || !(1..=pm_queue::TEXT_CHUNK_BYTES).contains(&expected)
        {
            return Err(EINVAL);
        }
        transfer.chunk_reply = Some((offset, expected));
        Ok(())
    }

    fn upload_pm_window_text(&mut self, slot: u8, bytes: &[u8]) -> Result<usize, u32> {
        let transfer = self.pm_call_transfers[usize::from(slot)].as_mut().ok_or(EBADF)?;
        if bytes.is_empty() || bytes.contains(&0)
            || bytes.len() > transfer.length - transfer.received
        {
            return Err(EINVAL);
        }
        transfer.ram.write(transfer.received, bytes);
        transfer.received += bytes.len();
        if transfer.received == transfer.length {
            let (source, window, length) = (transfer.source, transfer.window, transfer.length);
            let (process, target) = self.resolve_pm_target(slot, source, window)?;
            self.calls.initiate_pm(slot, source, target, SessionMessage {
                process, window, id: pm_queue::PM_SET_WINDOW_TEXT, wparam: length as u32, lparam: 0,
            })?;
        }
        Ok(bytes.len())
    }

    fn read_pm_window_text(
        &self, queue: u32, token: u32, offset: usize, length: usize, output: &mut [u8],
    ) -> Result<usize, u32> {
        let slot = self.calls.pm_delivered_slot(queue, token, pm_queue::PM_SET_WINDOW_TEXT)?;
        let transfer = self.pm_call_transfers[slot].as_ref().ok_or(ENOENT)?;
        if offset > transfer.length || length > transfer.length - offset {
            return Err(EINVAL);
        }
        let output = output.get_mut(..length).ok_or(EINVAL)?;
        transfer.ram.read(offset, output);
        Ok(length)
    }

    fn notify_pm_window_destroying(&mut self, slot: u8, source: u32, destroyed: u32) -> Result<(), u32> {
        let (process, _) = self.calls.sender(slot)?;
        if self.pm_queues.owner_for_window_request(source)? != process
            || self.windows.pm_queue(destroyed) != Some(source)
                && self.pm_queues.destroy_scope(source).is_none_or(|root| !Self::pm_scope_contains(&self.windows, source, root, destroyed))
        {
            return Err(EPERM);
        }
        self.calls.notify(slot, None, 0)?;
        if !self.windows.pm_destroy_registered(destroyed) { return Ok(()); }
        let enumeration = self.windows.begin_pm_enumeration(process, 1)?;
        self.pm_desktop_notifications[usize::from(slot)] = Some(DesktopNotification {
            process, enumeration, source, kind: DesktopNotificationKind::WindowDestroying { destroyed },
        });
        self.next_pm_desktop_notification(slot)
    }

    fn next_pm_desktop_notification(&mut self, slot: u8) -> Result<(), u32> {
        self.calls.consume_immediate_result(slot)?;
        let batch = self.pm_desktop_notifications[usize::from(slot)].ok_or(EBADF)?;
        while let Some(window) = self.windows.next_pm_snapshot_window(
            batch.process, batch.enumeration, false, |windows, hwnd| {
                Self::pm_destruction_pending(&self.pm_queues, windows, hwnd)
            },
        )? {
            let Some(queue) = self.windows.pm_queue(window) else { continue; };
            let Ok(process) = self.pm_queues.bound_process(queue) else { continue; };
            let (id, wparam, second) = batch.kind.message();
            return self.calls.initiate_pm(slot, batch.source, queue, SessionMessage {
                process, window, id: u32::from(id), wparam, lparam: second as i32,
            });
        }
        let changed = self.finish_pm_desktop_notification(slot);
        self.calls.notify(slot, None, i32::from(changed))
    }

    fn finish_pm_desktop_notification(&mut self, slot: u8) -> bool {
        let Some(batch) = self.pm_desktop_notifications[usize::from(slot)].take() else { return false; };
        self.windows.end_pm_enumeration(batch.process, batch.enumeration);
        match batch.kind {
            DesktopNotificationKind::SystemColors { changed } => {
                self.windows.invalidate_pm_desktop(None);
                changed
            }
            DesktopNotificationKind::WindowDestroying { .. } | DesktopNotificationKind::Broadcast { .. } => true,
        }
    }

    fn set_caret_blink_time(&mut self, millis: u32) -> Result<(), u32> {
        self.caret_blink_changed_at = ((self.message_clock)()? / 1_000) as u32;
        self.caret_blink_time = millis;
        self.caret_blink_revision = self.caret_blink_revision.wrapping_add(1).max(1);
        Ok(())
    }

    fn pm_sys_value(&self, index: i16) -> i32 {
        match index {
            0 => self.mouse_button_swap,
            1 => self.double_click_time as i32,
            9 => self.caret_blink_time as i32,
            20 | 36 => HGC_WIDTH as i32,
            21 => HGC_HEIGHT as i32,
            26 | 27 => 1,
            37 => HGC_HEIGHT as i32 - self.pm_system_values.query(30),
            43 => if self.pointer_output.is_some() { 3 } else { 0 },
            44 => self.pointer_level() as i32,
            45 => self.pm_cursor.level().min(i32::MAX as u32) as i32,
            46 => self.pm_track.as_ref().map_or(0, |track| track.hidden.min(i32::MAX as u32) as i32),
            47 => pm_queue::TIMERS as i32,
            48 => i32::from(self.pointer_output.is_some()),
            _ => self.pm_system_values.query(index),
        }
    }

    fn pointer_level(&self) -> u32 {
        self.pm_pointer_level.unwrap_or_else(|| {
            u32::from(self.pointer_output.is_none() && !self.display.mouse_present())
        })
    }

    fn show_pm_pointer(&mut self, show: bool) -> bool {
        let level = self.pointer_level();
        let next = if show { level.checked_sub(1) } else { level.checked_add(1) };
        let Some(next) = next.filter(|&level| level <= i32::MAX as u32) else { return false; };
        self.pm_pointer_level = Some(next);
        true
    }

    fn set_pm_pointer(&mut self, slot: u8, handle: u32, shape: Option<pm_queue::pointer::PointerShape>) -> Result<(), u32> {
        let (process, _) = self.calls.sender(slot)?;
        self.calls.notify(slot, None, 0)?;
        if let Err(error) = self.pm_pointer.set(process, handle, shape) {
            self.calls.consume_immediate_result(slot)?;
            return Err(error);
        }
        self.pm_pointer_level = Some(self.pointer_level());
        self.calls.replace_local_result(slot, 1)
    }

    fn pm_set_sys_value(&mut self, index: i16, value: i32) -> Result<bool, u32> {
        if self.session_ended { return Err(EBADF); }
        match index {
            0 => self.mouse_button_swap = value,
            1 => self.double_click_time = value as u32,
            9 => self.set_caret_blink_time(value as u32)?,
            _ => return Ok(self.pm_system_values.set(index, value)),
        }
        Ok(true)
    }

    fn render_clipboard(
        &mut self, slot: u8, process: u32, lease: u32, format: u32, pm_source: Option<u32>,
    ) -> Result<(), u32> {
        if pm_source.is_none() && pm_only(format) { return Err(ENOENT); }
        let clipboard = self.clipboard.as_mut().ok_or(ENOENT)?;
        clipboard.begin_render(process, lease, slot, format, |owner| {
            let Some(owner) = owner else { return self.calls.notify(slot, None, 0); };
            let mut message = SessionMessage {
                process: owner.process, window: owner.window, id: WM_RENDERFORMAT, wparam: format, lparam: 0,
            };
            if let Some(target) = self.windows.pm_queue(owner.window) {
                message.id = u32::from(pm_queue::WM_RENDERFMT);
                message.wparam = u32::from(pm_format(format).ok_or(EINVAL)?);
                self.calls.initiate_pm(slot, pm_source.unwrap_or_default(), target, message)
            } else if pm_source.is_some() {
                self.calls.initiate(slot, message)
            } else {
                self.calls.notify(slot, Some(message), 0)
            }
        })
    }

    fn empty_clipboard(
        &mut self, slot: u8, process: u32, offset: u64, request: [u8; CLIPBOARD_EMPTY_BYTES],
        pm_source: Option<u32>,
    ) -> Result<usize, u32> {
        let [a, b, c, d, operation] = request;
        let lease = u32::from_le_bytes([a, b, c, d]);
        let clipboard = self.clipboard.as_mut().ok_or(ENOENT)?;
        match operation {
            CLIPBOARD_EMPTY_START if offset == 0 => {
                clipboard.begin_empty(process, lease, slot, |owner| {
                    let Some(owner) = owner.filter(|owner| owner.process != 0) else {
                        return self.calls.notify(slot, None, 0);
                    };
                    let mut message = SessionMessage {
                        process: owner.process, window: owner.window, id: WM_DESTROYCLIPBOARD, wparam: 0, lparam: 0,
                    };
                    if let Some(queue) = self.windows.pm_queue(owner.window) {
                        message.id = u32::from(pm_queue::WM_DESTROYCLIPBOARD);
                        self.calls.initiate_pm(slot, pm_source.unwrap_or(0), queue, message)
                    } else if pm_source.is_some() {
                        self.calls.initiate(slot, message)
                    } else {
                        self.calls.notify(slot, Some(message), 0)
                    }
                })?;
            }
            CLIPBOARD_EMPTY_FINISH => {
                let result = self.calls.result_size(slot);
                if result == 0 || offset != (CLIPBOARD_EMPTY_BYTES + result) as u64 {
                    return Err(EINVAL);
                }
                clipboard.finish_empty(process, lease, slot)?;
            }
            _ => return Err(EINVAL),
        }
        Ok(request.len())
    }

    fn change_clipboard_chain(&mut self, slot: u8, process: u32, window: u32, next: u32) -> Result<(), u32> {
        if self.clipboard.is_none() || !self.windows.owns(process, window) {
            return Err(ENOENT);
        }
        let viewer = ClipboardOwner { process, window };
        let removed = self.viewers.chain.remove(viewer, next, |removed, head| {
            self.calls.notify(slot, head.map(|head| chain_change(head, window, next)), i32::from(removed))
        })?;
        if removed {
            self.events.cancel_viewer_notifications(window);
        }
        Ok(())
    }

    fn call_clipboard_display(
        &mut self, slot: u8, process: u32, request: [u8; USER_CLIPBOARD_SCROLL_BYTES],
        rectangle: Option<[u8; USER_CLIPBOARD_RECT_BYTES]>,
    ) -> Result<(), u32> {
        let [viewer, id, packed] = core::array::from_fn(|i| {
            u32::from_le_bytes(request[i * 4..i * 4 + 4].try_into().unwrap())
        });
        let (wparam, lparam) = match (id, rectangle) {
            (WM_SIZECLIPBOARD, Some(_)) if packed == 0 => (viewer, 0),
            (WM_PAINTCLIPBOARD, Some(_)) if (packed >> 1) as usize <= USER_CLIPBOARD_PAINT_MAX => (viewer, (packed & 1) as i32),
            (WM_ASKCBFORMATNAME, None) if packed as usize <= USER_CLIPBOARD_NAME_MAX => (packed, 0),
            (WM_HSCROLLCLIPBOARD | WM_VSCROLLCLIPBOARD, None) => match packed & 0xffff {
                SB_THUMBPOSITION => (viewer, packed as i32),
                code @ (0..=3 | 6..=8) => (viewer, code as i32),
                _ => return Err(EINVAL),
            },
            _ => return Err(EINVAL),
        };
        if !self.windows.owns(process, viewer) {
            return Err(EPERM);
        }
        let owner = self.clipboard.as_ref().and_then(ClipboardControl::owner_display).ok_or(ENOENT)?;
        let message = SessionMessage {
            process: owner.process, window: owner.window, id, wparam, lparam,
        };
        match rectangle {
            Some(rectangle) if id == WM_PAINTCLIPBOARD => self.calls.initiate_paint(slot, message, rectangle, (packed >> 1) as usize),
            Some(rectangle) => self.calls.notify_rectangle(slot, message, rectangle),
            // Name replies always use a call token, including when both windows are local.
            None if id == WM_ASKCBFORMATNAME => self.calls.initiate(slot, message),
            None => self.calls.notify(slot, Some(message), 0),
        }
    }

    fn call_target(&self, process: u32, bytes: &[u8]) -> Result<SessionMessage, u32> {
        let (target, source) = bytes.split_at_checked(USER_MESSAGE_BYTES).ok_or(EINVAL)?;
        let target = SessionMessage::from_bytes(target.try_into().unwrap());
        if target.window == 0 {
            return Err(EINVAL);
        }
        match source {
            [] if target.id >= WM_USER => (),
            [] if matches!(target.id, USER_SCROLL_EDIT | USER_SCROLL_EDIT_VERTICAL)
                && matches!(target.wparam, 0..=4 | 0x0406 | 0x040e) => (),
            [] if target.id == USER_SET_EDIT_REDRAW && target.lparam == 0 => (),
            [] if target.id == USER_UPDATE_WINDOW && target.wparam & !USER_UPDATE_FLAGS == 0 && target.lparam == 0 => (),
            [] if target.id == USER_REFRESH_WINDOW_TREE && target.wparam == 0 && target.lparam == 0 => (),
            [] if target.id == USER_QUERY_REFRESH_ROOT && target.process == process && target.lparam == 0 => (),
            [] if target.lparam == 0 && ((target.id == WM_QUERYENDSESSION && target.wparam == 2)
                || (target.id == WM_ENDSESSION && target.wparam <= 1)) => {
                if self.windows.first_published(process).is_none() {
                    return Err(EPERM);
                }
            }
            [] if matches!(target.id, USER_CLIENT_TO_SCREEN | USER_SCREEN_TO_CLIENT | USER_QUERY_WINDOW_AT_POINT) => (),
            [] if target.id == USER_ENABLE_WINDOW && target.wparam <= 1 && target.lparam == 0 => (),
            [] if target.id == USER_SUSPEND_DIALOG_OWNER && target.wparam == 0 && target.lparam == 0 => (),
            [] if target.id == USER_RESTORE_DIALOG_OWNER && matches!(target.lparam, 0..=3) => (),
            [] if target.id == USER_GET_CLASS_NAME && target.lparam == 0
                && target.wparam as usize <= USER_WINDOW_CLASS_BYTES + 1 => (),
            [] if target.id == USER_QUERY_WINDOW_PARENT
                && matches!(target.wparam, 0 | USER_PARENT_IDENTITY) && target.lparam == 0 => (),
            [] if target.id == USER_QUERY_CLIENT_RECT
                && matches!(target.wparam, 0 | USER_CLIENT_RECT_SCREEN) && target.lparam == 0 => (),
            [] if matches!(target.id, USER_QUERY_CHILDREN | USER_QUERY_WINDOW_EXISTS
                | USER_QUERY_WINDOW_ENABLED | USER_QUERY_WINDOW_VISIBILITY | USER_QUERY_WINDOW_RECT
                | USER_GET_WINDOW_TEXT_LENGTH | USER_QUERY_EDIT_RECT | USER_GET_EDIT_SELECTION)
                && target.wparam == 0 && target.lparam == 0 => (),
            [] if target.id == USER_SET_EDIT_SELECTION => (),
            [] if target.id == USER_QUERY_FOREIGN_CHILD && target.lparam == 0 => (),
            [] if target.id == USER_QUERY_SESSION_ANCESTOR && target.wparam != 0 && target.lparam != 0 => (),
            [] if target.id == USER_QUERY_WINDOW_CHILD && target.wparam != 0 && target.lparam == 0 => {
                if !self.windows.owns(target.process, target.wparam) {
                    return Err(ENOENT);
                }
            }
            [] if target.id == USER_GET_WINDOW_TEXT && target.lparam == 0
                && target.wparam as usize <= USER_WINDOW_TEXT_BYTES => (),
            [] if target.id == USER_GET_EDIT_LINE
                && (1..=USER_WINDOW_TEXT_BYTES as u32).contains(&target.wparam) => (),
            [] if target.id == USER_GET_LISTBOX_TEXT && target.wparam as usize <= USER_WINDOW_TEXT_BYTES => (),
            &[a, b, c, d] if matches!(target.id, WM_DRAWCLIPBOARD | WM_CHANGECBCHAIN) => {
                let window = u32::from_le_bytes([a, b, c, d]);
                let viewer = ClipboardOwner { process, window };
                let receiver = ClipboardOwner { process: target.process, window: target.window };
                if !self.windows.owns(process, window) || self.viewers.chain.successor(viewer) != Some(receiver) {
                    return Err(EPERM);
                }
            }
            _ => return Err(EINVAL),
        }
        if !self.windows.owns(target.process, target.window) {
            return Err(ENOENT);
        }
        Ok(target)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum GraphicsNode {
    Standard(DeviceNode),
    SysmemControl(u32),
    SysmemLease { id: u32, usage: u32 },
    #[cfg(test)]
    Hgc,
    Control,
    ControlWriter(u32),
    ControlResume,
    GreSession,
    GreRegistration { process: u32, id: u32 },
    GreSegmentControl,
    GreSegmentAllocation(u32),
    GreSegments,
    GreSegment(u32),
    FontCatalog { os2: bool },
    FontControl { os2: bool },
    FontReferences,
    FontReference(u32),
    Printer,
    PrinterControl(Option<u32>),
    Speaker,
    VirtioInput,
    Audio,
    MessageControl,
    MessageOpen(u8),
    Clipboard(bool),
    ClipboardStream { slot: u8, native: bool },
    PmClipboard,
    PmClipboardStream(u8),
    ClipboardInfo,
    ClipboardViewer,
    ClipboardViewerEdit(u8),
    WindowIdentity,
    WindowRead(u32),
    WindowRelease(u32),
    #[cfg(test)]
    ChildLayer,
    #[cfg(test)]
    ChildLayerWriter(u32),
    TopLevelWindows,
    LayoutCounts,
    SystemMenuFlags,
    SystemMenuItems,
    SystemMenuCommands,
    SystemMenuOrder(bool),
    SystemMenuTrees,
    SystemMenuTree(u32),
    SystemMenuOrderWriter { child: bool, process: u32, registration: u32, reply: Option<u8> },
    SystemMenuWriter { process: u32, registration: u32, items: bool },
    SystemMenuCommandWriter { process: u32, registration: u32 },
    UpdateTopLevelWindows { process: u32, registration: u32 },
    WindowFocus,
    WindowSystemModal,
    SystemModalExchange { process: u32, registration: u32, slot: u8 },
    DoubleClickTime,
    MouseSwap,
    CaretBlinkTime,
    CaretBlinkWatch(u32, Option<(u32, u32)>),
    WindowCaret,
    UserTimer,
    TimerControl,
    TimerUpdate { process: u32, registration: u32, reply: Option<u8> },
    UpdateCaretOwner { process: u32, registration: u32 },
    WindowCapture,
    CaptureWatch(Option<(u32, u32)>),
    InputOwnerExchange { process: u32, registration: u32, capture: bool, slot: u8 },
    UpdateInputOwner { process: u32, registration: u32, capture: bool },
    FindWindow,
    FindWindowOpen(u8),
    FindWindowClasses(u32),
    UserEvent,
    EventRead { process: u32, lease: u32 },
    EventPost { process: u32, registration: Option<u32> },
    PmQueue,
    PmQueueOwner(u32),
    PmQueuePost,
    PmSend,
    PmWindowDcs { cached: bool },
    PmWindowDc { window: u32, cached: bool },
    PmWindowDcOpen { window: u32, cached: bool, lease: NonZeroU32 },
    PmCall(u8),
    UserKeyboard,
    UserKeyboardState,
    UserInput,
    InputRead { process: u32, registration: NonZeroU32, keys_only: bool },
    KeyWrite(u32),
    UserPointer,
    PointerWrite { process: u32, registration: u32 },
    UserSend,
    SentRead { process: u32, registration: u32 },
    SentReply { process: u32, registration: u32 },
    SentCall(u8),
}


fn xor_pm_cursor(display: &mut impl FrameSink, clip: &dcpu32_gdi::Region, shape: dcpu32_gdi::Rect, flags: u32) {
    let mut row = [0; HGC_STRIDE];
    for rect in clip.rectangles() {
        for y in rect.top..rect.bottom {
            let scanline = HGC_HEIGHT - 1 - y as usize;
            display.read_visible_row(scanline, &mut row);
            for x in rect.left..rect.right {
                let edge = x == shape.left || x == shape.right - 1 || y == shape.top || y == shape.bottom - 1;
                let frame = flags & cursor::FRAME == 0 || edge;
                let shade = flags & cursor::HALFTONE == 0 || (x ^ y) & 1 == 0;
                if frame && shade { row[x as usize / 8] ^= 0x80 >> (x as usize % 8); }
            }
            display.write_visible_row(scanline, &row);
        }
    }
}

impl<D: FrameSink> Tree for GraphicsExport<'_, D> {
    type Node = GraphicsNode;

    fn attach(&mut self, user: &[u8], uid: u32, export: &[u8]) -> Result<Self::Node, u32> {
        self.standard.attach(user, uid, export).map(GraphicsNode::Standard)
    }

    fn walk(&mut self, parent: Self::Node, name: &[u8]) -> Result<Self::Node, u32> {
        if let GraphicsNode::Standard(node) = parent {
            if node != DeviceNode::Root {
                return self.standard.walk(node, name).map(GraphicsNode::Standard);
            }
        }
        if matches!(parent, GraphicsNode::FontReferences | GraphicsNode::GreSegments | GraphicsNode::SystemMenuTrees) && name == b".." {
            return Ok(GraphicsNode::Standard(DeviceNode::Root));
        }
        if parent == GraphicsNode::SystemMenuTrees {
            let id = decimal_id(name).ok_or(ENOENT)?;
            return self.system_menu_order.payload(id).map(|_| GraphicsNode::SystemMenuTree(id)).ok_or(ENOENT);
        }
        if let GraphicsNode::PmWindowDcs { cached } = parent {
            if name == b".." { return Ok(GraphicsNode::Standard(DeviceNode::Root)); }
            let window = decimal_id(name).ok_or(ENOENT)?;
            return self.windows.pm_exists(window).then_some(GraphicsNode::PmWindowDc { window, cached }).ok_or(ENOENT);
        }
        if parent == GraphicsNode::GreSegments {
            let id = decimal_id(name).ok_or(ENOENT)?;
            return self.gre_segments.as_ref().and_then(|store| store.size(id))
                .map(|_| GraphicsNode::GreSegment(id)).ok_or(ENOENT);
        }
        if parent == GraphicsNode::FontReferences {
            let id = decimal_id(name).ok_or(ENOENT)?;
            return self.gpi_fonts.as_ref()
                .filter(|fonts| fonts.modules().any(|module| module == id))
                .map(|_| GraphicsNode::FontReference(id))
                .ok_or(ENOENT);
        }
        if parent != GraphicsNode::Standard(DeviceNode::Root) {
            return Err(ENOTDIR);
        }
        match name {
            b"hgcctl" => Ok(GraphicsNode::Control),
            b"gresession" => Ok(GraphicsNode::GreSession),
            b"gresegctl" if self.gre_segments.is_some() => Ok(GraphicsNode::GreSegmentControl),
            b"gresegs" if self.gre_segments.is_some() => Ok(GraphicsNode::GreSegments),
            b"sysmem-hgc" if self.standard.video_buffers.is_some() => Ok(GraphicsNode::SysmemControl(crate::sysmem::HGC_SCANOUT)),
            b"sysmem-gpu" if self.color.is_some() => Ok(GraphicsNode::SysmemControl(crate::sysmem::GPU_SCANOUT)),
            b"gdifonts" if self.fonts.is_some() => Ok(GraphicsNode::FontCatalog { os2: false }),
            b"gdifontctl" if self.fonts.is_some() => Ok(GraphicsNode::FontControl { os2: false }),
            b"gpifonts" if self.gpi_fonts.is_some() => Ok(GraphicsNode::FontCatalog { os2: true }),
            b"gpifontref" if self.gpi_fonts.is_some() => Ok(GraphicsNode::FontReferences),
            b"gpifontctl" if self.gpi_fonts.is_some() => Ok(GraphicsNode::FontControl { os2: true }),
            b"lpt1" if self.parallel.is_some() => Ok(GraphicsNode::Printer),
            b"lpt1ctl" if self.parallel.is_some() => Ok(GraphicsNode::PrinterControl(None)),
            b"input0" if self.input_events.is_some() => Ok(GraphicsNode::VirtioInput),
            b"audio" if self.audio_output.is_some() => Ok(GraphicsNode::Audio),
            b"speaker" if self.speaker.is_some() => Ok(GraphicsNode::Speaker),
            b"usermsg" if self.messages.is_some() => Ok(GraphicsNode::MessageControl),
            b"userclipboard" if self.clipboard.is_some() => Ok(GraphicsNode::Clipboard(false)),
            b"userclipopen" if self.clipboard.is_some() => Ok(GraphicsNode::Clipboard(true)),
            b"pmclipboard" if self.clipboard.is_some() => Ok(GraphicsNode::PmClipboard),
            b"userclipinfo" if self.clipboard.is_some() => Ok(GraphicsNode::ClipboardInfo),
            b"userclipview" if self.clipboard.is_some() => Ok(GraphicsNode::ClipboardViewer),
            b"userwindow" => Ok(GraphicsNode::WindowIdentity),
            b"usertoplevel" => Ok(GraphicsNode::TopLevelWindows),
            b"userlayout" => Ok(GraphicsNode::LayoutCounts),
            b"usermenuflags" => Ok(GraphicsNode::SystemMenuFlags),
            b"usermenuitems" => Ok(GraphicsNode::SystemMenuItems),
            b"usermenucommands" => Ok(GraphicsNode::SystemMenuCommands),
            b"usermenutoporder" => Ok(GraphicsNode::SystemMenuOrder(false)),
            b"usermenuchildorder" => Ok(GraphicsNode::SystemMenuOrder(true)),
            b"usermenutrees" => Ok(GraphicsNode::SystemMenuTrees),
            b"usersysmodal" => Ok(GraphicsNode::WindowSystemModal),
            b"userfocus" => Ok(GraphicsNode::WindowFocus),
            b"userdblclick" => Ok(GraphicsNode::DoubleClickTime),
            b"usermouseswap" => Ok(GraphicsNode::MouseSwap),
            b"usercaretblink" => Ok(GraphicsNode::CaretBlinkTime),
            b"usercaret" => Ok(GraphicsNode::WindowCaret),
            b"usertimer" if self.timer_clock.is_some() => Ok(GraphicsNode::UserTimer),
            b"usertimerctl" if self.timer_clock.is_some() => Ok(GraphicsNode::TimerControl),
            b"usercapture" => Ok(GraphicsNode::WindowCapture),
            b"userfind" => Ok(GraphicsNode::FindWindow),
            b"userevent" => Ok(GraphicsNode::UserEvent),
            b"pmqueue" => Ok(GraphicsNode::PmQueue),
            b"pmsend" => Ok(GraphicsNode::PmSend),
            b"pmwindowdc" => Ok(GraphicsNode::PmWindowDcs { cached: false }),
            b"pmwindowps" => Ok(GraphicsNode::PmWindowDcs { cached: true }),
            b"userkbd" => Ok(GraphicsNode::UserKeyboard),
            b"userkbdstate" => Ok(GraphicsNode::UserKeyboardState),
            b"userinput" => Ok(GraphicsNode::UserInput),
            b"userpointer" => Ok(GraphicsNode::UserPointer),
            b"usersend" => Ok(GraphicsNode::UserSend),
            _ => self.standard.walk(DeviceNode::Root, name).map(GraphicsNode::Standard),
        }
    }

    fn qid(&self, node: Self::Node) -> Qid {
        let path = match node {
            GraphicsNode::Standard(node) => return self.standard.qid(node),
            GraphicsNode::SysmemControl(usage) | GraphicsNode::SysmemLease { usage, .. } =>
                if usage == crate::sysmem::GPU_SCANOUT { 49 } else { 46 + u64::from(usage) },
            #[cfg(test)]
            GraphicsNode::Hgc => 2,
            GraphicsNode::Control | GraphicsNode::ControlWriter(_) | GraphicsNode::ControlResume => 3,
            GraphicsNode::GreSession | GraphicsNode::GreRegistration { .. } => 33,
            GraphicsNode::GreSegmentControl | GraphicsNode::GreSegmentAllocation(_) => 37,
            GraphicsNode::GreSegments => 38,
            GraphicsNode::LayoutCounts => 39,
            GraphicsNode::SystemMenuFlags | GraphicsNode::SystemMenuWriter { items: false, .. } => 40,
            GraphicsNode::SystemMenuItems | GraphicsNode::SystemMenuWriter { items: true, .. } => 41,
            GraphicsNode::SystemMenuCommands | GraphicsNode::SystemMenuCommandWriter { .. } => 42,
            GraphicsNode::SystemMenuOrder(child) | GraphicsNode::SystemMenuOrderWriter { child, .. } => 43 + u64::from(child),
            GraphicsNode::SystemMenuTrees => 45,
            GraphicsNode::SystemMenuTree(id) => (3u64 << 32) | u64::from(id),
            GraphicsNode::GreSegment(id) => (2u64 << 32) | u64::from(id),
            GraphicsNode::FontCatalog { os2: false } => 4,
            GraphicsNode::FontControl { os2: false } => 5,
            GraphicsNode::FontCatalog { os2: true } => 34,
            GraphicsNode::FontControl { os2: true } => 35,
            GraphicsNode::FontReferences => 36,
            GraphicsNode::FontReference(id) => (1u64 << 32) | u64::from(id),
            GraphicsNode::Printer => 6,
            GraphicsNode::PrinterControl(_) => 18,
            GraphicsNode::Speaker => 17,
            GraphicsNode::VirtioInput => 50,
            GraphicsNode::Audio => 51,
            GraphicsNode::PmQueue | GraphicsNode::PmQueueOwner(_) | GraphicsNode::PmQueuePost => 52,
            GraphicsNode::PmSend | GraphicsNode::PmCall(_) => 53,
            GraphicsNode::PmClipboard | GraphicsNode::PmClipboardStream(_) => 54,
            GraphicsNode::PmWindowDcs { cached } => 55 + u64::from(cached),
            GraphicsNode::PmWindowDc { window, cached } | GraphicsNode::PmWindowDcOpen { window, cached, .. } =>
                ((4 + u64::from(cached)) << 32) | u64::from(window),
            GraphicsNode::MessageControl | GraphicsNode::MessageOpen(_) => 7,
            GraphicsNode::Clipboard(false) | GraphicsNode::ClipboardStream { native: false, .. } => 8,
            GraphicsNode::Clipboard(true) | GraphicsNode::ClipboardStream { native: true, .. } => 14,
            GraphicsNode::ClipboardInfo => 9,
            GraphicsNode::WindowIdentity | GraphicsNode::WindowRead(_) | GraphicsNode::WindowRelease(_) => 10,
            GraphicsNode::TopLevelWindows | GraphicsNode::UpdateTopLevelWindows { .. } => 15,
            #[cfg(test)]
            GraphicsNode::ChildLayer | GraphicsNode::ChildLayerWriter(_) => 30,
            GraphicsNode::WindowFocus | GraphicsNode::InputOwnerExchange { capture: false, .. } | GraphicsNode::UpdateInputOwner { capture: false, .. } => 19,
            GraphicsNode::WindowCapture | GraphicsNode::CaptureWatch(_) | GraphicsNode::InputOwnerExchange { capture: true, .. } | GraphicsNode::UpdateInputOwner { capture: true, .. } => 22,
            GraphicsNode::WindowSystemModal | GraphicsNode::SystemModalExchange { .. } => 29,
            GraphicsNode::DoubleClickTime => 23,
            GraphicsNode::MouseSwap => 32,
            GraphicsNode::CaretBlinkTime | GraphicsNode::CaretBlinkWatch(..) => 24,
            GraphicsNode::WindowCaret | GraphicsNode::UpdateCaretOwner { .. } => 25,
            GraphicsNode::UserTimer => 26,
            GraphicsNode::TimerControl | GraphicsNode::TimerUpdate { .. } => 27,
            GraphicsNode::FindWindow | GraphicsNode::FindWindowOpen(_) | GraphicsNode::FindWindowClasses(_) => 16,
            GraphicsNode::UserEvent | GraphicsNode::EventRead { .. } | GraphicsNode::EventPost { .. } => 11,
            GraphicsNode::UserKeyboard | GraphicsNode::InputRead { keys_only: true, .. } | GraphicsNode::KeyWrite(_) => 20,
            GraphicsNode::UserKeyboardState => 31,
            GraphicsNode::UserInput | GraphicsNode::InputRead { keys_only: false, .. } => 21,
            GraphicsNode::UserPointer | GraphicsNode::PointerWrite { .. } => 28,
            GraphicsNode::ClipboardViewer | GraphicsNode::ClipboardViewerEdit(_) => 12,
            GraphicsNode::UserSend | GraphicsNode::SentRead { .. } | GraphicsNode::SentReply { .. } | GraphicsNode::SentCall(_) => 13,
        };
        Qid {
            kind: if matches!(node, GraphicsNode::FontReferences | GraphicsNode::GreSegments | GraphicsNode::SystemMenuTrees
                | GraphicsNode::PmWindowDcs { .. }) { 0x80 } else { 0 },
            version: 0,
            path,
        }
    }

    fn stat(&self, node: Self::Node) -> Stat {
        let mode = match node {
            GraphicsNode::Standard(node) => return self.standard.stat(node),
            GraphicsNode::SysmemControl(usage) | GraphicsNode::SysmemLease { usage, .. } =>
                S_IFCHR | if usage != 0 { 0o600 } else { 0o666 },
            #[cfg(test)]
            GraphicsNode::Hgc => S_IFCHR | 0o200,
            GraphicsNode::Control | GraphicsNode::ControlWriter(_) | GraphicsNode::ControlResume => S_IFCHR | 0o600,
            GraphicsNode::GreSession | GraphicsNode::GreRegistration { .. } => S_IFCHR | 0o444,
            GraphicsNode::FontReferences | GraphicsNode::GreSegments | GraphicsNode::SystemMenuTrees
            | GraphicsNode::PmWindowDcs { .. } => crate::stat::S_IFDIR | 0o555,
            GraphicsNode::PmWindowDc { .. } | GraphicsNode::PmWindowDcOpen { .. } => crate::stat::S_IFREG | 0o666,
            GraphicsNode::GreSegmentControl | GraphicsNode::GreSegmentAllocation(_) => S_IFCHR | 0o666,
            GraphicsNode::SystemMenuTree(_) => crate::stat::S_IFREG | 0o444,
            GraphicsNode::GreSegment(_) => crate::stat::S_IFREG | 0o666,
            GraphicsNode::FontCatalog { .. } | GraphicsNode::FontReference(_) => S_IFCHR | 0o444,
            GraphicsNode::FontControl { .. } | GraphicsNode::Printer | GraphicsNode::PrinterControl(_) | GraphicsNode::Speaker => S_IFCHR | 0o222,
            GraphicsNode::MessageControl | GraphicsNode::MessageOpen(_) => S_IFCHR | 0o666,
            GraphicsNode::Clipboard(_) | GraphicsNode::ClipboardStream { .. }
            | GraphicsNode::PmClipboard | GraphicsNode::PmClipboardStream(_) => S_IFCHR | 0o666,
            GraphicsNode::ClipboardInfo => S_IFCHR | 0o444,
            GraphicsNode::ClipboardViewer | GraphicsNode::ClipboardViewerEdit(_) => S_IFCHR | 0o666,
            GraphicsNode::WindowIdentity | GraphicsNode::WindowRead(_) | GraphicsNode::WindowRelease(_) => S_IFCHR | 0o666,
            GraphicsNode::TopLevelWindows | GraphicsNode::UpdateTopLevelWindows { .. } => S_IFCHR | 0o666,
            GraphicsNode::LayoutCounts => S_IFCHR | 0o444,
            GraphicsNode::SystemMenuFlags | GraphicsNode::SystemMenuItems
            | GraphicsNode::SystemMenuWriter { .. } | GraphicsNode::SystemMenuCommands
            | GraphicsNode::SystemMenuCommandWriter { .. } | GraphicsNode::SystemMenuOrder(_)
            | GraphicsNode::SystemMenuOrderWriter { .. } => S_IFCHR | 0o666,
            #[cfg(test)]
            GraphicsNode::ChildLayer | GraphicsNode::ChildLayerWriter(_) => S_IFCHR | 0o222,
            GraphicsNode::WindowSystemModal | GraphicsNode::SystemModalExchange { .. }
            | GraphicsNode::WindowFocus | GraphicsNode::WindowCapture | GraphicsNode::CaptureWatch(_) | GraphicsNode::InputOwnerExchange { .. } | GraphicsNode::UpdateInputOwner { .. } => S_IFCHR | 0o666,
            GraphicsNode::FindWindow | GraphicsNode::FindWindowOpen(_) | GraphicsNode::FindWindowClasses(_) => S_IFCHR | 0o666,
            GraphicsNode::DoubleClickTime | GraphicsNode::MouseSwap | GraphicsNode::CaretBlinkTime | GraphicsNode::CaretBlinkWatch(..) => S_IFCHR | 0o666,
            GraphicsNode::WindowCaret | GraphicsNode::UpdateCaretOwner { .. } => S_IFCHR | 0o666,
            GraphicsNode::VirtioInput => S_IFCHR | 0o444,
            GraphicsNode::Audio => S_IFCHR | 0o222,
            GraphicsNode::UserTimer => S_IFCHR | 0o444,
            GraphicsNode::TimerControl | GraphicsNode::TimerUpdate { .. } => S_IFCHR | 0o666,
            GraphicsNode::UserEvent | GraphicsNode::EventRead { .. } | GraphicsNode::EventPost { .. } => S_IFCHR | 0o666,
            GraphicsNode::PmQueue | GraphicsNode::PmQueueOwner(_) | GraphicsNode::PmQueuePost => S_IFCHR | 0o666,
            GraphicsNode::PmSend | GraphicsNode::PmCall(_) => S_IFCHR | 0o666,
            GraphicsNode::UserKeyboard | GraphicsNode::InputRead { keys_only: true, .. } | GraphicsNode::KeyWrite(_) => S_IFCHR | 0o666,
            GraphicsNode::UserInput | GraphicsNode::UserKeyboardState | GraphicsNode::InputRead { keys_only: false, .. } => S_IFCHR | 0o444,
            GraphicsNode::UserPointer | GraphicsNode::PointerWrite { .. } => S_IFCHR | 0o666,
            GraphicsNode::UserSend | GraphicsNode::SentRead { .. } | GraphicsNode::SentReply { .. } | GraphicsNode::SentCall(_) => S_IFCHR | 0o666,
        };
        let mut stat = Stat::device(0, self.qid(node).path, mode);
        if let GraphicsNode::SystemMenuTree(id) = node {
            stat.st_size = self.system_menu_order.payload(id).map_or(0, |tree| tree.len() as i64);
        }
        if let GraphicsNode::GreSegment(id) = node {
            stat.st_size = self.gre_segments.as_ref().and_then(|store| store.size(id)).unwrap_or(0) as i64;
        }
        stat.st_rdev = match node {
            GraphicsNode::UserEvent | GraphicsNode::EventRead { .. } | GraphicsNode::EventPost { .. } => USER_EVENT_RDEV,
            GraphicsNode::PmQueue | GraphicsNode::PmQueueOwner(_) | GraphicsNode::PmQueuePost
            | GraphicsNode::PmSend | GraphicsNode::PmCall(_)
            | GraphicsNode::PmClipboard | GraphicsNode::PmClipboardStream(_) => PM_QUEUE_RDEV,
            GraphicsNode::UserKeyboard | GraphicsNode::UserInput | GraphicsNode::InputRead { .. } | GraphicsNode::KeyWrite(_) => USER_KEYBOARD_RDEV,
            GraphicsNode::UserSend | GraphicsNode::SentRead { .. } | GraphicsNode::SentReply { .. } | GraphicsNode::SentCall(_) => USER_SEND_RDEV,
            GraphicsNode::CaretBlinkTime | GraphicsNode::CaretBlinkWatch(..) => USER_CARET_BLINK_RDEV,
            GraphicsNode::WindowCapture | GraphicsNode::CaptureWatch(_) => USER_CAPTURE_RDEV,
            _ => stat.st_rdev,
        };
        stat
    }

    fn getattr(&self, node: Self::Node) -> Result<Stat, u32> {
        match node {
            GraphicsNode::Standard(node) => self.standard.getattr(node),
            _ => Ok(self.stat(node)),
        }
    }

    fn setattr(&mut self, node: Self::Node, request: super::SetAttributes, writable: Option<bool>) -> Result<(), u32> {
        let GraphicsNode::Standard(node) = node else { return Err(crate::EROFS); };
        self.standard.setattr(node, request, writable)
    }

    fn stat_open(&self, node: Self::Node, io_node: Self::Node) -> Result<Stat, u32> {
        if let (GraphicsNode::Standard(node), GraphicsNode::Standard(io)) = (node, io_node) {
            return self.standard.stat_open(node, io);
        }
        let mut stat = self.stat(node);
        stat.st_size = match io_node {
            GraphicsNode::PmWindowDcOpen { window, lease, .. } => {
                let (slot, _) = self.windows.pm_window_dc_access(window, lease)?;
                self.pm_window_dc_reads[slot].filter(|read| read.lease == lease)
                    .map_or(super::pm_window_dc::GEOMETRY_BYTES, |read| read.length) as i64
            }
            GraphicsNode::PmQueueOwner(handle)
                if self.pm_queues.dispatches_sent(handle) && self.calls.pm_call_pending(handle)
                => pm_queue::SEND_BYTES as i64,
            GraphicsNode::PmQueueOwner(handle) => {
                if let Some(window) = self.pm_queues.pending_destroy(handle) {
                    if self.windows.pm_subtree_locked(window) || self.windows.pm_visibility_change(handle).is_err() {
                        0
                    } else { 4 }
                } else {
                    let ready = self.pm_queues.ready_bytes(handle, self.pm_queue_time(handle)?, |parent, hwnd| {
                        self.windows.pm_in_subtree(parent, hwnd)
                    })?;
                    if ready == 0 && self.pm_paint(handle).is_some() { pm_queue::MESSAGE_BYTES as i64 } else { ready }
                }
            }
            GraphicsNode::PmCall(slot) => {
                if let Some((_, queue, request)) = self.calls.pending_pm_lock(slot) {
                    i64::from(self.pm_lock_ready(queue, request)) * pm_queue::SEND_RESULT_BYTES as i64
                } else {
                    self.calls.result_size(slot) as i64
                }
            }
            GraphicsNode::PmClipboardStream(slot) => self.clipboard.as_ref().ok_or(EBADF)?.pm_ready(slot)?,
            GraphicsNode::CaptureWatch(owner) => i64::from(owner != self.windows.capture()) * 8,
            GraphicsNode::CaretBlinkWatch(revision, owner) => {
                i64::from(revision != self.caret_blink_revision || owner != self.windows.caret())
                    * USER_CARET_BLINK_BYTES as i64
            }
            GraphicsNode::EventRead { process, lease } => {
                self.check_registration(process, lease)?;
                self.events.pending_bytes(process) as i64
            }
            GraphicsNode::InputRead { process, registration, keys_only } => {
                self.check_input_registration(process, registration)?;
                self.input.pending_bytes(process, keys_only) as i64
            }
            GraphicsNode::SentRead { process, registration } => {
                self.check_registration(process, registration)?;
                (self.calls.pending_bytes(process)
                    + usize::from(self.windows.lifecycle_notice_ready(process)) * USER_CALL_BYTES) as i64
            }
            GraphicsNode::SentCall(slot) => {
                let (process, registration) = self.calls.sender(slot)?;
                self.check_registration(process, registration)?;
                self.calls.result_size(slot) as i64
            }
            _ => stat.st_size,
        };
        Ok(stat)
    }

    fn read_link(&mut self, _node: Self::Node, _output: &mut [u8]) -> Result<usize, u32> {
        Err(EINVAL)
    }

    fn open(&mut self, node: Self::Node, flags: u32) -> Result<(), u32> {
        match node {
            GraphicsNode::Standard(node) => self.standard.open(node, flags),
            GraphicsNode::Control if flags == O_WRONLY => Ok(()),
            GraphicsNode::VirtioInput if flags == O_RDONLY && self.input_events.is_some() => Ok(()),
            GraphicsNode::Audio if flags == O_WRONLY && self.audio_output.is_some() => Ok(()),
            GraphicsNode::VirtioInput | GraphicsNode::Audio => Err(EACCES),
            GraphicsNode::Speaker if flags == O_WRONLY && self.speaker.is_some() => Ok(()),
            GraphicsNode::Control | GraphicsNode::ControlWriter(_) | GraphicsNode::ControlResume | GraphicsNode::Speaker => Err(EACCES),
            GraphicsNode::GreSession | GraphicsNode::GreRegistration { .. }
            | GraphicsNode::GreSegmentControl | GraphicsNode::GreSegmentAllocation(_) | GraphicsNode::GreSegment(_) => Err(EACCES),
            GraphicsNode::SystemMenuTrees | GraphicsNode::GreSegments | GraphicsNode::PmWindowDcs { .. }
                if matches!(flags, O_RDONLY | crate::O_DIRECTORY) => Ok(()),
            GraphicsNode::PmWindowDcs { .. } => Err(crate::EISDIR),
            GraphicsNode::PmWindowDc { .. } | GraphicsNode::PmWindowDcOpen { .. } => Err(EACCES),
            GraphicsNode::SystemMenuTrees => Err(crate::EISDIR),
            GraphicsNode::SysmemControl(_) | GraphicsNode::SysmemLease { .. } => Err(EACCES),
            GraphicsNode::SystemMenuTree(id) if flags == O_RDONLY => {
                self.system_menu_order.payload(id).map(|_| ()).ok_or(ENOENT)
            }
            GraphicsNode::SystemMenuTree(_) => Err(EACCES),
            GraphicsNode::GreSegments => Err(crate::EISDIR),
            GraphicsNode::FontReferences if matches!(flags, O_RDONLY | crate::O_DIRECTORY) => Ok(()),
            GraphicsNode::FontReferences => Err(crate::EISDIR),
            GraphicsNode::FontReference(id) if flags == O_RDONLY => self.font_session(true)?.retain(id),
            GraphicsNode::FontReference(_) => Err(EACCES),
            GraphicsNode::FontCatalog { os2 } if flags == O_RDONLY => {
                self.font_session(os2)?.open_reader()
            }
            GraphicsNode::FontControl { os2 } if flags == O_WRONLY => {
                self.font_session(os2)?.open_writer()
            }
            GraphicsNode::Printer if flags == O_WRONLY => {
                let port = self.parallel.as_mut().ok_or(ENOENT)?;
                if port.owner.is_some() {
                    return Err(EBUSY);
                }
                port.owner = Some(0);
                Ok(())
            }
            GraphicsNode::FontCatalog { .. } | GraphicsNode::FontControl { .. } | GraphicsNode::Printer | GraphicsNode::PrinterControl(_) => {
                Err(EACCES)
            }
            GraphicsNode::MessageControl | GraphicsNode::MessageOpen(_) => Err(EACCES),
            GraphicsNode::ClipboardInfo if flags == O_RDONLY => Ok(()),
            GraphicsNode::Clipboard(_) | GraphicsNode::ClipboardStream { .. } | GraphicsNode::ClipboardInfo
            | GraphicsNode::PmClipboard | GraphicsNode::PmClipboardStream(_) => Err(EACCES),
            GraphicsNode::ClipboardViewer if flags == O_RDONLY => Ok(()),
            GraphicsNode::ClipboardViewer | GraphicsNode::ClipboardViewerEdit(_) => Err(EACCES),
            GraphicsNode::WindowIdentity | GraphicsNode::WindowRead(_) | GraphicsNode::WindowRelease(_) => Err(EACCES),
            #[cfg(test)]
            GraphicsNode::ChildLayer | GraphicsNode::ChildLayerWriter(_) => Err(EACCES),
            GraphicsNode::TopLevelWindows | GraphicsNode::LayoutCounts if flags == O_RDONLY => Ok(()),
            GraphicsNode::SystemMenuFlags | GraphicsNode::SystemMenuItems | GraphicsNode::SystemMenuCommands
                if flags == O_RDONLY => Ok(()),
            GraphicsNode::SystemMenuOrder(_) if flags == O_RDONLY => Ok(()),
            GraphicsNode::SystemMenuOrder(_) | GraphicsNode::SystemMenuOrderWriter { .. } => Err(EACCES),
            GraphicsNode::SystemMenuFlags | GraphicsNode::SystemMenuItems | GraphicsNode::SystemMenuCommands
            | GraphicsNode::SystemMenuWriter { .. } | GraphicsNode::SystemMenuCommandWriter { .. } => Err(EACCES),
            GraphicsNode::TopLevelWindows | GraphicsNode::LayoutCounts
            | GraphicsNode::UpdateTopLevelWindows { .. } => Err(EACCES),
            GraphicsNode::DoubleClickTime | GraphicsNode::MouseSwap if matches!(flags, O_RDONLY | O_WRONLY) => Ok(()),
            GraphicsNode::DoubleClickTime | GraphicsNode::MouseSwap => Err(EACCES),
            GraphicsNode::CaretBlinkTime if flags == O_WRONLY => Ok(()),
            GraphicsNode::WindowCaret if flags == O_RDONLY => Ok(()),
            GraphicsNode::UserTimer if flags == O_RDONLY => Ok(()),
            GraphicsNode::UserTimer => Err(EACCES),
            GraphicsNode::TimerControl if flags == O_RDONLY => Ok(()),
            GraphicsNode::TimerControl | GraphicsNode::TimerUpdate { .. } => Err(EACCES),
            GraphicsNode::CaretBlinkTime | GraphicsNode::CaretBlinkWatch(..)
            | GraphicsNode::WindowCaret | GraphicsNode::UpdateCaretOwner { .. } => Err(EACCES),
            GraphicsNode::WindowFocus | GraphicsNode::WindowCapture | GraphicsNode::WindowSystemModal if flags == O_RDONLY => Ok(()),
            GraphicsNode::WindowSystemModal | GraphicsNode::SystemModalExchange { .. }
            | GraphicsNode::WindowFocus | GraphicsNode::WindowCapture | GraphicsNode::CaptureWatch(_) | GraphicsNode::InputOwnerExchange { .. } | GraphicsNode::UpdateInputOwner { .. } => Err(EACCES),
            GraphicsNode::FindWindow | GraphicsNode::FindWindowOpen(_) | GraphicsNode::FindWindowClasses(_) => Err(EACCES),
            GraphicsNode::UserEvent | GraphicsNode::EventRead { .. } | GraphicsNode::EventPost { .. } => Err(EACCES),
            GraphicsNode::PmQueue | GraphicsNode::PmQueueOwner(_) | GraphicsNode::PmQueuePost
            | GraphicsNode::PmSend | GraphicsNode::PmCall(_) => Err(EACCES),
            GraphicsNode::UserKeyboardState if flags == O_RDONLY => Ok(()),
            GraphicsNode::UserKeyboard | GraphicsNode::UserKeyboardState | GraphicsNode::UserInput | GraphicsNode::InputRead { .. } | GraphicsNode::KeyWrite(_) => Err(EACCES),
            GraphicsNode::UserPointer if flags == O_RDONLY => Ok(()),
            GraphicsNode::UserPointer | GraphicsNode::PointerWrite { .. } => Err(EACCES),
            GraphicsNode::UserSend | GraphicsNode::SentRead { .. } | GraphicsNode::SentReply { .. } | GraphicsNode::SentCall(_) => Err(EACCES),
            #[cfg(test)]
            GraphicsNode::Hgc if flags != O_WRONLY => Err(EACCES),
            #[cfg(test)]
            GraphicsNode::Hgc if self.writer.is_some() || !self.display.graphics_mode() => {
                Err(EBUSY)
            }
            #[cfg(test)]
            GraphicsNode::Hgc => {
                self.writer = Some(0);
                Ok(())
            }
        }
    }

    fn open_io(&mut self, node: Self::Node, flags: u32, process: u32) -> Result<Self::Node, u32> {
        match node {
            GraphicsNode::PmWindowDc { window, cached } if flags == O_RDWR => {
                let lease = self.windows.open_pm_window_dc(process, window, cached)?;
                return Ok(GraphicsNode::PmWindowDcOpen { window, cached, lease });
            }
            GraphicsNode::PmSend => {
                if process == 0 { return Err(EPERM); }
                if flags != O_RDWR { return Err(EACCES); }
                return self.calls.open(process, 0).map(GraphicsNode::PmCall);
            }
            GraphicsNode::PmQueue => {
                if process == 0 { return Err(EPERM); }
                return match flags {
                    O_RDWR => self.pm_queues.open(process).map(GraphicsNode::PmQueueOwner),
                    O_WRONLY => Ok(GraphicsNode::PmQueuePost),
                    _ => Err(EACCES),
                };
            }
            GraphicsNode::SysmemControl(usage) if flags == O_RDWR => {
                let scanout = usage == crate::sysmem::HGC_SCANOUT;
                if usage == crate::sysmem::GPU_SCANOUT && self.color_lease.is_some() { return Err(EBUSY); }
                if scanout && (self.scanout_active() || !self.display.graphics_mode()) {
                    return Err(EBUSY);
                }
                let id = self.standard.sysmem()?.open_control(process, usage)?;
                if usage == crate::sysmem::GPU_SCANOUT {
                    self.release_pm_color();
                    self.color_lease = Some(id);
                }
                if scanout {
                    self.scanout = Some(id);
                    self.writer_process = Some(process);
                }
                return Ok(GraphicsNode::SysmemLease { id, usage });
            }
            _ => (),
        }
        if let GraphicsNode::Standard(node) = node {
            return self.standard.open_io(node, flags, process).map(GraphicsNode::Standard);
        }
        if node == GraphicsNode::GreSession && flags == O_RDONLY && process != 0 {
            if self.gpi_fonts.is_none() || self.gre_segments.is_none() {
                return Err(ENOENT);
            }
            let entry = self.gre_registrations.iter_mut().find(|entry| entry.is_none()).ok_or(ENOSPC)?;
            let id = self.next_gre_registration;
            self.next_gre_registration = id.checked_add(1).ok_or(crate::EOVERFLOW)?;
            *entry = Some((process, id));
            return Ok(GraphicsNode::GreRegistration { process, id });
        }
        if matches!(node, GraphicsNode::GreSegmentControl | GraphicsNode::GreSegment(_)) {
            if !self.gre_registrations.iter().flatten().any(|&(pid, _)| pid == process) {
                return Err(EACCES);
            }
            return match node {
                GraphicsNode::GreSegmentControl if flags == O_RDWR => self.gre_segment_storage()?.open_control(process)
                    .map(GraphicsNode::GreSegmentAllocation),
                GraphicsNode::GreSegment(id) if matches!(flags, O_RDONLY | O_RDWR) => {
                    self.gre_segment_storage()?.open(id, process)?;
                    Ok(node)
                }
                _ => Err(EACCES),
            };
        }
        if node == GraphicsNode::UserPointer && flags == O_WRONLY {
            let registration = self.windows.first_published(process).ok_or(ENOENT)?;
            return Ok(GraphicsNode::PointerWrite { process, registration });
        }
        if node == GraphicsNode::TimerControl && matches!(flags, O_WRONLY | O_RDWR) {
            let registration = self.windows.first_published(process).ok_or(ENOENT)?;
            let reply = if flags == O_RDWR {
                let slot = self.timer_replies.iter().position(|&entry| entry == TimerReply::Free).ok_or(ENOSPC)?;
                self.timer_replies[slot] = TimerReply::Waiting;
                Some(slot as u8)
            } else {
                None
            };
            return Ok(GraphicsNode::TimerUpdate { process, registration, reply });
        }
        if node == GraphicsNode::WindowCapture && flags == O_RDONLY {
            return Ok(GraphicsNode::CaptureWatch(self.windows.capture()));
        }
        if node == GraphicsNode::CaretBlinkTime && flags == O_RDONLY {
            return Ok(GraphicsNode::CaretBlinkWatch(self.caret_blink_revision, self.windows.caret()));
        }
        if node == GraphicsNode::WindowCaret && flags == O_WRONLY {
            let registration = self.windows.first_published(process).ok_or(ENOENT)?;
            return Ok(GraphicsNode::UpdateCaretOwner { process, registration });
        }
        if node == GraphicsNode::Control && flags == O_WRONLY {
            return Ok(GraphicsNode::ControlWriter(process));
        }
        if node == GraphicsNode::Control && flags == O_RDWR {
            if self.resume != DisplayResume::Closed {
                return Err(EBUSY);
            }
            self.resume = DisplayResume::Open;
            return Ok(GraphicsNode::ControlResume);
        }
        if node == GraphicsNode::FindWindow && flags == O_RDWR {
            return self.window_find.open().map(GraphicsNode::FindWindowOpen);
        }
        if node == GraphicsNode::FindWindow && flags == O_WRONLY && process != 0 {
            return Ok(GraphicsNode::FindWindowClasses(process));
        }
        if node == GraphicsNode::MessageControl && flags == O_RDWR {
            let slot = self.messages.as_mut().ok_or(ENOENT)?.open()?;
            return Ok(GraphicsNode::MessageOpen(slot));
        }
        if node == GraphicsNode::PmClipboard && flags == O_RDWR {
            let slot = self.clipboard.as_mut().ok_or(ENOENT)?.open(process, true)?;
            return Ok(GraphicsNode::PmClipboardStream(slot));
        }
        if let GraphicsNode::Clipboard(native) = node {
            if flags != O_RDWR {
                return Err(EACCES);
            }
            let slot = self.clipboard.as_mut().ok_or(ENOENT)?.open(process, native)?;
            return Ok(GraphicsNode::ClipboardStream { slot, native });
        }
        if node == GraphicsNode::ClipboardViewer && flags == O_RDWR {
            return self.viewers.open(process, &self.windows).map(GraphicsNode::ClipboardViewerEdit);
        }
        if node == GraphicsNode::WindowIdentity {
            return match flags {
                O_RDONLY if self.session_ended => Err(EBADF),
                O_RDONLY => self.reserve_window(process).map(GraphicsNode::WindowRead),
                O_WRONLY if process != 0 => Ok(GraphicsNode::WindowRelease(process)),
                O_WRONLY => Err(EPERM),
                _ => Err(EACCES),
            };
        }
        if node == GraphicsNode::TopLevelWindows && flags == O_WRONLY {
            if process == 0 {
                return Err(EPERM);
            }
            let registration = self.windows.first_published(process).ok_or(ENOENT)?;
            return Ok(GraphicsNode::UpdateTopLevelWindows { process, registration });
        }
        if matches!(node, GraphicsNode::SystemMenuFlags | GraphicsNode::SystemMenuItems) && flags == O_WRONLY {
            let registration = self.windows.first_published(process).ok_or(ENOENT)?;
            return Ok(GraphicsNode::SystemMenuWriter { process, registration, items: node == GraphicsNode::SystemMenuItems });
        }
        if let GraphicsNode::SystemMenuOrder(child) = node {
            if matches!(flags, O_WRONLY | O_RDWR) {
                let registration = self.windows.first_published(process).ok_or(ENOENT)?;
                let reply = if flags == O_RDWR {
                    let slot = self.exchange_replies.iter().position(|&entry| entry == ExchangeReply::Free).ok_or(ENOSPC)?;
                    self.exchange_replies[slot] = ExchangeReply::Waiting;
                    Some(slot as u8)
                } else {
                    None
                };
                return Ok(GraphicsNode::SystemMenuOrderWriter { child, process, registration, reply });
            }
        }
        if node == GraphicsNode::SystemMenuCommands && flags == O_WRONLY {
            let registration = self.windows.first_published(process).ok_or(ENOENT)?;
            return Ok(GraphicsNode::SystemMenuCommandWriter { process, registration });
        }
        if matches!(node, GraphicsNode::WindowFocus | GraphicsNode::WindowCapture | GraphicsNode::WindowSystemModal) && flags == O_RDWR {
            let registration = self.windows.first_published(process).ok_or(ENOENT)?;
            let slot = self.exchange_replies.iter().position(|&entry| entry == ExchangeReply::Free).ok_or(ENOSPC)?;
            self.exchange_replies[slot] = ExchangeReply::Waiting;
            if node == GraphicsNode::WindowSystemModal {
                return Ok(GraphicsNode::SystemModalExchange { process, registration, slot: slot as u8 });
            }
            return Ok(GraphicsNode::InputOwnerExchange { process, registration, capture: node == GraphicsNode::WindowCapture, slot: slot as u8 });
        }
        if matches!(node, GraphicsNode::WindowFocus | GraphicsNode::WindowCapture) && flags == O_WRONLY {
            let registration = self.windows.first_published(process).ok_or(ENOENT)?;
            return Ok(GraphicsNode::UpdateInputOwner { process, registration, capture: node == GraphicsNode::WindowCapture });
        }
        if node == GraphicsNode::UserEvent {
            if process == 0 {
                return Err(EPERM);
            }
            return match flags {
                O_RDONLY => {
                    let lease = self.windows.first_published(process).ok_or(ENOENT)?;
                    Ok(GraphicsNode::EventRead { process, lease })
                }
                O_WRONLY => Ok(GraphicsNode::EventPost { process, registration: self.windows.first_published(process) }),
                _ => Err(EACCES),
            };
        }
        if matches!(node, GraphicsNode::UserKeyboard | GraphicsNode::UserInput) {
            return match flags {
                O_RDONLY => {
                    let registration = self.windows.process_registration(process).ok_or(ENOENT)?;
                    Ok(GraphicsNode::InputRead { process, registration, keys_only: node == GraphicsNode::UserKeyboard })
                }
                O_WRONLY if node == GraphicsNode::UserInput => Err(EACCES),
                O_WRONLY if process != 0 && self.writer_process == Some(process) => {
                    Ok(GraphicsNode::KeyWrite(process))
                }
                O_WRONLY => Err(EPERM),
                _ => Err(EACCES),
            };
        }
        #[cfg(test)]
        if node == GraphicsNode::ChildLayer {
            if flags != O_WRONLY {
                return Err(EACCES);
            }
            if !self.display.graphics_mode() || self.writer.is_none() {
                return Err(EBADF);
            }
            return self.child_layers.as_mut().ok_or(ENOENT)?.open(process).map(GraphicsNode::ChildLayerWriter);
        }
        if node == GraphicsNode::UserSend {
            if process == 0 {
                return Err(EPERM);
            }
            let registration = self.windows.first_published(process).ok_or(ENOENT)?;
            return match flags {
                O_RDONLY => Ok(GraphicsNode::SentRead { process, registration }),
                O_WRONLY => Ok(GraphicsNode::SentReply { process, registration }),
                O_RDWR => self.calls.open(process, registration).map(GraphicsNode::SentCall),
                _ => Err(EACCES),
            };
        }
        if node == GraphicsNode::PrinterControl(None) {
            if flags != O_WRONLY {
                return Err(EACCES);
            }
            if self.parallel.as_ref().and_then(|port| port.owner) != Some(process) {
                return Err(EPERM);
            }
            return Ok(GraphicsNode::PrinterControl(Some(process)));
        }
        self.open(node, flags)?;
        #[cfg(test)]
        if node == GraphicsNode::Hgc {
            self.writer_process = Some(process);
        }
        if node == GraphicsNode::Printer {
            self.parallel.as_mut().unwrap().owner = Some(process);
        }
        Ok(node)
    }

    fn shared_extent(&mut self, node: Self::Node, acquire: bool, writable: bool) -> Result<crate::SharedExtent, u32> {
        if let GraphicsNode::Standard(node) = node {
            return self.standard.shared_extent(node, acquire, writable);
        }
        let GraphicsNode::GreSegment(id) = node else { return Err(crate::ENOTSUP); };
        self.gre_segment_storage()?.extent(id)
    }

    fn write_extent(&mut self, node: Self::Node, _: core::ops::Range<u32>) -> Result<(), u32> {
        self.sync(node, true)
    }

    fn sync(&mut self, node: Self::Node, data_only: bool) -> Result<(), u32> {
        if let GraphicsNode::Standard(node) = node {
            return self.standard.sync(node, data_only);
        }
        let GraphicsNode::GreSegment(id) = node else { return Err(crate::ENOSYS); };
        self.gre_segment_storage()?.size(id).map(|_| ()).ok_or(ENOENT)
    }

    fn read(&mut self, node: Self::Node, offset: u64, output: &mut [u8]) -> Result<usize, u32> {
        match node {
            GraphicsNode::PmWindowDcOpen { window, cached, lease } => self.read_pm_window_dc(window, cached, lease, output),
            GraphicsNode::PmQueueOwner(handle)
                if self.pm_queues.dispatches_sent(handle) && self.calls.pm_call_pending(handle) => {
                let record = output.get_mut(..pm_queue::SEND_BYTES).ok_or(EINVAL)?;
                let (token, message) = self.calls.receive_pm(handle)?;
                record.copy_from_slice(&message.to_bytes());
                record[..4].copy_from_slice(&token.to_le_bytes());
                Ok(record.len())
            }
            GraphicsNode::PmCall(slot) => {
                if let Some((process, queue, request)) = self.calls.pending_pm_lock(slot) {
                    use crate::session_calls::PmLockRequest::*;
                    if output.len() < pm_queue::SEND_RESULT_BYTES { return Err(EINVAL); }
                    let result = match request {
                        Update(window) => self.windows.lock_pm_update(process, queue, window, [HGC_WIDTH as i32, HGC_HEIGHT as i32]),
                        VisibleRegions(lock) => self.windows.lock_pm_visibility(process, queue, lock),
                        WaitForVisibleRegions => self.windows.pm_visibility_change(queue),
                    };
                    if result == Err(EAGAIN) { return Err(EAGAIN); }
                    self.calls.finish_pm_lock(slot, result);
                }
                if let Some(transfer) = self.pm_call_transfers[usize::from(slot)].as_mut() {
                    if let Some((offset, length)) = transfer.chunk_reply {
                        let output = output.get_mut(..length).ok_or(EINVAL)?;
                        transfer.ram.read(offset, output);
                        transfer.chunk_reply = None;
                        return Ok(length);
                    }
                }
                if self.pm_desktop_notifications[usize::from(slot)].is_some() && self.calls.result_size(slot) != 0 {
                    self.next_pm_desktop_notification(slot)?;
                }
                let CallResult::Returned(errno, result) = self.calls.result(slot)? else { return Err(EINVAL); };
                let payload = self.calls.reply_payload(slot);
                let record = output.get_mut(..pm_queue::SEND_RESULT_BYTES + payload.len()).ok_or(EINVAL)?;
                record[..4].copy_from_slice(&errno.to_le_bytes());
                record[4..8].copy_from_slice(&result.to_le_bytes());
                record[8..].copy_from_slice(payload);
                Ok(record.len())
            }
            GraphicsNode::PmQueueOwner(handle) => {
                if let Some(request) = self.pm_queues.take_window_reply(handle, output.len())? {
                    return match request {
                        pm_queue::WindowReply::SyncPaintScope =>
                            self.pm_queues.read_paint_scope(handle, output),
                        pm_queue::WindowReply::DamageRegionPage(first) =>
                            self.pm_queues.read_damage_region(handle, first, output),
                        pm_queue::WindowReply::PaintDamage(window) => {
                            if let Some([x, y]) = self.windows.pm_locked_paint_origin(window) {
                                let reply = output.get_mut(..12).ok_or(EINVAL)?;
                                for (field, value) in reply.as_chunks_mut::<4>().0.iter_mut()
                                    .zip([pm_queue::PAINT_LOCKED.to_le_bytes(), x.to_le_bytes(), y.to_le_bytes()])
                                {
                                    *field = value;
                                }
                                self.windows.validate_pm(window, false)?;
                                return Ok(reply.len());
                            }
                            let rectangles = self.windows.pm_damage_rectangles(window)?;
                            let size = 4 + rectangles.len() * pm_queue::PAINT_RECTANGLE_BYTES;
                            let bytes = output.get_mut(..size).ok_or(EINVAL)?;
                            bytes[..4].copy_from_slice(&(rectangles.len() as u32).to_le_bytes());
                            for (record, rect) in bytes[4..].chunks_exact_mut(pm_queue::PAINT_RECTANGLE_BYTES).zip(rectangles) {
                                for (field, &coord) in record.as_chunks_mut::<2>().0.iter_mut().zip(rect) {
                                    *field = u16::try_from(coord).map_err(|_| EINVAL)?.to_le_bytes();
                                }
                            }
                            self.windows.validate_pm(window, false)?;
                            Ok(size)
                        }
                        pm_queue::WindowReply::CursorInfo(info) => {
                            output[..info.len()].copy_from_slice(&info);
                            Ok(info.len())
                        }
                        pm_queue::WindowReply::FrameRectangle(rect) => {
                            output[..rect.len()].copy_from_slice(&rect);
                            Ok(rect.len())
                        }
                        pm_queue::WindowReply::WindowPositions(data) => {
                            output[..data.len()].copy_from_slice(&data);
                            Ok(data.len())
                        }
                        pm_queue::WindowReply::DestroyScope(root) | pm_queue::WindowReply::UpdateScope(root) => {
                            let windows = if matches!(request, pm_queue::WindowReply::DestroyScope(pm_queue::WHOLE_QUEUE_SCOPE)) {
                                self.windows.pm_queue_scope(handle)
                            } else {
                                let mut children = self.windows.pm_window_snapshot(root, true)?;
                                if root != 1 {
                                    children.rotate_right(1);
                                    children[0] = root;
                                }
                                children
                            };
                            let count = windows.iter().take_while(|&&hwnd| hwnd != 0).count();
                            let reply = &mut output[..pm_queue::WINDOW_SCOPE_BYTES];
                            reply.fill(0);
                            reply[..4].copy_from_slice(&(count as u32).to_le_bytes());
                            for (field, hwnd) in reply[4..].as_chunks_mut::<4>().0.iter_mut().zip(windows) {
                                *field = hwnd.to_le_bytes();
                            }
                            Ok(reply.len())
                        }
                        pm_queue::WindowReply::WindowTextChunk { token, offset, length } => {
                            self.read_pm_window_text(handle, token, offset, length, output)
                        }
                        pm_queue::WindowReply::ClassName(window) => {
                            let name = self.windows.pm_class_name(window).ok_or(ENOENT)?;
                            let reply = &mut output[..pm_queue::CLASS_NAME_BYTES];
                            reply.fill(0);
                            reply[..name.len()].copy_from_slice(name);
                            Ok(reply.len())
                        }
                        pm_queue::WindowReply::ChildIds { parent, first, last } => {
                            let reply = &mut output[..pm_queue::CHILD_IDS_BYTES];
                            reply.fill(0);
                            let (header, records) = reply.split_at_mut(4);
                            let mut count = 0u32;
                            let children = self.windows.pm_ordered_children(parent)
                                .filter(|&(_, id)| (first..=last).contains(&id));
                            for ((window, id), record) in children.zip(records.chunks_exact_mut(8)) {
                                record[..4].copy_from_slice(&u32::from(id).to_le_bytes());
                                record[4..].copy_from_slice(&window.to_le_bytes());
                                count += 1;
                            }
                            header.copy_from_slice(&count.to_le_bytes());
                            Ok(reply.len())
                        }
                    };
                }
                if let Some(window) = self.pm_queues.pending_destroy(handle) {
                    let reply = output.get_mut(..4).ok_or(EINVAL)?;
                    if self.windows.pm_subtree_locked(window) { return Err(EAGAIN); }
                    self.windows.pm_visibility_change(handle)?;
                    self.destroy_pm_window(window)?;
                    self.pm_queues.clear_destroy(handle, window)?;
                    reply.copy_from_slice(&window.to_le_bytes());
                    return Ok(reply.len());
                }
                let now = self.pm_queue_time(handle)?;
                let [x, y] = self.routed_pointer;
                let point = [x, self.pointer_clip.bottom - 1 - y];
                let result = self.pm_queues.read(handle, output, now, point, |parent, hwnd| {
                    self.windows.pm_in_subtree(parent, hwnd)
                });
                if result != Err(EAGAIN) { return result; }
                let Some(window) = self.pm_paint(handle) else { return result; };
                let record = output.get_mut(..pm_queue::MESSAGE_BYTES).ok_or(EINVAL)?.try_into().map_err(|_| EINVAL)?;
                pm_queue::Message {
                    window, id: u32::from(pm_queue::WM_PAINT), first: 0, second: 0,
                    time: ((self.message_clock)()? / 1_000) as u32, x: point[0], y: point[1],
                }.write(record);
                Ok(pm_queue::MESSAGE_BYTES)
            }
            GraphicsNode::VirtioInput => self.input_events.ok_or(ENOENT)?(output),
            GraphicsNode::SysmemLease { id, .. } => self.standard.sysmem()?.info(id, offset, output),
            GraphicsNode::GreSegmentAllocation(id) => self.gre_segment_storage()?.read_control(id, offset, output),
            GraphicsNode::SystemMenuTree(id) => {
                let tree = self.system_menu_order.payload(id).ok_or(ENOENT)?;
                let start = usize::try_from(offset).unwrap_or(usize::MAX).min(tree.len());
                let count = output.len().min(tree.len() - start);
                tree.read(start, &mut output[..count]);
                Ok(count)
            }
            GraphicsNode::GreSegment(id) => self.gre_segment_storage()?.read(id, offset, output),
            GraphicsNode::GreRegistration { process, id } => {
                if !self.gre_registrations.contains(&Some((process, id))) {
                    return Err(ENOENT);
                }
                let bytes = process.to_le_bytes();
                let start = offset.min(bytes.len() as u64) as usize;
                let count = output.len().min(bytes.len() - start);
                output[..count].copy_from_slice(&bytes[start..start + count]);
                Ok(count)
            }
            GraphicsNode::ControlResume => {
                let Some(byte) = output.first_mut().filter(|_| offset == 1) else {
                    return Ok(0);
                };
                *byte = match self.resume {
                    DisplayResume::Pending => {
                        self.write(GraphicsNode::Control, 0, &[HgcControl::Graphics as u8])?;
                        let flags = self.physical_keyboard.bios_flags();
                        self.resume = DisplayResume::Complete(flags);
                        flags
                    }
                    DisplayResume::Complete(flags) => flags,
                    _ => return Err(EINVAL),
                };
                Ok(1)
            }
            GraphicsNode::UserKeyboardState => match (offset, output.first_mut()) {
                (0, Some(byte)) => {
                    *byte = self.physical_keyboard.bios_flags();
                    if let Some(scans) = output.get_mut(1..3) {
                        scans.copy_from_slice(&self.modifier_scans);
                        Ok(3)
                    } else {
                        Ok(1)
                    }
                }
                _ => Ok(0),
            },
            GraphicsNode::UserPointer if offset == 0 => {
                let include_presence = output.len() >= 17;
                let len = if output.len() >= 16 { 16 } else { 8 };
                let record = output.get_mut(..len).ok_or(EINVAL)?;
                for (field, value) in record.chunks_exact_mut(4).zip(
                    self.pointer.into_iter().chain(self.routed_pointer),
                ) {
                    field.copy_from_slice(&value.to_le_bytes());
                }
                if include_presence {
                    output[16] = u8::from(self.display.mouse_present());
                    return Ok(17);
                }
                Ok(len)
            }
            GraphicsNode::UserPointer => Ok(0),
            GraphicsNode::FontReference(_) => Ok(0),
            GraphicsNode::FontCatalog { os2 } => {
                Ok(self.font_session(os2)?.read(offset, output))
            }
            GraphicsNode::Standard(node) => self.standard.read(node, offset, output),
            GraphicsNode::MessageOpen(slot) => {
                self.messages.as_ref().ok_or(ENOENT)?.read(slot, offset, output, &self.windows)
            }
            GraphicsNode::ClipboardStream { slot, .. } | GraphicsNode::PmClipboardStream(slot) =>
                self.clipboard.as_mut().ok_or(ENOENT)?.read(slot, offset, output),
            GraphicsNode::ClipboardInfo => self.clipboard.as_ref().ok_or(ENOENT)?.read_info(offset, output),
            GraphicsNode::ClipboardViewer => self.viewers.read_head(offset, output),
            GraphicsNode::ClipboardViewerEdit(index) => self.viewers.read(index, offset, output),
            GraphicsNode::WindowRead(id) if offset == 0 => {
                let result = output.get_mut(..4).ok_or(EINVAL)?;
                let origin = if self.session_timer_origin.is_none() {
                    self.timer_clock.map(|clock| clock()).transpose()?
                } else {
                    self.session_timer_origin
                };
                self.windows.publish(id)?;
                self.session_timer_origin = origin;
                result.copy_from_slice(&id.to_le_bytes());
                Ok(4)
            }
            GraphicsNode::WindowRead(_) => Ok(0),
            GraphicsNode::TopLevelWindows if offset == 0 => self.read_top_level(output),
            GraphicsNode::TopLevelWindows => Ok(0),
            GraphicsNode::LayoutCounts if offset == 0 => self.read_layout_counts(output),
            GraphicsNode::LayoutCounts => Ok(0),
            GraphicsNode::SystemMenuOrder(child) if offset == 0 => {
                let mut len = 0;
                for entry in self.system_menu_order.entries[usize::from(child)].iter().flatten() {
                    let slot = entry.id as usize;
                    let next = len + SYSTEM_MENU_ORDER_RECORD_BYTES;
                    let record = output.get_mut(len..next).ok_or(EINVAL)?;
                    record.fill(0);
                    record[..4].copy_from_slice(&entry.id.to_le_bytes());
                    let (flags, kind, label) = if let Some(item) = &entry.item {
                        (item.flags, Some(item.kind), Some(&item.label[..usize::from(item.label_len)]))
                    } else {
                        let kind = self.system_menu_commands[slot].map(|(tag, id)| {
                            let [a, b, c, d] = id.to_le_bytes();
                            [tag, a, b, c, d]
                        });
                        let label = self.system_menu_labels[slot].as_ref()
                            .map(|(label, len)| &label[..usize::from(*len)]);
                        (self.system_menu_flags[slot], kind, label)
                    };
                    record[4..8].copy_from_slice(&flags.to_le_bytes());
                    if let Some(label) = label {
                        record[8] = label.len() as u8;
                        record[9..9 + label.len()].copy_from_slice(label);
                    } else {
                        record[8] = u8::MAX;
                    }
                    if let Some(kind) = kind {
                        record[105..].copy_from_slice(&kind);
                    }
                    len = next;
                }
                Ok(len)
            }
            GraphicsNode::SystemMenuOrder(_) => Ok(0),
            GraphicsNode::SystemMenuFlags if offset == 0 => {
                let size = SYSTEM_MENU_FLAG_COUNT * 4;
                let output = output.get_mut(..size).ok_or(EINVAL)?;
                for (field, flags) in output.chunks_exact_mut(4).zip(self.system_menu_flags) {
                    field.copy_from_slice(&flags.to_le_bytes());
                }
                Ok(size)
            }
            GraphicsNode::SystemMenuFlags => Ok(0),
            GraphicsNode::SystemMenuItems | GraphicsNode::SystemMenuCommands if offset == 0 => {
                const ITEM_BYTES: usize = 5 + SYSTEM_MENU_LABEL_BYTES;
                let record_bytes = ITEM_BYTES + 5 * usize::from(node == GraphicsNode::SystemMenuCommands);
                let size = record_bytes * SYSTEM_MENU_FLAG_COUNT;
                let output = output.get_mut(..size).ok_or(EINVAL)?;
                for (slot, record) in output.chunks_exact_mut(record_bytes).enumerate() {
                    record[..4].copy_from_slice(&self.system_menu_flags[slot].to_le_bytes());
                    record[4..].fill(0);
                    if self.removed_system_items[slot] {
                        record[4] = 0xfe;
                    } else if let Some((label, len)) = self.system_menu_labels[slot] {
                        record[4] = len;
                        record[5..5 + usize::from(len)].copy_from_slice(&label[..usize::from(len)]);
                    } else {
                        record[4] = u8::MAX;
                    }
                    if node == GraphicsNode::SystemMenuCommands {
                        if let Some((tag, id)) = self.system_menu_commands[slot] {
                            record[ITEM_BYTES] = tag;
                            record[ITEM_BYTES + 1..].copy_from_slice(&id.to_le_bytes());
                        }
                    }
                }
                Ok(size)
            }
            GraphicsNode::SystemMenuItems | GraphicsNode::SystemMenuCommands => Ok(0),
            GraphicsNode::MouseSwap if offset == 0 => {
                output.get_mut(..4).ok_or(EINVAL)?.copy_from_slice(&self.mouse_button_swap.to_le_bytes());
                Ok(4)
            }
            GraphicsNode::MouseSwap => Ok(0),
            GraphicsNode::DoubleClickTime if offset == 0 => {
                output.get_mut(..4).ok_or(EINVAL)?.copy_from_slice(&self.double_click_time.to_le_bytes());
                Ok(4)
            }
            GraphicsNode::DoubleClickTime => Ok(0),
            GraphicsNode::CaretBlinkWatch(..) if offset == 0 => {
                let record = output.get_mut(..USER_CARET_BLINK_BYTES).ok_or(EINVAL)?;
                record[..4].copy_from_slice(&self.caret_blink_revision.to_le_bytes());
                record[4..8].copy_from_slice(&self.caret_blink_time.to_le_bytes());
                record[8..12].copy_from_slice(&self.caret_blink_changed_at.to_le_bytes());
                let (process, window) = self.windows.caret().unwrap_or_default();
                record[12..16].copy_from_slice(&process.to_le_bytes());
                record[16..].copy_from_slice(&window.to_le_bytes());
                Ok(record.len())
            }
            GraphicsNode::CaretBlinkWatch(..) => Ok(0),
            GraphicsNode::WindowCaret if offset == 0 => {
                let record = output.get_mut(..8).ok_or(EINVAL)?;
                let [x, y] = self.windows.caret_position();
                record[..4].copy_from_slice(&x.to_le_bytes());
                record[4..].copy_from_slice(&y.to_le_bytes());
                Ok(record.len())
            }
            GraphicsNode::WindowCaret => Ok(0),
            GraphicsNode::UserTimer if offset == 0 => {
                let record = output.get_mut(..USER_TIMER_CLOCK_BYTES).ok_or(EINVAL)?;
                let origin = self.session_timer_origin.ok_or(ENOENT)?;
                let now = self.timer_clock.ok_or(ENOENT)?()?;
                record[..8].copy_from_slice(&origin.to_le_bytes());
                record[8..].copy_from_slice(&now.to_le_bytes());
                Ok(record.len())
            }
            GraphicsNode::UserTimer => Ok(0),
            GraphicsNode::TimerControl if offset == 0 => {
                output.get_mut(..4).ok_or(EINVAL)?.copy_from_slice(&self.timers.occupied().to_le_bytes());
                Ok(4)
            }
            GraphicsNode::TimerControl => Ok(0),
            GraphicsNode::TimerUpdate { process, registration, reply: Some(slot) } => {
                self.check_registration(process, registration)?;
                let TimerReply::Ready(boundary) = self.timer_replies[slot as usize] else { return Err(EAGAIN) };
                let bytes = boundary.to_le_bytes();
                let start = offset.checked_sub(USER_TIMER_UPDATE_BYTES as u64).ok_or(EINVAL)?;
                let remaining = &bytes[start.min(bytes.len() as u64) as usize..];
                let size = remaining.len().min(output.len());
                output[..size].copy_from_slice(&remaining[..size]);
                Ok(size)
            }
            GraphicsNode::WindowFocus | GraphicsNode::WindowCapture | GraphicsNode::CaptureWatch(_) | GraphicsNode::WindowSystemModal if offset == 0 => {
                let result = output.get_mut(..8).ok_or(EINVAL)?;
                let owner = match node {
                    GraphicsNode::WindowCapture | GraphicsNode::CaptureWatch(_) => self.windows.capture(),
                    GraphicsNode::WindowSystemModal => self.windows.system_modal(),
                    _ => self.windows.focus(),
                };
                let (process, id) = owner.unwrap_or_default();
                result[..4].copy_from_slice(&process.to_le_bytes());
                result[4..].copy_from_slice(&id.to_le_bytes());
                Ok(result.len())
            }
            GraphicsNode::WindowFocus | GraphicsNode::WindowCapture | GraphicsNode::CaptureWatch(_) | GraphicsNode::WindowSystemModal => Ok(0),
            GraphicsNode::InputOwnerExchange { process, registration, slot, .. }
            | GraphicsNode::SystemModalExchange { process, registration, slot }
            | GraphicsNode::SystemMenuOrderWriter { process, registration, reply: Some(slot), .. } => {
                self.check_registration(process, registration)?;
                let ExchangeReply::Ready { values: (first, second), request_bytes } = self.exchange_replies[slot as usize] else {
                    return Err(EAGAIN);
                };
                let mut reply = [0; 8];
                reply[..4].copy_from_slice(&first.to_le_bytes());
                reply[4..].copy_from_slice(&second.to_le_bytes());
                let start = offset.checked_sub(u64::from(request_bytes)).ok_or(EINVAL)?;
                let remaining = &reply[start.min(reply.len() as u64) as usize..];
                let len = remaining.len().min(output.len());
                output[..len].copy_from_slice(&remaining[..len]);
                Ok(len)
            }
            GraphicsNode::FindWindowOpen(slot) => self.window_find.read(slot, offset, output, &self.windows),
            GraphicsNode::EventRead { process, lease } => {
                self.check_registration(process, lease)?;
                // Keep the minimum read size independent of queue contents.
                output.get(..crate::ninep::POSTED_USER_MESSAGE_BYTES).ok_or(EINVAL)?;
                self.events.read(process, output)
            }
            GraphicsNode::InputRead { process, registration, keys_only } => {
                self.check_input_registration(process, registration)?;
                let result = output.get_mut(..SESSION_KEY_BYTES).ok_or(EINVAL)?;
                let input = self.input.take_for_delivery(process, keys_only, |pointer| {
                    pointer.capture = self.windows.capture()
                        .filter(|&(owner, _)| owner == process)
                        .map_or(0, |(_, id)| id);
                    if pointer.capture != 0 {
                        pointer.target = 0;
                        pointer.target_subtree = false;
                    }
                    self.windows.pointer_slot(process, pointer.target)
                })?;
                result.copy_from_slice(&input.to_bytes());
                Ok(result.len())
            }
            GraphicsNode::SentRead { process, registration } => {
                self.check_registration(process, registration)?;
                if output.len() < USER_CALL_BYTES {
                    return Err(EINVAL);
                }
                if let Some(message) = self.windows.take_dialog_recovery(process)
                    .or_else(|| self.windows.take_orphan_notice(process))
                    .or_else(|| self.windows.take_popup_owner_visibility(process))
                {
                    output[..4].fill(0);
                    output[4..USER_CALL_BYTES].copy_from_slice(&message.to_bytes());
                    return Ok(USER_CALL_BYTES);
                }
                if let Some((message, bounds)) = self.windows.take_parent_client_notice(
                    process, output.len() >= USER_CALL_BYTES + USER_WINDOW_RECT_BYTES,
                )? {
                    output[..4].fill(0);
                    output[4..USER_CALL_BYTES].copy_from_slice(&message.to_bytes());
                    for (field, value) in output[USER_CALL_BYTES..][..USER_WINDOW_RECT_BYTES]
                        .chunks_exact_mut(4).zip(bounds)
                    {
                        field.copy_from_slice(&value.to_le_bytes());
                    }
                    return Ok(USER_CALL_BYTES + USER_WINDOW_RECT_BYTES);
                }
                let (token, message, text) = self.calls.receive(process, output.len())?;
                output[..4].copy_from_slice(&token.to_le_bytes());
                let start = 4 + message.write(&mut output[4..]);
                let end = start + text.len();
                output[start..end].copy_from_slice(text);
                Ok(end)
            }
            GraphicsNode::SentCall(slot) => {
                let (process, registration) = self.calls.sender(slot)?;
                self.check_registration(process, registration)?;
                if offset != USER_CLIPBOARD_SIZE_BYTES as u64 {
                    if let Some(paint) = self.calls.clipboard_paint_result(slot) {
                        let header_end = (USER_CLIPBOARD_SIZE_BYTES + USER_CLIPBOARD_PAINT_RESULT_BYTES) as u64;
                        let start = usize::try_from(offset.checked_sub(header_end).ok_or(EINVAL)?)
                            .map_err(|_| EINVAL)?;
                        let remain = paint.get(start..).unwrap_or_default();
                        let count = output.len().min(remain.len());
                        output[..count].copy_from_slice(&remain[..count]);
                        return Ok(count);
                    }
                }
                let record = output.get_mut(..self.calls.result_size(slot)).ok_or(EINVAL)?;
                match self.calls.result(slot)? {
                    CallResult::Returned(errno, result) => {
                        let (header, extra) = record.split_at_mut(USER_RESULT_BYTES);
                        header[..4].copy_from_slice(&errno.to_le_bytes());
                        header[4..].copy_from_slice(&result.to_le_bytes());
                        if let Some(paint) = self.calls.clipboard_paint_result(slot) {
                            extra.copy_from_slice(&(paint.len() as u32).to_le_bytes());
                        } else {
                            extra.copy_from_slice(self.calls.reply_payload(slot));
                            if errno == 0 && extra.len() == 12 && offset == USER_MESSAGE_BYTES as u64 {
                                if let Some((caller, token, target)) = self.calls.dialog_suspend(slot) {
                                    self.windows.resolve_dialog_suspend(caller, token, target, true);
                                }
                            }
                        }
                    }
                    CallResult::Local(message) => return Ok(message.write(record)),
                }
                Ok(record.len())
            }
            _ => Err(EBADF),
        }
    }

    fn write(&mut self, node: Self::Node, offset: u64, bytes: &[u8]) -> Result<usize, u32> {
        match node {
            GraphicsNode::PmWindowDcOpen { window, cached, lease } => return self.write_pm_window_dc(window, cached, lease, bytes),
            GraphicsNode::PmQueueOwner(handle) => return self.pm_queue_request(handle, bytes),
            GraphicsNode::PmCall(slot) => {
                if self.pm_call_transfers[usize::from(slot)].as_ref().is_some_and(|transfer| transfer.kind == PmTransferKind::SetText && transfer.received < transfer.length) {
                    return self.upload_pm_window_text(slot, bytes);
                }
                if bytes.len() == pm_queue::pointer::SET_POINTER_BYTES
                    && bytes[4..8] == pm_queue::pointer::SET_ENGINE_POINTER.to_le_bytes()
                {
                    if offset != 0 || bytes[8..12] != 1u32.to_le_bytes() { return Err(EINVAL); }
                    let payload = bytes[12..].try_into().unwrap();
                    let shape = match u32::from_le_bytes(bytes[..4].try_into().unwrap()) {
                        0 if bytes[12..].iter().all(|&byte| byte == 0) => None,
                        1 => Some(pm_queue::pointer::PointerShape::decode(payload).ok_or(EINVAL)?),
                        _ => return Err(EINVAL),
                    };
                    self.calls.notify(slot, None, 1)?;
                    self.pm_pointer.set_device_shape(shape);
                    self.pm_pointer_level = Some(self.pointer_level());
                    return Ok(bytes.len());
                }
                if bytes.len() == pm_queue::pointer::SET_POINTER_BYTES
                    && bytes[4..8] == pm_queue::SET_POINTER.to_le_bytes()
                {
                    if offset != 0 || bytes[8..12] != 1u32.to_le_bytes() { return Err(EINVAL); }
                    let handle = u32::from_le_bytes(bytes[..4].try_into().unwrap());
                    let shape = pm_queue::pointer::PointerShape::decode(bytes[12..].try_into().unwrap()).ok_or(EINVAL)?;
                    self.set_pm_pointer(slot, handle, Some(shape))?;
                    return Ok(bytes.len());
                }
                if let Ok(request) = <&[u8; pm_queue::FRAME_RECT_REQUEST_BYTES]>::try_from(bytes) {
                    let (header, rect) = request.split_first_chunk::<16>().unwrap();
                    let [source, operation, window, client] = header.as_chunks::<4>().0 else { unreachable!() };
                    if u32::from_le_bytes(*operation) == pm_queue::CALC_FRAME_RECT {
                        if offset != 0 { return Err(EINVAL); }
                        let (source, window, client) = (u32::from_le_bytes(*source), u32::from_le_bytes(*window),
                            u32::from_le_bytes(*client));
                        let (process, target) = self.resolve_pm_target(slot, source, window)?;
                        self.calls.initiate_pm_rect(slot, source, target, SessionMessage {
                            process, window, id: pm_queue::PM_CALC_FRAME_RECT, wparam: client, lparam: 0,
                        }, rect.try_into().unwrap())?;
                        return Ok(bytes.len());
                    }
                }
                if let Ok(request) = <&[u8; pm_queue::WINDOW_POS_REQUEST_BYTES]>::try_from(bytes) {
                    let (header, data) = request.split_first_chunk::<20>().unwrap();
                    let [source, operation, window, message, root] = header.as_chunks::<4>().0 else { unreachable!() };
                    if u32::from_le_bytes(*operation) == pm_queue::SEND_WINDOW_POSITIONS {
                        let [source, window, message, root] = [*source, *window, *message, *root].map(u32::from_le_bytes);
                        if offset != 0 { return Err(EINVAL); }
                        let (process, target) = self.resolve_pm_target(slot, source, window)?;
                        let caller = self.calls.sender(slot)?.0;
                        let owned = root != 0 && self.windows.pm_queue(root) == Some(source)
                            && self.windows.pm_owned_by(window, root);
                        let allowed = match message {
                            8 | 9 => owned || root == 0 && caller == process,
                            0x52 => owned,
                            0x51 | pm_queue::APPLY_WINDOW_POSITION | pm_queue::PREPARE_WINDOW_POSITION
                                | pm_queue::COLLECT_WINDOW_POSITIONS | pm_queue::PAINT_PLACED_WINDOW
                                | pm_queue::SYNC_COMMITTED_POSITION => root == 0 || owned,
                            _ => false,
                        };
                        if source == 0 || !allowed { return Err(EPERM); }
                        self.calls.initiate_pm_payload(slot, source, target, SessionMessage {
                            process, window, id: pm_queue::PM_WINDOW_POSITIONS, wparam: message, lparam: 0,
                        }, data)?;
                        return Ok(bytes.len());
                    }
                }
                if let Ok(request) = <&[u8; pm_queue::TEXT_REQUEST_BYTES]>::try_from(bytes) {
                    let [source, operation, window, length] = request.as_chunks::<4>().0 else { unreachable!() };
                    match u32::from_le_bytes(*operation) {
                        pm_queue::SET_WINDOW_TEXT | pm_queue::QUERY_WINDOW_TEXT if offset == 0 => {
                            let (source, window, length) = (u32::from_le_bytes(*source), u32::from_le_bytes(*window),
                                u32::from_le_bytes(*length));
                            if operation == &pm_queue::SET_WINDOW_TEXT.to_le_bytes() {
                                self.set_pm_window_text(slot, source, window, length)?;
                            } else {
                                self.query_pm_window_text(slot, source, window, length, 0)?;
                            }
                            return Ok(request.len());
                        }
                        pm_queue::SUBSTITUTE_WINDOW_TEXT if offset == 0 => {
                            let fields = u32::from_le_bytes(*length);
                            let digit = fields >> 16;
                            if digit > 9 || fields & 0xffff == 0 { return Err(EINVAL); }
                            self.query_pm_window_text(slot, u32::from_le_bytes(*source), u32::from_le_bytes(*window),
                                fields & 0xffff, digit as i32 + 1)?;
                            return Ok(request.len());
                        }
                        pm_queue::TAKE_WINDOW_TEXT_CHUNK | pm_queue::TAKE_SAVED_POSITIONS if *source == [0; 4] => {
                            // POSIX advances the descriptor after reading the result and each chunk.
                            let kind = if u32::from_le_bytes(*operation) == pm_queue::TAKE_SAVED_POSITIONS {
                                PmTransferKind::SavedPositions
                            } else {
                                PmTransferKind::QueryText
                            };
                            self.prepare_pm_transfer_chunk(slot, kind, u32::from_le_bytes(*window) as usize,
                                u32::from_le_bytes(*length) as usize)?;
                            return Ok(request.len());
                        }
                        _ => (),
                    }
                }
                if let Ok(request) = <&[u8; pm_queue::BROADCAST_BYTES]>::try_from(bytes) {
                    if request[4..8] == pm_queue::BROADCAST.to_le_bytes() {
                        if offset != 0 { return Err(EINVAL); }
                        self.broadcast_pm(slot, request)?;
                        return Ok(request.len());
                    }
                }
                if let Ok(request) = <&[u8; pm_queue::SET_SYS_COLORS_BYTES]>::try_from(bytes) {
                    let (header, data) = request.split_at(12);
                    let [source, verb, desktop] = *header.as_chunks::<4>().0 else { unreachable!() };
                    if offset != 0 || u32::from_le_bytes(verb) != pm_queue::SET_SYS_COLORS
                        || u32::from_le_bytes(desktop) != 1
                    {
                        return Err(EINVAL);
                    }
                    self.set_pm_system_colors(slot, u32::from_le_bytes(source), data.try_into().unwrap())?;
                    return Ok(request.len());
                }
                if let Ok(request) = <&[u8; 16]>::try_from(bytes) {
                    let [index, verb, desktop, value] = request.as_chunks::<4>().0 else { unreachable!() };
                    if offset != 0 || u32::from_le_bytes(*verb) != pm_queue::SET_SYS_VALUE
                        || u32::from_le_bytes(*desktop) != 1
                    {
                        return Err(EINVAL);
                    }
                    let index = i16::try_from(i32::from_le_bytes(*index)).map_err(|_| EINVAL)?;
                    self.calls.notify(slot, None, 0)?;
                    let changed = self.pm_set_sys_value(index, i32::from_le_bytes(*value))?;
                    self.calls.replace_local_result(slot, i32::from(changed))?;
                    return Ok(request.len());
                }
                if let Ok(request) = <&[u8; CLIPBOARD_RENDER_BYTES]>::try_from(bytes) {
                    if offset != 0 || request[8] != CLIPBOARD_RENDER_REQUEST { return Err(EINVAL); }
                    let (process, _) = self.calls.sender(slot)?;
                    let lease = u32::from_le_bytes(request[..4].try_into().unwrap());
                    let format = u16::try_from(u32::from_le_bytes(request[4..8].try_into().unwrap())).map_err(|_| EINVAL)?;
                    let thread = self.clipboard.as_ref().ok_or(ENOENT)?.pm_thread(process, lease)?;
                    let source = self.pm_queues.bound_handle(process, thread).unwrap_or_default();
                    self.render_clipboard(slot, process, lease, pm_storage_format(format), Some(source))?;
                    return Ok(request.len());
                }
                if let Ok(request) = <[u8; CLIPBOARD_EMPTY_BYTES]>::try_from(bytes) {
                    let (process, _) = self.calls.sender(slot)?;
                    let lease = u32::from_le_bytes(request[..4].try_into().unwrap());
                    let thread = self.clipboard.as_ref().ok_or(ENOENT)?.pm_thread(process, lease)?;
                    let source = self.pm_queues.bound_handle(process, thread).unwrap_or_default();
                    if request[4] == pm_queue::CLIPBOARD_CLOSE_ARM && offset == 0 {
                        self.calls.arm_pm_clipboard_close(slot, lease, source)?;
                        return Ok(request.len());
                    }
                    return self.empty_clipboard(slot, process, offset, request, Some(source));
                }
                if let Ok(request) = <&[u8; 12]>::try_from(bytes) {
                    let [source, verb, window] = request.as_chunks::<4>().0 else { unreachable!() };
                    if offset != 0 { return Err(EINVAL); }
                    match u32::from_le_bytes(*verb) {
                        pm_queue::GET_PHYS_KEY_STATE if u32::from_le_bytes(*window) == 1 => {
                            let scan = u32::from_le_bytes(*source) as usize;
                            self.calls.notify(slot, None, 0)?;
                            let state = self.physical_keyboard.take_scan_state(scan);
                            self.calls.replace_local_result(slot, i32::from(state))?;
                            return Ok(request.len());
                        }
                        pm_queue::QUERY_SYS_COLOR if u32::from_le_bytes(*window) == 1 => {
                            let index = i32::from_le_bytes(*source);
                            self.calls.notify(slot, None, self.pm_system_colors.query(index))?;
                            return Ok(request.len());
                        }
                        pm_queue::SYS_COLORS_SNAPSHOT if u32::from_le_bytes(*window) == 1 && *source == [0; 4] => {
                            self.calls.answer_words(slot, SessionMessage::EMPTY, self.pm_system_colors.snapshot())?;
                            return Ok(request.len());
                        }
                        pm_queue::QUERY_SYS_VALUE if u32::from_le_bytes(*window) == 1 => {
                            let index = i16::try_from(i32::from_le_bytes(*source)).map_err(|_| EINVAL)?;
                            self.calls.notify(slot, None, self.pm_sys_value(index))?;
                            return Ok(request.len());
                        }
                        pm_queue::SHOW_POINTER if u32::from_le_bytes(*window) == 1 => {
                            let show = u32::from_le_bytes(*source);
                            if show > 1 { return Err(EINVAL); }
                            self.calls.notify(slot, None, 0)?;
                            let changed = self.show_pm_pointer(show != 0);
                            self.calls.replace_local_result(slot, i32::from(changed))?;
                            return Ok(request.len());
                        }
                        pm_queue::SHOW_TRACK_RECT => {
                            let show = u32::from_le_bytes(*source);
                            if show > 1 { return Err(EINVAL); }
                            let (process, _) = self.calls.sender(slot)?;
                            self.calls.notify(slot, None, 0)?;
                            let changed = self.pm_show_track_rect(process, u32::from_le_bytes(*window), show != 0);
                            self.calls.replace_local_result(slot, i32::from(changed))?;
                            return Ok(request.len());
                        }
                        pm_queue::SET_POINTER if u32::from_le_bytes(*window) == 1 => {
                            self.set_pm_pointer(slot, u32::from_le_bytes(*source), None)?;
                            return Ok(request.len());
                        }
                        pm_queue::QUERY_POINTER if u32::from_le_bytes(*window) == 1 && *source == [0; 4] => {
                            let (process, _) = self.calls.sender(slot)?;
                            self.calls.notify(slot, None, self.pm_pointer.handle(process) as i32)?;
                            return Ok(request.len());
                        }
                        pm_queue::QUERY_POINTER_SHAPE if u32::from_le_bytes(*window) == 1 => {
                            let shape = self.pm_pointer.shared_shape(u32::from_le_bytes(*source)).ok_or(ENOENT)?;
                            self.calls.answer_words(slot, SessionMessage::EMPTY, shape.words())?;
                            return Ok(request.len());
                        }
                        pm_queue::DESKTOP_ALARM if u32::from_le_bytes(*window) == 1 => {
                            let style = u16::try_from(u32::from_le_bytes(*source)).map_err(|_| EINVAL)?;
                            self.calls.notify(slot, None, 0)?;
                            let played = self.pm_system_values.alarm(style).zip(self.speaker)
                                .is_some_and(|(tone, play)| play(tone, 0).is_ok());
                            self.calls.replace_local_result(slot, i32::from(played))?;
                            return Ok(request.len());
                        }
                        pm_queue::LOCK_WINDOW_UPDATE | pm_queue::LOCK_VIS_REGIONS | pm_queue::WAIT_VIS_REGIONS => {
                            use crate::session_calls::PmLockRequest::*;
                            let (process, _) = self.calls.sender(slot)?;
                            let source = u32::from_le_bytes(*source);
                            if self.pm_queues.owner_for_window_request(source)? != process { return Err(EPERM); }
                            let argument = u32::from_le_bytes(*window);
                            let lock = match u32::from_le_bytes(*verb) {
                                pm_queue::LOCK_WINDOW_UPDATE => Update(argument),
                                pm_queue::LOCK_VIS_REGIONS if argument <= 1 => VisibleRegions(argument != 0),
                                pm_queue::WAIT_VIS_REGIONS if argument == 0 => WaitForVisibleRegions,
                                _ => return Err(EINVAL),
                            };
                            self.calls.begin_pm_lock(slot, source, lock)?;
                            return Ok(request.len());
                        }
                        pm_queue::NOTIFY_WINDOW_DESTROY => {
                            let (process, _) = self.calls.sender(slot)?;
                            let source = u32::from_le_bytes(*source);
                            let hwnd = u32::from_le_bytes(*window);
                            if self.pm_queues.owner_for_window_request(source)? != process
                                || self.pm_queues.destroy_scope(source).is_none_or(|root| !Self::pm_scope_contains(&self.windows, source, root, hwnd))
                            {
                                return Err(EPERM);
                            }
                            let target = self.windows.pm_queue(hwnd).ok_or(ENOENT)?;
                            let process = self.pm_queues.bound_process(target)?;
                            self.calls.initiate_pm(slot, source, target, SessionMessage {
                                process, window: hwnd, id: pm_queue::PM_NOTIFY_WINDOW_DESTROY, wparam: 0, lparam: 0,
                            })?;
                            return Ok(request.len());
                        }
                        pm_queue::SEND_WINDOW_DESTROYING => {
                            self.notify_pm_window_destroying(slot, u32::from_le_bytes(*source), u32::from_le_bytes(*window))?;
                            return Ok(request.len());
                        }
                        pm_queue::QUERY_WINDOW_TEXT_LENGTH => {
                            let source = u32::from_le_bytes(*source);
                            let window = u32::from_le_bytes(*window);
                            let (process, target) = self.resolve_pm_target(slot, source, window)?;
                            self.calls.initiate_pm(slot, source, target, SessionMessage {
                                process, window, id: pm_queue::PM_QUERY_TEXT_LENGTH, wparam: 0, lparam: 0,
                            })?;
                            return Ok(request.len());
                        }
                        pm_queue::SET_CLIPBOARD_VIEWER => (),
                        _ => return Err(EINVAL),
                    }
                    self.clipboard.as_ref().ok_or(ENOENT)?;
                    let (process, _) = self.calls.sender(slot)?;
                    let source = u32::from_le_bytes(*source);
                    if source != 0 && self.pm_queues.owner_for_window_request(source)? != process { return Err(EPERM); }
                    let viewer = self.pm_clipboard_window(u32::from_le_bytes(*window))?;
                    if let Some((viewer, target)) = viewer.and_then(|viewer| self.windows.pm_queue(viewer.window).map(|target| (viewer, target))) {
                        self.calls.initiate_pm(slot, source, target, Self::pm_clipboard_draw_message(viewer))?;
                    } else {
                        self.calls.notify(slot, None, 0)?;
                    }
                    self.viewers.chain.set_pm_viewer(viewer);
                    return Ok(request.len());
                }
                let [source, id, first, second, window] = bytes.as_chunks::<4>().0 else { return Err(EINVAL); };
                if bytes.len() != pm_queue::SEND_BYTES { return Err(EINVAL); }
                let source = u32::from_le_bytes(*source);
                let (caller, _) = self.calls.sender(slot)?;
                let id = u32::from_le_bytes(*id);
                if source == 0 {
                    if id != pm_queue::WM_HITTEST || !self.windows.pm_hit_test(u32::from_le_bytes(*window)) {
                        return Err(EPERM);
                    }
                } else if self.pm_queues.owner_for_window_request(source)? != caller {
                    return Err(EPERM);
                }
                let address = u32::from_le_bytes(*window);
                let (window, target) = match id & !u32::from(u16::MAX) {
                    0 => (address, self.windows.pm_queue(address).ok_or(ENOENT)?),
                    pm_queue::SEND_QUEUE_PROC | pm_queue::SEND_DEFAULT_QUEUE_PROC => (0, address),
                    _ => return Err(EINVAL),
                };
                let process = self.pm_queues.bound_process(target)?;
                if target == source { return Err(EINVAL); }
                self.calls.initiate_pm(slot, source, target, SessionMessage {
                    process, window, id, wparam: u32::from_le_bytes(*first), lparam: i32::from_le_bytes(*second),
                })?;
                return Ok(bytes.len());
            }
            GraphicsNode::PmQueuePost => {
                let (record, target) = if let Ok(window) = <[u8; 4]>::try_from(bytes.get(16..).unwrap_or_default()) {
                    if bytes[..4] != [0; 4] { return Err(EINVAL); }
                    let hwnd = u32::from_le_bytes(window);
                    let queue = self.windows.pm_queue(hwnd).ok_or(ENOENT)?;
                    (&bytes[..16], Some((queue, hwnd)))
                } else {
                    (bytes, None)
                };
                let stamp = self.message_stamp()?;
                let y = self.pointer_clip.bottom - 1 - stamp.position[1];
                self.pm_queues.post(record, target, (stamp.time_us / 1000) as u32, stamp.position[0], y)?;
                return Ok(bytes.len());
            }
            _ => (),
        }
        if node == GraphicsNode::Audio { return self.audio_output.ok_or(ENOENT)?(bytes); }
        if let GraphicsNode::Standard(DeviceNode::SysmemLease(id)) = node {
            use crate::sysmem;
            if let Some((&sysmem::PLAY_PCM, request)) = bytes.split_first() {
                let submit = self.audio_output.ok_or(ENOENT)?;
                self.standard.sysmem()?.pcm_period(id, request, submit)?;
                return Ok(bytes.len());
            }
            if let Some((&sysmem::PRESENT_LAYER, header)) = bytes.split_first() {
                if offset < (sysmem::CREATE_BYTES + sysmem::INFO_BYTES) as u64 { return Err(EINVAL); }
                if !self.display.graphics_mode() { return Err(EBADF); }
                if self.scanout.is_none() {
                    let [window, ..] = header.as_chunks::<4>().0 else { return Err(EBADF) };
                    if self.windows.pm_queue(u32::from_le_bytes(*window)).is_none() {
                        return Err(EBADF);
                    }
                }
                let (owner, ram, layout) = self.standard.video_buffers.as_ref().ok_or(ENOENT)?.layer(id)?;
                let layers = self.child_layers.as_mut().ok_or(ENOENT)?;
                let damage = layers.pm_damage(owner, header, &self.windows);
                if layers.submit(owner, header, ram, layout, &self.windows)? {
                    layers.present_region(&self.windows, &mut self.display, damage);
                }
                return Ok(bytes.len());
            }
        }
        if let GraphicsNode::SysmemLease { id, usage } = node {
            use crate::sysmem::{self, Constraints};
            match bytes.split_first() {
                Some((&sysmem::CREATE, request)) if offset == 0 => {
                    let mut display = Constraints::exact(sysmem::MONO1 | sysmem::NV12 | sysmem::XRGB8888,
                        HGC_WIDTH as u32, HGC_HEIGHT as u32, 1);
                    display.count.1 = 8;
                    if usage == sysmem::GPU_SCANOUT {
                        display = Constraints::exact(sysmem::XRGB8888, sysmem::GPU_WIDTH, sysmem::GPU_HEIGHT, 1);
                    }
                    let allocate = self.color_allocate;
                    self.standard.sysmem()?.create(id, request, Some(display), allocate)?;
                }
                Some((&sysmem::PRESENT, index)) if offset >= (sysmem::CREATE_BYTES + sysmem::INFO_BYTES) as u64 => {
                    let [index] = sysmem::words(index)?;
                    if usage == sysmem::GPU_SCANOUT {
                        self.present_color(id, index, [0, 0, sysmem::GPU_WIDTH, sysmem::GPU_HEIGHT])?;
                    } else { self.present_sysmem(id, index)?; }
                }
                Some((&sysmem::PRESENT_RECT, fields)) if usage == sysmem::GPU_SCANOUT
                    && offset >= (sysmem::CREATE_BYTES + sysmem::INFO_BYTES) as u64 => {
                    let [index, x, y, width, height] = sysmem::words(fields)?;
                    self.present_color(id, index, [x, y, width, height])?;
                }
                Some((&sysmem::PRESENT_OVERLAY, fields)) if usage == sysmem::GPU_SCANOUT
                    && offset >= (sysmem::CREATE_BYTES + sysmem::INFO_BYTES) as u64 => {
                    let [plane, source, index, x, y, w, h, dx, dy, dw, dh, opacity] = sysmem::words(fields)?;
                    let opacity = u8::try_from(opacity).map_err(|_| EINVAL)?;
                    self.present_overlay(id, plane, index, source, [x, y, w, h],
                        [dx as i32, dy as i32], [dw, dh], opacity)?;
                }
                Some((&sysmem::HIDE_OVERLAY, fields)) if usage == sysmem::GPU_SCANOUT
                    && offset >= (sysmem::CREATE_BYTES + sysmem::INFO_BYTES) as u64 => {
                    let [plane] = sysmem::words(fields)?;
                    self.hide_overlay(id, plane)?;
                }
                Some((&sysmem::MOVE_OVERLAY, fields)) if usage == sysmem::GPU_SCANOUT
                    && offset >= (sysmem::CREATE_BYTES + sysmem::INFO_BYTES) as u64 => {
                    let [plane, x, y] = sysmem::words(fields)?;
                    if self.color_lease != Some(id) { return Err(EACCES); }
                    self.color.as_mut().ok_or(crate::ENOTSUP)?.move_overlay(plane, [x as i32, y as i32])?;
                }
                _ => return Err(EINVAL),
            }
            return Ok(bytes.len());
        }
        if let GraphicsNode::SystemMenuOrderWriter { child, process, registration, reply } = node {
            self.check_registration(process, registration)?;
            if let Some(slot) = reply.map(usize::from) {
                if self.exchange_replies[slot] != ExchangeReply::Waiting {
                    return Err(EINVAL);
                }
                if let Some(upload) = self.system_menu_uploads[slot].as_mut() {
                    let len = upload.request.len();
                    if offset != (SYSTEM_MENU_UPLOAD_HEADER + upload.written) as u64
                        || bytes.is_empty() || bytes.len() > len - upload.written
                    {
                        return Err(EINVAL);
                    }
                    upload.request.write(upload.written, bytes);
                    upload.written += bytes.len();
                    if upload.written == len {
                        let mut upload = self.system_menu_uploads[slot].take().unwrap();
                        // The staging allocation was never published or mapped into another task.
                        let request = unsafe { upload.request.unpublished_bytes(len) };
                        let values = self.commit_system_menu_order(child, request)?;
                        self.exchange_replies[slot] = ExchangeReply::Ready {
                            values, request_bytes: (SYSTEM_MENU_UPLOAD_HEADER + len) as u32,
                        };
                    }
                    return Ok(bytes.len());
                }
                if offset == 0 && bytes.first() == Some(&USER_SYSTEM_MENU_UPLOAD) {
                    let &[_, a, b, c, d] = bytes else { return Err(EINVAL) };
                    let len = u32::from_le_bytes([a, b, c, d]) as usize;
                    if !(USER_SYSTEM_MENU_MAX_WRITE + 1..=SYSTEM_MENU_MAX_REQUEST).contains(&len) {
                        return Err(EINVAL);
                    }
                    let request = self.system_menu_order.allocate_payload.ok_or(crate::ENOTSUP)?(len)?;
                    self.system_menu_uploads[slot] = Some(SystemMenuUpload { request, written: 0 });
                    return Ok(bytes.len());
                }
            }
            if offset != 0 {
                return Err(EINVAL);
            }
            let values = self.commit_system_menu_order(child, bytes)?;
            if let Some(slot) = reply {
                self.exchange_replies[slot as usize] = ExchangeReply::Ready {
                    values, request_bytes: bytes.len() as u32,
                };
            }
            return Ok(bytes.len());
        }
        if let GraphicsNode::SystemMenuWriter { process, registration, .. }
            | GraphicsNode::SystemMenuCommandWriter { process, registration } = node
        {
            self.check_registration(process, registration)?;
            let (header, payload) = bytes.split_at_checked(12).ok_or(EINVAL)?;
            let ([index, previous, next], []) = header.as_chunks::<4>() else { return Err(EINVAL) };
            let [index, previous, next] = [*index, *previous, *next].map(u32::from_le_bytes);
            let remove = index & USER_SYSTEM_MENU_REMOVE != 0;
            let slot = (index & !USER_SYSTEM_MENU_REMOVE) as usize;
            let legacy_items = matches!(node, GraphicsNode::SystemMenuWriter { items: true, .. });
            let (command, label) = if matches!(node, GraphicsNode::SystemMenuCommandWriter { .. }) {
                let (kinds, label) = payload.split_at_checked(10).ok_or(EINVAL)?;
                let expected = if matches!(kinds[0], 4..=6) {
                    let id = u32::from_le_bytes(kinds[1..5].try_into().unwrap());
                    if id == 0 { return Err(EINVAL); }
                    Some((kinds[0], id))
                } else {
                    decode_system_menu_command(&kinds[..5])?
                };
                let replacement = decode_system_menu_command(&kinds[5..])?.ok_or(EINVAL)?;
                if replacement.0 != 1 && (!label.is_empty() || next != 2) {
                    return Err(EINVAL);
                }
                (Some((expected, replacement)), label)
            } else {
                (None, payload)
            };
            if offset != 0 || (previous | next) & !SYSTEM_MENU_FLAG_MASK != 0
                || slot >= SYSTEM_MENU_FLAG_COUNT
                || (remove && (!legacy_items || previous != 0 || next != 0 || !label.is_empty()))
                || (!legacy_items && command.is_none() && !label.is_empty())
                || label.len() > SYSTEM_MENU_LABEL_BYTES || label.contains(&0)
            {
                return Err(EINVAL);
            }
            if remove {
                self.removed_system_items[slot] = true;
                if let Some((tag @ 4..=6, id)) = self.system_menu_commands[slot] {
                    self.system_menu_commands[slot] = None;
                    let [a, b, c, d] = id.to_le_bytes();
                    SystemMenuOrder::remove_payload(&mut self.system_menu_order.payloads, [tag, a, b, c, d]);
                }
                self.system_menu_order.remove_builtin(slot);
                return Ok(bytes.len());
            }
            if self.removed_system_items[slot] {
                return Err(ENOENT);
            }
            if legacy_items && !label.is_empty()
                && self.system_menu_commands[slot].is_some_and(|(tag, _)| matches!(tag, 2 | 3 | 5 | 6))
            {
                return Err(EINVAL);
            }
            if self.system_menu_flags[slot] != previous
                || command.is_some_and(|(expected, _)| self.system_menu_commands[slot] != expected)
            {
                return Err(crate::EAGAIN);
            }
            self.system_menu_flags[slot] = next;
            if let Some((expected, replacement)) = command {
                if let Some((tag @ 4..=6, id)) = expected {
                    let [a, b, c, d] = id.to_le_bytes();
                    SystemMenuOrder::remove_payload(&mut self.system_menu_order.payloads, [tag, a, b, c, d]);
                }
                self.system_menu_commands[slot] = Some(replacement);
            }
            if legacy_items || command.is_some() {
                let mut name = [0; SYSTEM_MENU_LABEL_BYTES];
                name[..label.len()].copy_from_slice(label);
                self.system_menu_labels[slot] = Some((name, label.len() as u8));
            }
            return Ok(bytes.len());
        }
        if let GraphicsNode::GreSegmentAllocation(id) = node {
            let registrations = &self.gre_registrations;
            return self.gre_segments.as_mut().ok_or(ENOENT)?.write_control(id, offset, bytes, |process| {
                registrations.iter().flatten().any(|&(pid, _)| pid == process)
            });
        }
        if let GraphicsNode::PointerWrite { process, registration } = node {
            self.check_registration(process, registration)?;
            if offset != 0 {
                return Err(EINVAL);
            }
            if bytes.len() == 16 {
                let mut fields = bytes.chunks_exact(4).map(|field| i32::from_le_bytes(field.try_into().unwrap()));
                let clip = Rect::new(
                    fields.next().unwrap(), fields.next().unwrap(),
                    fields.next().unwrap(), fields.next().unwrap(),
                ).intersection(POINTER_SCREEN);
                if clip.is_empty() {
                    return Err(EINVAL);
                }
                self.pointer_clip = clip;
                self.pointer = self.clip_pointer(self.pointer);
                return Ok(bytes.len());
            }
            let [a, b, c, d, e, f, g, h, operation @ ..] = bytes else { return Err(EINVAL) };
            let x = i32::from_le_bytes([*a, *b, *c, *d]);
            let y = i32::from_le_bytes([*e, *f, *g, *h]);
            if !POINTER_SCREEN.contains(dcpu32_gdi::Point::new(x, y)) {
                return Err(EINVAL);
            }
            match operation {
                [USER_POINTER_MOVE] => self.move_pointer(x, y, true)?,
                [] => self.move_pointer(x, y, false)?,
                _ => return Err(EINVAL),
            }
            return Ok(bytes.len());
        }
        if node == GraphicsNode::CaretBlinkTime {
            if self.session_ended {
                return Err(EBADF);
            }
            let millis = u32::from_le_bytes(bytes.try_into().map_err(|_| EINVAL)?);
            if offset != 0 || millis > i32::MAX as u32 {
                return Err(EINVAL);
            }
            self.set_caret_blink_time(millis)?;
            return Ok(4);
        }
        if node == GraphicsNode::MouseSwap {
            if self.session_ended {
                return Err(EBADF);
            }
            let (expected, desired) = bytes.split_first_chunk::<4>().ok_or(EINVAL)?;
            let desired = i32::from_le_bytes(desired.try_into().map_err(|_| EINVAL)?);
            if offset != 0 {
                return Err(EINVAL);
            }
            if i32::from_le_bytes(*expected) != self.mouse_button_swap {
                return Ok(0);
            }
            self.mouse_button_swap = desired;
            return Ok(8);
        }
        if node == GraphicsNode::DoubleClickTime {
            if self.session_ended {
                return Err(EBADF);
            }
            if offset != 0 {
                return Err(EINVAL);
            }
            let millis = u32::from_le_bytes(bytes.try_into().map_err(|_| EINVAL)?);
            self.double_click_time = if millis == 0 { DEFAULT_DOUBLE_CLICK_TIME } else { millis };
            return Ok(4);
        }
        if let GraphicsNode::KeyWrite(owner) = node {
            if self.writer_process != Some(owner) {
                return Err(EPERM);
            }
            let [key, scan, modifiers] = bytes.as_chunks::<4>().0 else {
                return Err(EINVAL);
            };
            if bytes.len() != 12 {
                return Err(EINVAL);
            }
            let [virtual_key, scan, modifiers] = [*key, *scan, *modifiers].map(u32::from_le_bytes);
            self.enqueue_key(virtual_key, scan, modifiers, false)?;
            return Ok(bytes.len());
        }
        if let GraphicsNode::FindWindowOpen(slot) = node {
            let layers = self.child_layers.as_deref();
            return self.window_find.write(slot, offset, bytes, &self.windows, layers, |name| {
                self.windows.known_property_atom(name)
                    || self.messages.as_ref().is_some_and(|messages| messages.contains_name(name))
            });
        }
        if let GraphicsNode::FindWindowClasses(process) = node {
            if self.session_ended {
                return Err(EBADF);
            }
            if offset != 0 {
                return Err(EINVAL);
            }
            let snapshot = match bytes {
                [USER_CLASS_SNAPSHOT_CLEAR] => &[][..],
                [crate::ninep::USER_PROPERTY_ATOM_UPDATE, update @ ..] => {
                    // Retire stale names before an addition can make the same spelling live again.
                    if update.first() == Some(&1) {
                        if let Some(messages) = &mut self.messages {
                            messages.retain(&self.windows);
                        }
                    }
                    self.windows.update_property_atom(process, update)?;
                    return Ok(bytes.len());
                }
                snapshot => snapshot,
            };
            self.windows.replace_classes(process, snapshot)?;
            return Ok(bytes.len());
        }
        if let GraphicsNode::UpdateTopLevelWindows { process, registration } = node {
            self.check_registration(process, registration)?;
            return self.write_top_level(process, offset, bytes);
        }
        if let GraphicsNode::TimerUpdate { process, registration, reply } = node {
            self.check_registration(process, registration)?;
            let &[operation, slot, kind, a, b, c, d, e, f, g, h] = bytes else { return Err(EINVAL) };
            if offset != 0 || operation > 1 || kind > 1 {
                return Err(EINVAL);
            }
            if let Some(slot) = reply {
                if operation != 0 {
                    return Err(EINVAL);
                }
                if self.timer_replies[slot as usize] != TimerReply::Waiting {
                    return Err(EBUSY);
                }
            }
            let owner = TimerOwner {
                process,
                window: u32::from_le_bytes([a, b, c, d]),
                id: u32::from_le_bytes([e, f, g, h]),
                system: kind != 0,
            };
            if operation != 0 && owner.system && owner.id == u32::MAX
                && self.windows.caret() != Some((process, owner.window))
            {
                return Err(EPERM);
            }
            let matched = self.timers.update(usize::from(slot), owner, operation != 0, |window| self.windows.owns(process, window))?;
            if let Some(slot) = reply {
                let boundary = if matched {
                    u32::BITS - self.timers.occupied().leading_zeros()
                } else {
                    USER_TIMER_MISSING
                };
                self.timer_replies[slot as usize] = TimerReply::Ready(boundary);
            }
            return Ok(USER_TIMER_UPDATE_BYTES);
        }
        if let GraphicsNode::UpdateCaretOwner { process, registration } = node {
            self.check_registration(process, registration)?;
            let (id, command) = bytes.split_first_chunk::<4>().ok_or(EINVAL)?;
            let id = u32::from_le_bytes(*id);
            if offset != 0 || id == 0 {
                return Err(EINVAL);
            }
            match command {
                [0] => {
                    if self.windows.caret() == Some((process, id)) {
                        self.timers.remove_caret(process, id);
                    }
                    self.windows.release_caret(process, id);
                }
                [kind @ (1 | 2), position @ ..] if position.len() == 8 => {
                    let position = [
                        i32::from_le_bytes(position[..4].try_into().unwrap()),
                        i32::from_le_bytes(position[4..].try_into().unwrap()),
                    ];
                    if *kind == 1 {
                        let previous = self.windows.caret();
                        self.windows.claim_caret(process, id, position)?;
                        if let Some((owner, window)) = previous.filter(|&old| old != (process, id)) {
                            self.timers.remove_caret(owner, window);
                        }
                    } else {
                        self.windows.move_caret(process, id, position)?;
                    }
                }
                _ => return Err(EINVAL),
            }
            return Ok(bytes.len());
        }
        if let GraphicsNode::SystemModalExchange { process, registration, slot } = node {
            self.check_registration(process, registration)?;
            let reply = &mut self.exchange_replies[slot as usize];
            if offset != 0 || *reply != ExchangeReply::Waiting {
                return Err(EINVAL);
            }
            let (first, command) = bytes.split_first_chunk::<4>().ok_or(EINVAL)?;
            let first = u32::from_le_bytes(*first);
            let (previous, next_owner) = match command {
                [active @ (0 | 1)] if first != 0 => {
                    let previous = self.windows.exchange_system_modal(process, first, *active == 1)?;
                    (previous, (*active == 1).then_some(process))
                }
                [2] if first != 0 => {
                    let previous = self.windows.activate_system_modal(process, first)?;
                    (previous, previous.map(|_| process))
                }
                [3] if first != 0 => {
                    let previous = self.windows.enter_dialog_system_modal(process, first)?;
                    (previous, previous.map(|_| process))
                }
                [4] if first != 0 => {
                    let before = self.windows.system_modal();
                    let current = self.windows.leave_dialog_system_modal(process, first)?;
                    (current, current.filter(|&owner| Some(owner) != before).map(|(owner, _)| owner))
                }
                command if bytes.len() == USER_SYSTEM_MODAL_REPLACE_BYTES => {
                    let id = u32::from_le_bytes(command.try_into().map_err(|_| EINVAL)?);
                    let target = match (first, id) {
                        (0, 0) => None,
                        (0, _) | (_, 0) => return Err(EINVAL),
                        target => Some(target),
                    };
                    (self.windows.replace_system_modal(target)?, target.map(|(owner, _)| owner))
                }
                command if first != 0 && bytes.len() == USER_SYSTEM_MODAL_TRANSFER_BYTES => {
                    let [target_process, target_id] = command.as_chunks::<4>().0 else {
                        return Err(EINVAL);
                    };
                    let target = match (u32::from_le_bytes(*target_process), u32::from_le_bytes(*target_id)) {
                        (0, 0) => None,
                        (0, _) | (_, 0) => return Err(EINVAL),
                        target => Some(target),
                    };
                    (Some(self.windows.transfer_system_modal((process, first), target)?), target.map(|(owner, _)| owner))
                }
                _ => return Err(EINVAL),
            };
            if let Some(owner) = next_owner {
                self.input.retain(|input, offered| offered || input.process() == owner);
                self.pm_queues.retain_input(|window| self.windows.pm_system_modal()
                    .is_some_and(|modal| self.windows.pm_in_subtree(modal, window)));
            }
            *reply = ExchangeReply::Ready { values: previous.unwrap_or_default(), request_bytes: bytes.len() as u32 };
            return Ok(bytes.len());
        }
        if let GraphicsNode::InputOwnerExchange { process, registration, capture, slot } = node {
            self.check_registration(process, registration)?;
            let (id, command) = bytes.split_first_chunk::<4>().ok_or(EINVAL)?;
            let id = u32::from_le_bytes(*id);
            if offset != 0 || id == 0 || self.exchange_replies[slot as usize] != ExchangeReply::Waiting {
                return Err(EINVAL);
            }
            let previous = if capture {
                if !command.is_empty() {
                    return Err(EINVAL);
                }
                let previous = self.windows.capture();
                self.windows.update_capture(process, id, true)?;
                previous
            } else {
                let active = match command {
                    [0] => false,
                    [1] => true,
                    _ => return Err(EINVAL),
                };
                let previous = self.windows.focus();
                self.windows.update_focus(process, id, active)?;
                previous.filter(|&owner| active || owner == (process, id))
            };
            self.exchange_replies[slot as usize] = ExchangeReply::Ready { values: previous.unwrap_or_default(), request_bytes: bytes.len() as u32 };
            return Ok(bytes.len());
        }
        if let GraphicsNode::UpdateInputOwner { process, registration, capture } = node {
            self.check_registration(process, registration)?;
            let (id, command) = bytes.split_first_chunk::<4>().ok_or(EINVAL)?;
            let id = u32::from_le_bytes(*id);
            if offset != 0 || id == 0 {
                return Err(EINVAL);
            }
            let active = match command {
                [0] => false,
                [2] if capture => {
                    if self.windows.capture() != Some((process, id)) {
                        return Ok(0);
                    }
                    false
                }
                [1] => true,
                _ => return Err(EINVAL),
            };
            if capture {
                let releasing = !active && self.windows.capture() == Some((process, id));
                let time = (releasing && self.display.graphics_mode()).then(self.message_clock).transpose()?;
                self.windows.update_capture(process, id, active)?;
                if let Some(time) = time {
                    self.route_pointer(0, time, false)?;
                }
            } else {
                self.windows.update_focus(process, id, active)?;
            }
            return Ok(bytes.len());
        }
        if let GraphicsNode::PmClipboardStream(slot) = node {
            let clipboard = self.clipboard.as_mut().ok_or(ENOENT)?;
            if bytes == [super::ClipboardCommand::ClosePm as u8] {
                let closed = clipboard.close_pm(slot, offset)?;
                self.notify_clipboard_closed(closed);
                return Ok(1);
            }
            return clipboard.write_pm(slot, offset, bytes);
        }
        if let GraphicsNode::ClipboardStream { slot, .. } = node {
            let windows = &self.windows;
            let clipboard = self.clipboard.as_mut().ok_or(ENOENT)?;
            let previous = clipboard.open_lease();
            let count = clipboard.write(slot, offset, bytes, |process, id| windows.owns(process, id))?;
            if let Some(lease) = previous.filter(|lease| clipboard.open_lease() != Some(*lease)) {
                self.calls.clipboard_closed(lease, None);
            }
            return Ok(count);
        }
        if let GraphicsNode::ClipboardViewerEdit(index) = node {
            let owner = self.clipboard.as_ref().ok_or(ENOENT)?.owner_window();
            let clock = self.message_clock;
            let position = self.routed_pointer;
            return self.viewers.write(index, offset, bytes, &self.windows, &mut self.events, owner,
                || Ok(SessionMessageStamp { time_us: clock()?, position }));
        }
        #[cfg(test)]
        if let GraphicsNode::ChildLayerWriter(lease) = node {
            let (count, changed) = self.child_layers.as_mut().ok_or(EBADF)?
                .write(lease, offset, bytes, &self.windows)?;
            if changed {
                self.redraw_child_layers(true);
            }
            return Ok(count);
        }
        if let GraphicsNode::WindowRelease(process) = node {
            if offset != 0 {
                return Err(EINVAL);
            }
            if let Some((&kind, records)) = bytes.split_first() {
                if kind == USER_POINTER_REPLY && bytes.len() % 4 == 1 {
                    if self.session_ended || !self.display.graphics_mode() {
                        return Err(EBADF);
                    }
                    self.reply_pointer_offer(process, records)?;
                    return Ok(bytes.len());
                }
                if kind == USER_BASE_COVERAGE && bytes.len() % 4 == 1 {
                    if self.writer_process != Some(process) {
                        return Err(EPERM);
                    }
                    #[cfg(test)]
                    if self.writer.is_some_and(|offset| offset % HGC_FRAME_BYTES as u64 != 0) {
                        return Err(EBUSY);
                    }
                    self.child_layers.as_mut().ok_or(ENOENT)?
                        .stage_base_coverage(process, records, &self.windows)?;
                    return Ok(bytes.len());
                }
                if kind == USER_CHILD_RAISE && bytes.len() % 4 == 1 {
                    let id = u32::from_le_bytes(records.try_into().map_err(|_| EINVAL)?);
                    self.windows.raise_child(process, id)?;
                    self.redraw_child_layers(false);
                    return Ok(bytes.len());
                }
                if kind == crate::session_calls::USER_WINDOW_RELATION_UPDATE && bytes.len() == 17 {
                    let ([id, related_process, related, structural], []) = records.as_chunks::<4>() else {
                        return Err(EINVAL);
                    };
                    let id = u32::from_le_bytes(*id);
                    let structural = match u32::from_le_bytes(*structural) {
                        0 => false,
                        1 => true,
                        _ => return Err(EINVAL),
                    };
                    let previous = self.windows.structural_parent((process, id));
                    self.windows.replace_window_relation(process, id,
                        (u32::from_le_bytes(*related_process), u32::from_le_bytes(*related)), structural)?;
                    self.refresh_window_relation(process, id, previous);
                    return Ok(bytes.len());
                }
                if matches!(kind, crate::session_calls::USER_POPUP_OWNER_UPDATE | crate::session_calls::USER_POPUP_OWNER_VISIBILITY)
                    && bytes.len() % 4 == 1
                {
                    let (words, tail) = records.as_chunks::<4>();
                    match (kind, words, tail) {
                        (crate::session_calls::USER_POPUP_OWNER_UPDATE, [popup, owner_process, owner], []) => {
                            self.windows.set_popup_owner(process, u32::from_le_bytes(*popup),
                                (u32::from_le_bytes(*owner_process), u32::from_le_bytes(*owner)))?;
                        }
                        (crate::session_calls::USER_POPUP_OWNER_VISIBILITY, [owner, show], []) if u32::from_le_bytes(*show) <= 1 => {
                            self.windows.notify_popup_owner_visibility(process, u32::from_le_bytes(*owner), u32::from_le_bytes(*show) != 0)?;
                        }
                        _ => return Err(EINVAL),
                    }
                    return Ok(bytes.len());
                }
                if bytes.len() % 4 == 1 && matches!(kind, USER_CLIENT_BOUNDS_UPDATE | USER_CHILD_POINTER_BOUNDS_UPDATE) {
                    self.windows.publish_bounds(process, records, kind == USER_CHILD_POINTER_BOUNDS_UPDATE)?;
                    self.redraw_child_layers(false);
                    return Ok(bytes.len());
                }
            }
            let (words, tail) = bytes.as_chunks::<4>();
            if let ([child, parent_process, parent_id], []) = (words, tail) {
                let child = u32::from_le_bytes(*child);
                let previous = self.windows.structural_parent((process, child));
                self.windows.set_structural_parent(
                    process, child,
                    (u32::from_le_bytes(*parent_process), u32::from_le_bytes(*parent_id)),
                )?;
                self.refresh_window_relation(process, child, previous);
                return Ok(bytes.len());
            }
            let window = u32::from_le_bytes(bytes.try_into().map_err(|_| EINVAL)?);
            if self.release_window(process, window, None)? {
                self.enqueue_clipboard_draw(0);
            }
            return Ok(bytes.len());
        }
        if let GraphicsNode::EventPost { process, registration } = node {
            if let Ok(bytes) = <[u8; USER_POST_QUEUE_BYTES]>::try_from(bytes) {
                if offset != 0 {
                    return Err(EINVAL);
                }
                self.check_registration(process, registration.ok_or(ENOENT)?)?;
                let flags = u32::from_le_bytes(bytes[..4].try_into().unwrap());
                let capacity = (flags & !USER_POST_QUEUE_RESERVE) as usize;
                let local = u32::from_le_bytes(bytes[4..].try_into().unwrap()) as usize;
                if flags & USER_POST_QUEUE_RESERVE != 0 {
                    self.events.reserve_local(process, capacity, local)?;
                } else {
                    self.events.update_queue(process, capacity, local)?;
                }
                return Ok(bytes.len());
            }
            let (header, extension) = bytes.split_at_checked(USER_MESSAGE_BYTES).ok_or(EINVAL)?;
            let message = SessionMessage::from_bytes(header.try_into().unwrap());
            let source = if extension.is_empty() {
                // A window procedure can interpret reserved arguments as local resources.
                if message.window != 0 && !message.can_post_to_window() {
                    return Err(EINVAL);
                }
                None
            } else {
                if !message.can_have_control_source() || message.window == 0
                    || extension.len() != USER_POST_CONTROL_SOURCE_BYTES
                {
                    return Err(EINVAL);
                }
                let source = SessionControlSource::from_bytes(extension.try_into().unwrap());
                self.check_registration(process, registration.ok_or(ENOENT)?)?;
                if source.process != process || !self.windows.owns(process, source.window)
                    || self.windows.structural_parent((process, source.window)) != Some((message.process, message.window))
                {
                    return Err(EPERM);
                }
                Some(source)
            };
            let exists = if message.window == 0 {
                self.windows.first_published(message.process).is_some()
            } else {
                self.windows.owns(message.process, message.window)
            };
            if !exists {
                return Err(ENOENT);
            }
            self.events.post_with_source(message, self.message_stamp()?, source)?;
            return Ok(bytes.len());
        }
        if let GraphicsNode::SentCall(slot) = node {
            let (process, registration) = self.calls.sender(slot)?;
            self.check_registration(process, registration)?;
            if let Ok(request) = <[u8; CLIPBOARD_EMPTY_BYTES]>::try_from(bytes) {
                return self.empty_clipboard(slot, process, offset, request, None);
            }
            if offset != 0 {
                return Err(EINVAL);
            }
            if let Some(request) = bytes.strip_prefix(&USER_SET_WINDOW_TEXT_PREFIX)
                .filter(|request| request.len() >= USER_MESSAGE_BYTES)
            {
                let (header, text) = request.split_at(USER_MESSAGE_BYTES);
                let target = SessionMessage::from_bytes(header.try_into().unwrap());
                if !self.windows.owns(target.process, target.window) {
                    return Err(ENOENT);
                }
                self.calls.initiate_text(slot, target, text)?;
            } else if bytes.len() == USER_MESSAGE_BYTES + USER_WINDOW_RECT_BYTES {
                let (header, rectangle) = bytes.split_at(USER_MESSAGE_BYTES);
                let target = SessionMessage::from_bytes(header.try_into().unwrap());
                if target.id == crate::session_calls::USER_SIZE_BOX_COMMAND {
                    if !matches!(target.wparam, 0xf004 | 0xf034) || target.lparam != 0 || rectangle[4..8] != [0; 4] {
                        return Err(EINVAL);
                    }
                    let source = u32::from_le_bytes(rectangle[..4].try_into().unwrap());
                    let receiver = (target.process, target.window);
                    if !self.windows.owns(process, source)
                        || self.windows.structural_parent((process, source)) != Some(receiver)
                    {
                        return Err(EPERM);
                    }
                    if !self.windows.owns(receiver.0, receiver.1) {
                        return Err(ENOENT);
                    }
                    let mut payload: [u8; USER_WINDOW_RECT_BYTES] = rectangle.try_into().unwrap();
                    payload[4..8].copy_from_slice(&process.to_le_bytes());
                    self.calls.initiate_rectangle(slot, target, payload)?;
                    return Ok(bytes.len());
                }
                let valid = match target.id {
                    USER_SET_EDIT_RECT => target.wparam <= 1,
                    USER_UPDATE_WINDOW => target.wparam & !USER_UPDATE_FLAGS == 0,
                    _ => false,
                };
                if !valid || target.lparam != 0 {
                    return Err(EINVAL);
                }
                if !self.windows.owns(target.process, target.window) {
                    return Err(ENOENT);
                }
                self.calls.initiate_rectangle(slot, target, rectangle.try_into().unwrap())?;
            } else if matches!(bytes.len(), USER_WINDOW_RELEASE_BYTES | USER_MODAL_WINDOW_RELEASE_BYTES) {
                let window = u32::from_le_bytes(bytes[..4].try_into().unwrap());
                let retained = u32::from_le_bytes(bytes[4..8].try_into().unwrap());
                if bytes[8..USER_WINDOW_RELEASE_BYTES] != USER_WINDOW_RELEASE.to_le_bytes() || window == retained {
                    return Err(EINVAL);
                }
                let modal_predecessor = if bytes.len() == USER_MODAL_WINDOW_RELEASE_BYTES {
                    let owner = u32::from_le_bytes(bytes[10..14].try_into().unwrap());
                    let id = u32::from_le_bytes(bytes[14..18].try_into().unwrap());
                    if owner == 0 || id == 0 {
                        return Err(EINVAL);
                    }
                    Some((owner, id))
                } else {
                    None
                };
                self.check_registration(process, retained)?;
                self.calls.begin_window_release(slot, retained)?;
                if self.release_window(process, window, modal_predecessor)? {
                    if let Some(viewer) = self.viewers.chain.head() {
                        self.calls.notify_window_released(slot, SessionMessage {
                            process: viewer.process, window: viewer.window, id: WM_DRAWCLIPBOARD, wparam: 0, lparam: 0,
                        });
                    }
                }
            } else if bytes.len() == CLIPBOARD_RENDER_BYTES && bytes[8] == CLIPBOARD_RENDER_REQUEST {
                let lease = u32::from_le_bytes(bytes[..4].try_into().unwrap());
                let format = u32::from_le_bytes(bytes[4..8].try_into().unwrap());
                self.render_clipboard(slot, process, lease, format, None)?;
            } else if let Ok(lease) = <[u8; 4]>::try_from(bytes) {
                let lease = u32::from_le_bytes(lease);
                self.clipboard.as_ref().ok_or(ENOENT)?.check_lease(process, lease)?;
                self.calls.arm_clipboard_close(slot, lease)?;
            } else if bytes.len() == USER_VIEWER_REMOVE_BYTES {
                let window = u32::from_le_bytes(bytes[..4].try_into().unwrap());
                let next = u32::from_le_bytes(bytes[4..].try_into().unwrap());
                self.change_clipboard_chain(slot, process, window, next)?;
            } else if let Ok(request) = <[u8; USER_CLIPBOARD_SCROLL_BYTES]>::try_from(bytes) {
                self.call_clipboard_display(slot, process, request, None)?;
            } else if bytes.len() == USER_CLIPBOARD_SIZE_BYTES {
                let (request, rectangle) = bytes.split_at(USER_CLIPBOARD_SCROLL_BYTES);
                self.call_clipboard_display(slot, process, request.try_into().unwrap(), Some(rectangle.try_into().unwrap()))?;
            } else {
                let message = self.call_target(process, bytes)?;
                let structural_parent = if message.id == USER_QUERY_WINDOW_PARENT {
                    self.windows.parent_or_owner((message.process, message.window))
                } else {
                    None
                };
                if message.id == USER_QUERY_WINDOW_EXISTS {
                    self.calls.notify(slot, None, 1)?;
                } else if message.id == USER_QUERY_SESSION_ANCESTOR {
                    let is_child = self.windows.is_structural_descendant(
                        (message.lparam as u32, message.wparam), (message.process, message.window),
                    );
                    self.calls.notify(slot, None, i32::from(is_child))?;
                } else if message.id == USER_QUERY_FOREIGN_CHILD {
                    let child = self.windows.next_foreign_child((message.process, message.window), message.wparam);
                    self.calls.answer_words(slot, message, child.map_or([0, 0], |(process, id)| [process, id]))?;
                } else if message.id == USER_QUERY_REFRESH_ROOT {
                    let root = self.windows.next_foreign_refresh_root(process, message.wparam);
                    self.calls.answer_words(slot, message, root.map_or([0, 0], |(process, id)| [process, id]))?;
                } else if let Some((process, id)) = structural_parent {
                    let (process, id) = if self.windows.owns(process, id) { (process, id) } else { (0, 0) };
                    if message.wparam == USER_PARENT_IDENTITY {
                        self.calls.answer_words(slot, message, [process, id])?;
                    } else {
                        self.calls.notify(slot, None, if process == message.process { id as i32 } else { 0 })?;
                    }
                } else if bytes.len() == USER_VIEWER_SEND_BYTES {
                    self.calls.notify(slot, Some(message), 0)?;
                } else {
                    self.calls.initiate(slot, message)?;
                }
            }
            return Ok(bytes.len());
        }
        if let GraphicsNode::SentReply { process, registration } = node {
            self.check_registration(process, registration)?;
            if offset != 0 || bytes.len() < USER_REPLY_BYTES {
                return Err(EINVAL);
            }
            let [token, errno, value] = core::array::from_fn(|i| {
                u32::from_le_bytes(bytes[i * 4..i * 4 + 4].try_into().unwrap())
            });
            let payload = &bytes[USER_REPLY_BYTES..];
            if payload.is_empty() {
                let (caller, target) = self.calls.reply_context(process, token)?;
                self.calls.reply(process, token, errno, value as i32)?;
                if target.id == USER_RESTORE_DIALOG_OWNER && errno == 0 && target.lparam & 2 != 0 {
                    self.windows.finish_dialog_recovery(caller, target, None);
                }
                if target.id == USER_SUSPEND_DIALOG_OWNER && errno != 0 {
                    self.windows.finish_dialog_recovery(caller, target, Some(token));
                }
            } else if (errno, value) == (USER_PREPARE_DIALOG_OWNER, 0) {
                let (caller, target) = self.calls.reply_context(process, token)?;
                let (words, tail) = payload.as_chunks::<4>();
                let [active, focus] = words else { return Err(EINVAL) };
                let active = u32::from_le_bytes(*active);
                if target.id != USER_SUSPEND_DIALOG_OWNER || !tail.is_empty() || active > 1 {
                    return Err(EINVAL);
                }
                self.windows.prepare_dialog_recovery(caller, token, target, u32::from_le_bytes(*focus), active != 0)?;
            } else if (errno, value) == (0, 0) {
                self.calls.write_payload(process, token, payload)?;
            } else if value != 0 {
                self.calls.write_clipboard_paint(process, token, errno as usize, value as usize, payload)?;
            } else {
                return Err(EINVAL);
            }
            return Ok(bytes.len());
        }
        if let GraphicsNode::MessageOpen(slot) = node {
            return self.messages.as_mut().ok_or(ENOENT)?.write(slot, offset, bytes, &self.windows);
        }
        if let GraphicsNode::Standard(node) = node {
            return self.standard.write(node, offset, bytes);
        }
        if node == GraphicsNode::Speaker {
            let (words, tail) = bytes.as_chunks::<4>();
            let &[first, second] = words else { return Err(EINVAL) };
            let (first, second) = (u32::from_le_bytes(first), u32::from_le_bytes(second));
            let valid = |word: u32| word as u16 != 0 && (1..=255).contains(&(word >> 16));
            if offset != 0 || !tail.is_empty() || !valid(first) || (second != 0 && !valid(second)) {
                return Err(EINVAL);
            }
            self.speaker.ok_or(ENOENT)?(first, second)?;
            return Ok(bytes.len());
        }
        if let GraphicsNode::PrinterControl(Some(process)) = node {
            let port = self.parallel.as_ref().ok_or(ENOENT)?;
            if port.owner != Some(process) {
                return Err(EPERM);
            }
            if offset != 0 || bytes != b"reset" {
                return Err(EINVAL);
            }
            (port.reset)();
            return Ok(bytes.len());
        }
        if node == GraphicsNode::Printer {
            let port = self
                .parallel
                .as_ref()
                .filter(|port| port.owner.is_some())
                .ok_or(EBADF)?;
            return (port.send)(bytes);
        }
        if let GraphicsNode::FontControl { os2 } = node {
            return self.font_session(os2)?.write(offset, bytes);
        }
        if node == GraphicsNode::ControlResume {
            if offset != 0 || bytes != [HgcControl::Graphics as u8] || self.resume != DisplayResume::Open {
                return Err(EINVAL);
            }
            self.resume = DisplayResume::Pending;
            return Ok(1);
        }
        if matches!(node, GraphicsNode::Control | GraphicsNode::ControlWriter(_)) {
            match *bytes {
                [] => return Ok(0),
                [command] if command == HgcControl::InitializePm as u8 => {
                    let GraphicsNode::ControlWriter(process) = node else { return Err(EPERM); };
                    if process == 0 { return Err(EPERM); }
                    if self.pm_initialized { return Err(crate::EALREADY); }
                    if !self.display.graphics_mode() {
                        self.write(node, offset, &[HgcControl::Graphics as u8])?;
                    }
                    self.pm_initialized = true;
                }
                [command, low, second, third, high] if command == HgcControl::LockPmStartInput as u8 => {
                    let GraphicsNode::ControlWriter(process) = node else { return Err(EPERM); };
                    if process == 0 { return Err(EPERM); }
                    let target = u32::from_le_bytes([low, second, third, high]);
                    match (target, self.pm_start_input_lock) {
                        (0, Some((owner, target))) if process == owner || process == target => {
                            self.pm_start_input_lock = None;
                        }
                        (0, _) => return Err(EPERM),
                        (_, Some(_)) => return Err(EBUSY),
                        (_, None) if target <= i32::MAX as u32 => self.pm_start_input_lock = Some((process, target)),
                        _ => return Err(EINVAL),
                    }
                }
                [command] if command == HgcControl::EndSession as u8 => {
                    let GraphicsNode::ControlWriter(process) = node else { return Err(EPERM) };
                    if process == 0 || self.writer_process != Some(process) || !self.display.graphics_mode() {
                        return Err(EPERM);
                    }
                    self.session_ended = true;
                    self.pm_initialized = false;
                    self.pm_start_input_lock = None;
                    self.pm_queues.reset_shutdown();
                    self.session_timer_origin = None;
                    self.double_click_time = DEFAULT_DOUBLE_CLICK_TIME;
                    self.mouse_button_swap = 0;
                    self.pm_system_values = SystemValues::new();
                    self.pm_system_colors = SystemColors::new();
                    self.system_menu_flags.fill(0);
                    self.system_menu_labels.fill(None);
                    self.removed_system_items.fill(false);
                    self.system_menu_commands.fill(None);
                    self.system_menu_order.clear();
                    self.system_menu_uploads.fill_with(|| None);
                    self.modifier_scans = [0x80; 2];
                    self.caret_blink_time = 500;
                    self.pm_cursor = Cursor::new();
                    self.pm_pointer_level = None;
                    self.pm_pointer.reset();
                    self.caret_blink_revision = self.caret_blink_revision.wrapping_add(1).max(1);
                    self.caret_blink_changed_at = ((self.message_clock)().unwrap_or_default() / 1_000) as u32;
                    while let Some(process) = self.windows.first_process() {
                        self.reset_process(process);
                    }
                    self.windows.reset_caret_position();
                    self.input = SessionDeviceInput::new();
                    self.pointer = [0; 2];
                    self.routed_pointer = [0; 2];
                    self.pointer_clip = POINTER_SCREEN;
                    self.pointer_buttons = 0;
                    self.display.set_graphics_mode(false);
                }
                [command] if command == HgcControl::Blank as u8 => {
                    self.display.set_output_enabled(false);
                }
                [command] if command == HgcControl::Unblank as u8 => {
                    self.display.set_output_enabled(true);
                }
                [command]
                    if command == HgcControl::Text as u8
                        || command == HgcControl::Graphics as u8 =>
                {
                    if self.scanout_active() {
                        return Err(EBUSY);
                    }
                    self.display
                        .set_graphics_mode(command == HgcControl::Graphics as u8);
                    if command == HgcControl::Text as u8 {
                        self.input = SessionDeviceInput::new();
                        self.pointer_buttons = 0;
                    } else {
                        self.session_ended = false;
                        self.redraw_child_layers(false);
                    }
                }
                _ => return Err(EINVAL),
            }
            return Ok(bytes.len());
        }
        #[cfg(test)]
        if node == GraphicsNode::Hgc {
            if self.writer.is_none() || !self.display.graphics_mode() {
                return Err(EBADF);
            }
            if self.writer != Some(offset) {
                return Err(EINVAL);
            }
            let position = (offset % HGC_FRAME_BYTES as u64) as usize;
            let count = bytes.len().min(HGC_FRAME_BYTES - position);
            let next = offset.checked_add(count as u64).ok_or(crate::EOVERFLOW)?;
            if let Some(layers) = self.child_layers.as_mut() {
                layers.stage_base(position, &bytes[..count]);
                if position + count == HGC_FRAME_BYTES {
                    layers.present(&self.windows, &mut self.display);
                }
            } else {
                self.display.stage(position, &bytes[..count]);
                if position + count == HGC_FRAME_BYTES {
                    self.display.present();
                }
            }
            self.writer = Some(next);
            return Ok(count);
        }
        Err(EBADF)
    }

    fn append(&mut self, node: Self::Node, input: &[u8]) -> Result<usize, u32> {
        match node {
            GraphicsNode::Standard(node) => self.standard.append(node, input),
            _ => Err(crate::EROFS),
        }
    }

    fn pty_read_state(&self, node: Self::Node) -> Result<Option<crate::pty::PtyReadState>, u32> {
        let GraphicsNode::Standard(node) = node else { return Err(crate::ENOTTY) };
        self.standard.pty_read_state(node)
    }

    fn pty_attrs(
        &mut self, node: Self::Node, change: Option<(u32, crate::termios::Termios)>,
    ) -> Result<crate::termios::Termios, u32> {
        let GraphicsNode::Standard(node) = node else { return Err(crate::ENOTTY) };
        self.standard.pty_attrs(node, change)
    }

    fn pty_peek(&mut self, node: Self::Node, output: &mut [u8]) -> Result<usize, u32> {
        let GraphicsNode::Standard(node) = node else { return Err(crate::ENOTTY) };
        self.standard.pty_peek(node, output)
    }

    fn pty_control(&mut self, node: Self::Node, control: crate::pty::PtyControl) -> Result<u32, u32> {
        let GraphicsNode::Standard(node) = node else { return Err(crate::ENOTTY) };
        self.standard.pty_control(node, control)
    }

    fn close(&mut self, node: Self::Node) {
        match node {
            GraphicsNode::PmWindowDcOpen { window, lease, .. } => self.windows.close_pm_window_dc(window, lease),
            GraphicsNode::PmQueueOwner(handle) => {
                if self.pm_track.as_ref().is_some_and(|track| track.queue == handle) {
                    self.pm_track = None;
                }
                self.discard_pm_queue_windows(handle);
                self.pm_queues.close(handle);
                self.calls.close_pm_queue(handle);
                self.reap_pm_window_resources();
            }
            GraphicsNode::PmCall(slot) => {
                self.pm_call_transfers[usize::from(slot)] = None;
                self.finish_pm_desktop_notification(slot);
                if let Some(clipboard) = self.clipboard.as_mut() { clipboard.cancel_call(slot); }
                self.calls.close(slot);
            }
            GraphicsNode::SysmemLease { id, .. } => {
                if self.color_lease == Some(id) {
                    self.color.as_mut().unwrap().release();
                    self.color_lease = None;
                }
                self.standard.video_buffers.as_mut().unwrap().close(id, true);
                if self.scanout == Some(id) {
                    self.release_scanout();
                }
            }
            GraphicsNode::GreSegmentAllocation(id) => self.gre_segments.as_mut().unwrap().close_control(id),
            GraphicsNode::GreSegment(id) => self.gre_segments.as_mut().unwrap().close(id),
            GraphicsNode::GreRegistration { process, id } => {
                if let Some(entry) = self.gre_registrations.iter_mut().find(|entry| **entry == Some((process, id))) {
                    *entry = None;
                }
            }
            GraphicsNode::Standard(node) => self.standard.close(node),
            GraphicsNode::ControlResume => self.resume = DisplayResume::Closed,
            #[cfg(test)]
            GraphicsNode::ChildLayerWriter(lease) => {
                self.child_layers.as_mut().unwrap().close(lease);
            }
            #[cfg(test)]
            GraphicsNode::Hgc => {
                self.writer = None;
                self.release_scanout();
            }
            GraphicsNode::FontReference(id) => self.font_session(true).unwrap().release(id),
            GraphicsNode::FontCatalog { os2 } => self.font_session(os2).unwrap().close_reader(),
            GraphicsNode::FontControl { os2 } => self.font_session(os2).unwrap().close_writer(),
            GraphicsNode::Printer => self.parallel.as_mut().unwrap().owner = None,
            GraphicsNode::MessageOpen(slot) => self.messages.as_mut().unwrap().close(slot),
            GraphicsNode::ClipboardStream { slot, .. } | GraphicsNode::PmClipboardStream(slot) => {
                let closed = self.clipboard.as_mut().unwrap().close(slot);
                self.notify_clipboard_closed(closed);
            }
            GraphicsNode::ClipboardViewerEdit(index) => self.viewers.close(index),
            GraphicsNode::SentCall(slot) => {
                if let Some((caller, token, target)) = self.calls.dialog_suspend(slot) {
                    self.windows.resolve_dialog_suspend(caller, token, target, false);
                }
                if let Some(clipboard) = self.clipboard.as_mut() {
                    clipboard.cancel_call(slot);
                }
                self.calls.close(slot);
            }
            GraphicsNode::WindowRead(id) => self.windows.cancel_reservation(id),
            GraphicsNode::FindWindowOpen(slot) => self.window_find.close(slot),
            GraphicsNode::SystemMenuOrderWriter { reply: Some(slot), .. } => {
                self.system_menu_uploads[slot as usize] = None;
                self.exchange_replies[slot as usize] = ExchangeReply::Free;
            }
            GraphicsNode::InputOwnerExchange { slot, .. } | GraphicsNode::SystemModalExchange { slot, .. } => {
                self.exchange_replies[slot as usize] = ExchangeReply::Free;
            }
            GraphicsNode::TimerUpdate { reply: Some(slot), .. } => {
                self.timer_replies[slot as usize] = TimerReply::Free;
            }
            _ => (),
        }
    }

    fn stat_fs(&mut self, _: Self::Node) -> Result<super::StatFs, u32> {
        let mut children = 0;
        self.visit_directory(GraphicsNode::Standard(DeviceNode::Root), 0, |_| {
            children += 1;
            true
        })?;
        Ok(super::devices::device_statistics(children))
    }

    fn visit_directory(
        &mut self,
        node: Self::Node,
        offset: u64,
        mut visit: impl FnMut(DirectoryEntry<'_>) -> bool,
    ) -> Result<(), u32> {
        if matches!(node, GraphicsNode::GreSegments | GraphicsNode::SystemMenuTrees | GraphicsNode::PmWindowDcs { .. }) {
            return Ok(());
        }
        if node == GraphicsNode::FontReferences {
            let fonts = self.gpi_fonts.as_ref().ok_or(ENOENT)?;
            for id in fonts.modules().filter(|&id| u64::from(id) > offset) {
                let mut name = [0; 10];
                let mut first = name.len();
                let mut number = id;
                while number != 0 {
                    first -= 1;
                    name[first] = b'0' + (number % 10) as u8;
                    number /= 10;
                }
                if !visit(DirectoryEntry {
                    qid: self.qid(GraphicsNode::FontReference(id)),
                    next: u64::from(id),
                    kind: DT_CHR,
                    name: &name[first..],
                }) {
                    break;
                }
            }
            return Ok(());
        }
        if node != GraphicsNode::Standard(DeviceNode::Root) {
            return match node {
                GraphicsNode::Standard(node) => self.standard.visit_directory(node, offset, visit),
                _ => Err(ENOTDIR),
            };
        }
        let entries: &[Option<(GraphicsNode, &[u8])>] = &[
            Some((GraphicsNode::Control, b"hgcctl")),
            Some((GraphicsNode::GreSession, b"gresession")),
            self.gre_segments.as_ref().map(|_| (GraphicsNode::GreSegmentControl, b"gresegctl".as_slice())),
            self.gre_segments.as_ref().map(|_| (GraphicsNode::GreSegments, b"gresegs".as_slice())),
            self.standard.video_buffers.as_ref().map(|_| (GraphicsNode::SysmemControl(crate::sysmem::HGC_SCANOUT), b"sysmem-hgc".as_slice())),
            self.color.as_ref().map(|_| (GraphicsNode::SysmemControl(crate::sysmem::GPU_SCANOUT), b"sysmem-gpu".as_slice())),
            self.fonts
                .as_ref()
                .map(|_| (GraphicsNode::FontCatalog { os2: false }, b"gdifonts".as_slice())),
            self.fonts
                .as_ref()
                .map(|_| (GraphicsNode::FontControl { os2: false }, b"gdifontctl".as_slice())),
            self.gpi_fonts
                .as_ref()
                .map(|_| (GraphicsNode::FontCatalog { os2: true }, b"gpifonts".as_slice())),
            self.gpi_fonts
                .as_ref()
                .map(|_| (GraphicsNode::FontControl { os2: true }, b"gpifontctl".as_slice())),
            self.gpi_fonts.as_ref().map(|_| (GraphicsNode::FontReferences, b"gpifontref".as_slice())),
            self.parallel
                .as_ref()
                .map(|_| (GraphicsNode::Printer, b"lpt1".as_slice())),
            self.messages
                .as_ref()
                .map(|_| (GraphicsNode::MessageControl, b"usermsg".as_slice())),
            self.clipboard
                .as_ref()
                .map(|_| (GraphicsNode::Clipboard(false), b"userclipboard".as_slice())),
            self.clipboard
                .as_ref()
                .map(|_| (GraphicsNode::Clipboard(true), b"userclipopen".as_slice())),
            self.clipboard.as_ref().map(|_| (GraphicsNode::PmClipboard, b"pmclipboard".as_slice())),
            self.clipboard
                .as_ref()
                .map(|_| (GraphicsNode::ClipboardInfo, b"userclipinfo".as_slice())),
            self.clipboard
                .as_ref()
                .map(|_| (GraphicsNode::ClipboardViewer, b"userclipview".as_slice())),
            Some((GraphicsNode::WindowIdentity, b"userwindow")),
            Some((GraphicsNode::TopLevelWindows, b"usertoplevel")),
            Some((GraphicsNode::LayoutCounts, b"userlayout")),
            Some((GraphicsNode::SystemMenuFlags, b"usermenuflags")),
            Some((GraphicsNode::SystemMenuItems, b"usermenuitems")),
            Some((GraphicsNode::SystemMenuCommands, b"usermenucommands")),
            Some((GraphicsNode::SystemMenuOrder(false), b"usermenutoporder")),
            Some((GraphicsNode::SystemMenuOrder(true), b"usermenuchildorder")),
            Some((GraphicsNode::SystemMenuTrees, b"usermenutrees")),
            Some((GraphicsNode::WindowFocus, b"userfocus")),
            Some((GraphicsNode::WindowSystemModal, b"usersysmodal")),
            Some((GraphicsNode::DoubleClickTime, b"userdblclick")),
            Some((GraphicsNode::MouseSwap, b"usermouseswap")),
            Some((GraphicsNode::CaretBlinkTime, b"usercaretblink")),
            Some((GraphicsNode::WindowCaret, b"usercaret")),
            self.timer_clock.map(|_| (GraphicsNode::UserTimer, b"usertimer".as_slice())),
            self.timer_clock.map(|_| (GraphicsNode::TimerControl, b"usertimerctl".as_slice())),
            Some((GraphicsNode::WindowCapture, b"usercapture")),
            Some((GraphicsNode::FindWindow, b"userfind")),
            Some((GraphicsNode::UserEvent, b"userevent")),
            Some((GraphicsNode::PmQueue, b"pmqueue")),
            Some((GraphicsNode::PmSend, b"pmsend")),
            Some((GraphicsNode::PmWindowDcs { cached: false }, b"pmwindowdc")),
            Some((GraphicsNode::PmWindowDcs { cached: true }, b"pmwindowps")),
            Some((GraphicsNode::UserKeyboard, b"userkbd")),
            Some((GraphicsNode::UserKeyboardState, b"userkbdstate")),
            Some((GraphicsNode::UserInput, b"userinput")),
            Some((GraphicsNode::UserPointer, b"userpointer")),
            Some((GraphicsNode::UserSend, b"usersend")),
            self.speaker.map(|_| (GraphicsNode::Speaker, b"speaker".as_slice())),
            self.input_events.map(|_| (GraphicsNode::VirtioInput, b"input0".as_slice())),
            self.audio_output.map(|_| (GraphicsNode::Audio, b"audio".as_slice())),
            self.parallel.as_ref().map(|_| (GraphicsNode::PrinterControl(None), b"lpt1ctl".as_slice())),
        ];
        let standard = self.standard.children()
            .map(|node| (GraphicsNode::Standard(node), node.name()));
        let max_offset = (entries.len() + self.standard.children().count()) as u64;
        for (index, (node, name)) in entries
            .iter()
            .copied()
            .flatten()
            .chain(standard)
            .enumerate()
            .skip(offset.min(max_offset) as usize)
        {
            if !visit(DirectoryEntry {
                qid: self.qid(node),
                next: index as u64 + 1,
                kind: if self.qid(node).kind == 0x80 { crate::dirent::DT_DIR } else { DT_CHR },
                name,
            }) {
                break;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    extern crate std;

    use crate::EPERM;
    use super::*;
    use crate::ninep::{Client, Session, Walk};
    use core::cell::Cell;
    use self::std::vec::Vec;

    struct Probe<'a> {
        visible: &'a Cell<(u8, u8)>,
        enabled: &'a Cell<bool>,
        graphics: bool,
        staging: [u8; HGC_FRAME_BYTES],
    }

    #[test]
    fn pm_color_moves_the_front_layer_and_restores_primary_before_hiding() {
        use crate::sysmem;
        use std::{boxed::Box, cell::RefCell};

        #[derive(Debug, PartialEq, Eq)]
        enum Update {
            Primary([u32; 4]),
            Upload([i32; 2]),
            Move([i32; 2]),
            Hide,
        }
        struct Sink<'a>(&'a RefCell<Vec<Update>>);
        impl ColorScanout for Sink<'_> {
            fn supports_overlay_move(&self) -> bool { true }
            fn present(&mut self, _: sysmem::Layout, rect: [u32; 4]) -> Result<(), u32> {
                self.0.borrow_mut().push(Update::Primary(rect));
                Ok(())
            }
            fn overlay(
                &mut self, plane: u32, source: Option<(&crate::SharedRam, sysmem::Layout, u32)>,
                _: [u32; 4], origin: [i32; 2], _: [u32; 2], _: u8,
            ) -> Result<(), u32> {
                assert_eq!(plane, 0);
                let event = if let Some((ram, layout, 0)) = source {
                    let mut pixels = [0; 32];
                    ram.read(0, &mut pixels);
                    assert_eq!((layout.width, layout.height), (8, 1));
                    assert_eq!(pixels, [255, 255, 255, 0].repeat(8).as_slice());
                    Update::Upload(origin)
                } else {
                    assert!(source.is_none());
                    Update::Hide
                };
                self.0.borrow_mut().push(event);
                Ok(())
            }
            fn move_overlay(&mut self, plane: u32, origin: [i32; 2]) -> Result<(), u32> {
                assert_eq!(plane, 0);
                self.0.borrow_mut().push(Update::Move(origin));
                Ok(())
            }
            fn release(&mut self) {}
        }

        const OWNER: u32 = 10;
        let visible = Cell::new((0, 0));
        let enabled = Cell::new(true);
        let updates = RefCell::new(Vec::new());
        let mut sink = Sink(&updates);
        let mut layers = Box::new(ChildLayers::new());
        let mut export = GraphicsExport::new(Probe {
            visible: &visible, enabled: &enabled, graphics: true, staging: [0; HGC_FRAME_BYTES],
        }, || Ok(0)).with_sysmem(crate::SharedRam::allocate).with_child_layers(&mut layers);
        export.attach_color(&mut sink, crate::SharedRam::allocate);
        export.pm_initialized = true;
        export.present_pm_color().unwrap();
        updates.borrow_mut().clear();

        let node = export.walk(GraphicsNode::Standard(DeviceNode::Root), b"pmqueue").unwrap();
        let queue = export.open_io(node, O_RDWR, OWNER).unwrap();
        export.write(queue, 0, &pm_queue::bind(5, 2)).unwrap();
        export.read(queue, 0, &mut [0; 4]).unwrap();
        export.write(queue, 0, &pm_queue::window_request(0, 0, pm_queue::CREATE_WINDOW, 1)).unwrap();
        let mut reply = [0; 4];
        export.read(queue, 0, &mut reply).unwrap();
        let window = u32::from_le_bytes(reply);
        let position = |x| {
            let mut request = [0; 32];
            sysmem::encode(&mut request, &[1, pm_queue::POSITION_WINDOW, window, x,
                HGC_HEIGHT as u32 - 1, 8, 1, 3]);
            request
        };
        export.write(queue, 0, &position(0)).unwrap();
        let control = export.open_io(GraphicsNode::Standard(DeviceNode::SysmemControl), O_RDWR, OWNER).unwrap();
        let mut request = [0; sysmem::CREATE_BYTES];
        request[0] = sysmem::CREATE;
        sysmem::encode(&mut request[1..], &[0, 8, 8, 1, 1, 1, 1, sysmem::MONO1, 1]);
        export.write(control, 0, &request).unwrap();
        let mut info = [0; sysmem::INFO_BYTES];
        export.read(control, sysmem::CREATE_BYTES as u64, &mut info).unwrap();
        let [id, ..] = sysmem::words::<9>(&info).unwrap();
        let buffer = export.open_io(GraphicsNode::Standard(DeviceNode::SysmemBuffer(id)), O_RDWR, OWNER).unwrap();
        export.write(buffer, 0, &[0xff]).unwrap();
        let mut present = [0; 21];
        present[0] = sysmem::PRESENT_LAYER;
        sysmem::encode(&mut present[1..], &[window, 0, 0, 8, 1]);
        export.write(control, (sysmem::CREATE_BYTES + sysmem::INFO_BYTES) as u64, &present).unwrap();
        export.present_pm_color().unwrap();
        assert_eq!(*updates.borrow(), [Update::Upload([0, 0])]);
        updates.borrow_mut().clear();

        export.write(queue, 0, &position(8)).unwrap();
        export.present_pm_color().unwrap();
        assert_eq!(*updates.borrow(), [Update::Move([8, 0])]);
        updates.borrow_mut().clear();

        let caret = Rect::new(8, HGC_HEIGHT as i32 - 1, 16, HGC_HEIGHT as i32);
        export.pm_cursor_clip = dcpu32_gdi::Region::rectangle(caret);
        export.pm_cursor_overlay = Some((caret, 0));
        export.present_pm_color().unwrap();
        assert_eq!(*updates.borrow(), [Update::Primary([8, 0, 8, 1]), Update::Hide]);
        assert_eq!(export.pm_color.as_ref().unwrap().previous[1], 0xff);
    }

    #[test]
    fn sysmem_gpu_authorizes_one_lease_and_checks_damage_before_publication() {
        use crate::sysmem;
        struct Sink<'a>(&'a Cell<Option<[u32; 4]>>);
        impl ColorScanout for Sink<'_> {
            fn present(&mut self, _: sysmem::Layout, rect: [u32; 4]) -> Result<(), u32> {
                self.0.set(Some(rect));
                Ok(())
            }
            fn release(&mut self) { self.0.set(None); }
        }
        let visible = Cell::new((0, 0));
        let enabled = Cell::new(true);
        let damage = Cell::new(None);
        let mut sink = Sink(&damage);
        let mut export = GraphicsExport::new(Probe {
            visible: &visible, enabled: &enabled, graphics: false, staging: [0; HGC_FRAME_BYTES],
        }, || Ok(0)).with_sysmem(crate::SharedRam::allocate);
        let root = GraphicsNode::Standard(DeviceNode::Root);
        assert_eq!(export.walk(root, b"sysmem-gpu").err(), Some(ENOENT));
        export.attach_color(&mut sink, crate::SharedRam::allocate);
        let endpoint = export.walk(root, b"sysmem-gpu").unwrap();
        let lease = export.open_io(endpoint, O_RDWR, 7).unwrap();
        assert_eq!(export.open_io(endpoint, O_RDWR, 8).err(), Some(EBUSY));
        let mut create = [0; sysmem::CREATE_BYTES];
        create[0] = sysmem::CREATE;
        sysmem::encode(&mut create[1..], &[sysmem::GPU_SCANOUT, 2560, 2560, 1440, 1440, 1, 1, sysmem::XRGB8888, 1]);
        assert_eq!(export.write(lease, 0, &create), Ok(create.len()));
        let mut packet = [0; 21];
        packet[0] = sysmem::PRESENT_RECT;
        let offset = (sysmem::CREATE_BYTES + sysmem::INFO_BYTES) as u64;
        for (fields, result) in [
            ([0, 2559, 1439, 2, 1], Err(EINVAL)),
            ([0, u32::MAX, 0, 1, 1], Err(EINVAL)),
            ([1, 0, 0, 1, 1], Err(EBADF)),
            ([0, 2559, 1439, 1, 1], Ok(packet.len())),
        ] {
            sysmem::encode(&mut packet[1..], &fields);
            assert_eq!(export.write(lease, offset, &packet), result);
            if result.is_err() { assert!(damage.get().is_none()); }
        }
        assert_eq!(damage.get(), Some([2559, 1439, 1, 1]));
        export.close(lease);
        assert_eq!(damage.get(), None);
        assert!(export.open_io(endpoint, O_RDWR, 8).is_ok());
    }

    #[test]
    fn sysmem_presents_the_selected_buffer_after_checking_owner_and_index() {
        use crate::sysmem;
        const OWNER: u32 = 7;
        let visible = Cell::new((0, 0));
        let enabled = Cell::new(true);
        let mut export = GraphicsExport::new(Probe {
            visible: &visible, enabled: &enabled, graphics: true, staging: [0; HGC_FRAME_BYTES],
        }, || Ok(0)).with_sysmem(crate::SharedRam::allocate);
        let root = GraphicsNode::Standard(DeviceNode::Root);
        assert_eq!(export.walk(root, b"hgc").err(), Some(ENOENT));
        assert_eq!(export.walk(root, b"userlayer").err(), Some(ENOENT));
        let control = export.walk(root, b"sysmem-hgc").unwrap();
        let control = export.open_io(control, O_RDWR, OWNER).unwrap();
        let endpoint = export.walk(root, b"sysmem-hgc").unwrap();
        assert_eq!(export.open_io(endpoint, O_RDWR, OWNER + 1).err(), Some(EBUSY));
        let mut request = [0; sysmem::CREATE_BYTES];
        request[0] = sysmem::CREATE;
        sysmem::encode(&mut request[1..], &[sysmem::HGC_SCANOUT, 720, 720, 348, 348, 2, 2, sysmem::MONO1, 1]);
        assert_eq!(export.write(control, 0, &request), Ok(request.len()));
        let mut info = [0; sysmem::INFO_BYTES];
        assert_eq!(export.read(control, request.len() as u64, &mut info), Ok(info.len()));
        let [id, _, _, _, _, _, _, pitch, _] = sysmem::words(&info).unwrap();
        let dir = export.walk(root, b"sysmem-buffers").unwrap();
        let name = std::format!("{id}");
        let buffer = export.walk(dir, name.as_bytes()).unwrap();
        assert_eq!(export.open_io(buffer, O_RDWR, OWNER + 1).err(), Some(EACCES));
        let buffer = export.open_io(buffer, O_RDWR, OWNER).unwrap();
        assert_eq!(export.write(buffer, u64::from(pitch), &[128]), Ok(1));
        assert_eq!(export.write(buffer, u64::from(pitch) + HGC_FRAME_BYTES as u64 - 1, &[1]), Ok(1));
        let offset = (request.len() + info.len()) as u64;
        assert_eq!(export.write(control, offset, &[sysmem::PRESENT, 2, 0, 0, 0]), Err(EBADF));
        assert_eq!(visible.get(), (0, 0));
        assert_eq!(export.write(control, offset, &[sysmem::PRESENT, 1, 0, 0, 0]), Ok(5));
        assert_eq!(visible.get(), (128, 1));
        export.close(buffer);
        export.close(control);
    }

    #[test]
    fn pm_pointer_position_uses_the_desktop_and_shared_screen_coordinates() {
        let visible = Cell::new((0, 0));
        let enabled = Cell::new(false);
        let mut export = GraphicsExport::new(Probe {
            visible: &visible, enabled: &enabled, graphics: true, staging: [0; HGC_FRAME_BYTES],
        }, || Ok(42));
        let node = export.walk(GraphicsNode::Standard(DeviceNode::Root), b"pmqueue").unwrap();
        let fd = export.open_io(node, O_RDWR, 10).unwrap();
        let mut reply = [0; 8];
        for (x, y, expected) in [(11_i16, 17_i16, [11, 17]), (i16::MIN, i16::MIN, [0, 0]),
            (i16::MAX, i16::MAX, [HGC_WIDTH as u32 - 1, HGC_HEIGHT as u32 - 1])]
        {
            let set = pm_queue::window_request(x as u16, y as u16, pm_queue::SET_POINTER_POS, 1);
            assert_eq!(export.write(fd, 0, &set), Ok(set.len()));
            assert_eq!(export.read(fd, 0, &mut reply[..4]), Ok(4));
            assert_eq!(&reply[..4], &1u32.to_le_bytes());
            let get = pm_queue::window_request(0, 0, pm_queue::QUERY_POINTER_POS, 1);
            assert_eq!(export.write(fd, 0, &get), Ok(get.len()));
            assert_eq!(export.read(fd, 0, &mut reply), Ok(8));
            let [x, y] = reply.as_chunks::<4>().0 else { unreachable!() };
            assert_eq!([u32::from_le_bytes(*x), u32::from_le_bytes(*y)], expected);
            assert_eq!(export.pointer, [expected[0] as i32, HGC_HEIGHT as i32 - 1 - expected[1] as i32]);
        }
        assert_eq!(export.write(fd, 0, &pm_queue::window_request(0, 0, pm_queue::QUERY_POINTER_POS, 0)), Err(EINVAL));
        assert_eq!(export.write(fd, 0, &pm_queue::window_request(0, 0, pm_queue::SET_POINTER_POS, pm_queue::HWND_OBJECT)), Err(EINVAL));
    }

    #[test]
    fn pm_pointer_selection_keeps_a_desktop_copy_and_qualifies_process_handles() {
        use pm_queue::pointer::{PointerShape, POINTER_SHAPE_BYTES, SHARED_POINTER, SYSTEM_POINTER};
        let visible = Cell::new((0, 0));
        let enabled = Cell::new(true);
        let mut export = GraphicsExport::new(Probe {
            visible: &visible, enabled: &enabled, graphics: true, staging: [0; HGC_FRAME_BYTES],
        }, || Ok(42));
        fn request<D: FrameSink, const N: usize>(export: &mut GraphicsExport<'_, D>, owner: u32,
            bytes: &[u8]) -> Result<[u8; N], u32>
        {
            let fd = export.open_io(GraphicsNode::PmSend, O_RDWR, owner)?;
            let result = export.write(fd, 0, bytes).and_then(|_| {
                let mut reply = [0; N];
                assert_eq!(export.read(fd, 0, &mut reply), Ok(N));
                assert_eq!(reply[..4], [0; 4]);
                Ok(reply)
            });
            export.close(fd);
            result
        }
        let get = pm_queue::window_relation(pm_queue::QUERY_POINTER, 1, 0);
        let query = |export: &mut GraphicsExport<'_, Probe<'_>>, owner| {
            let result = request::<_, 8>(export, owner, &get).unwrap();
            u32::from_le_bytes(result[4..8].try_into().unwrap())
        };
        assert_eq!(query(&mut export, 10), SYSTEM_POINTER | 1);
        let mut device_shape = PointerShape::system(2).unwrap();
        device_shape.hotspot = [-7, 9];
        let engine = PointerShape::engine_request(Some(device_shape));
        assert!(request::<_, 8>(&mut export, 10, &engine).is_ok());
        assert!(export.pm_pointer.shape() == Some(device_shape));
        assert_eq!(query(&mut export, 10), SYSTEM_POINTER | 1);
        let mut malformed = engine;
        malformed[0] = 0;
        assert_eq!(request::<_, 8>(&mut export, 10, &malformed), Err(EINVAL));
        assert!(export.pm_pointer.shape() == Some(device_shape));
        assert!(request::<_, 8>(&mut export, 10, &PointerShape::engine_request(None)).is_ok());
        assert!(export.pm_pointer.shape().is_none());
        assert_eq!(query(&mut export, 10), SYSTEM_POINTER | 1);
        let restore = pm_queue::window_relation(pm_queue::SET_POINTER, 1, SYSTEM_POINTER | 1);
        assert!(request::<_, 8>(&mut export, 10, &restore).is_ok());
        assert!(export.pm_pointer.shape() == PointerShape::system(1));
        let mut shape = PointerShape::system(2).unwrap();
        shape.hotspot = [-3, 5];
        let upload = shape.set_request(1, 7);
        assert!(request::<_, 8>(&mut export, 10, &upload).is_ok());
        assert_eq!(query(&mut export, 10), 7);
        let shared = query(&mut export, 20);
        assert_eq!(shared & SHARED_POINTER, SHARED_POINTER);
        assert!(request::<_, 8>(&mut export, 10, &upload).is_ok());
        assert_eq!(query(&mut export, 20), shared);
        let foreign = pm_queue::window_relation(pm_queue::QUERY_POINTER_SHAPE, 1, 7);
        assert_eq!(request::<_, 8>(&mut export, 20, &foreign), Err(ENOENT));
        let read_shape = pm_queue::window_relation(pm_queue::QUERY_POINTER_SHAPE, 1, shared);
        let mut copied = request::<_, {8 + POINTER_SHAPE_BYTES}>(&mut export, 20, &read_shape).unwrap();
        assert!(PointerShape::decode(copied[8..].try_into().unwrap()) == Some(shape));
        let alias = pm_queue::window_relation(pm_queue::SET_POINTER, 1, shared);
        assert!(request::<_, 8>(&mut export, 10, &alias).is_ok());
        assert_eq!(query(&mut export, 10), 7);
        export.reset_process(10);
        assert_eq!(query(&mut export, 10), shared);
        copied = request::<_, {8 + POINTER_SHAPE_BYTES}>(&mut export, 10, &read_shape).unwrap();
        assert!(PointerShape::decode(copied[8..].try_into().unwrap()) == Some(shape));
        let clear = pm_queue::window_relation(pm_queue::SET_POINTER, 1, 0);
        assert!(request::<_, 8>(&mut export, 20, &clear).is_ok());
        assert_eq!(query(&mut export, 20), 0);
        assert_eq!(request::<_, 8>(&mut export, 20, &read_shape), Err(ENOENT));
        let reselect = pm_queue::window_relation(pm_queue::SET_POINTER, 1, shared);
        assert_eq!(request::<_, 8>(&mut export, 20, &reselect), Err(EINVAL));
    }

    #[test]
    fn pm_pointer_visibility_is_shared_and_restores_clipped_pixels() {
        let visible = Cell::new((0, 0));
        let enabled = Cell::new(true);
        let mut export = GraphicsExport::new(Probe {
            visible: &visible, enabled: &enabled, graphics: true, staging: [0x55; HGC_FRAME_BYTES],
        }, || Ok(42));
        fn change<D: FrameSink>(export: &mut GraphicsExport<'_, D>, process: u32, show: u32) -> u32 {
            let fd = export.open_io(GraphicsNode::PmSend, O_RDWR, process).unwrap();
            let request = pm_queue::window_relation(pm_queue::SHOW_POINTER, 1, show);
            assert_eq!(export.write(fd, 0, &request), Ok(request.len()));
            let mut answer = [0; 8];
            assert_eq!(export.read(fd, 0, &mut answer), Ok(8));
            assert_eq!(answer[..4], [0; 4]);
            export.close(fd);
            u32::from_le_bytes(answer[4..].try_into().unwrap())
        }
        assert_eq!(export.pm_sys_value(44), 1);
        assert_eq!(change(&mut export, 10, 1), 1);
        assert_eq!(change(&mut export, 20, 1), 0);
        assert_eq!(export.pm_sys_value(44), 0);
        export.pointer = [0, HGC_HEIGHT as i32 - 1];
        export.compose_pm_cursor_overlay();
        assert!(export.display.staging.iter().any(|&byte| byte != 0x55));
        export.erase_pm_cursor_overlay();
        assert!(export.display.staging.iter().all(|&byte| byte == 0x55));
        assert_eq!(change(&mut export, 20, 0), 1);
        assert_eq!(export.pm_sys_value(44), 1);
        export.compose_pm_cursor_overlay();
        assert!(export.display.staging.iter().all(|&byte| byte == 0x55));
    }

    #[test]
    fn pm_cursor_restores_pels_on_hide_paint_blink_and_teardown() {
        use core::sync::atomic::{AtomicU64, Ordering};
        static NOW: AtomicU64 = AtomicU64::new(1_000);
        let visible = Cell::new((0, 0));
        let enabled = Cell::new(true);
        let mut export = GraphicsExport::new(Probe {
            visible: &visible, enabled: &enabled, graphics: true, staging: [0; HGC_FRAME_BYTES],
        }, || Ok(NOW.load(Ordering::Relaxed)));
        let owner = export.open_io(GraphicsNode::PmQueue, O_RDWR, 10).unwrap();
        export.write(owner, 0, &pm_queue::bind(5, 2)).unwrap();
        let mut queue = [0; 4];
        export.read(owner, 0, &mut queue).unwrap();
        let queue = u32::from_le_bytes(queue);
        let window = export.windows.reserve_pm(10, queue, 1, 0).unwrap();
        export.windows.position_pm(window, [4, 2, 20, 20], true, true, 0).unwrap();
        let create = [pm_queue::CREATE_CURSOR, window, 0, 0, 4, 3, cursor::FRAME | cursor::FLASH,
            1, 0, 0, 3, 3].map(u32::to_le_bytes).concat();
        assert_eq!(export.write(owner, 0, &create), Ok(create.len()));
        assert_eq!(export.pm_sys_value(45), 1);
        let show = pm_queue::window_request(1, 0, pm_queue::SHOW_CURSOR, window);
        assert_eq!(export.write(owner, 0, &show), Ok(show.len()));
        assert!(export.write(owner, 0, &show).is_err());
        let scanline = HGC_HEIGHT - 3;
        let mut row = [0; HGC_STRIDE];
        row[0] = 0xa0;
        export.display.write_visible_row(scanline, &row);
        export.compose_pm_cursor_overlay();
        export.display.read_visible_row(scanline, &mut row);
        assert_eq!(row[0], 0xae);
        assert_eq!(export.pm_cursor_deadline(), Some(501_000));
        export.erase_pm_cursor_overlay();
        let guard = export.open_io(GraphicsNode::PmQueue, O_RDWR, 10).unwrap();
        let suppress = pm_queue::window_relation(pm_queue::SUPPRESS_PAINT_CURSOR, window, queue);
        assert_eq!(export.write(guard, 0, &suppress), Ok(suppress.len()));
        export.compose_pm_cursor_overlay();
        export.display.read_visible_row(scanline, &mut row);
        assert_eq!(row[0], 0xa0);
        assert_eq!(export.pm_sys_value(45), 0);
        export.close(guard);
        export.compose_pm_cursor_overlay();
        export.display.read_visible_row(scanline, &mut row);
        assert_eq!(row[0], 0xae);
        export.erase_pm_cursor_overlay();
        NOW.store(501_000, Ordering::Relaxed);
        export.compose_pm_cursor_overlay();
        export.display.read_visible_row(scanline, &mut row);
        assert_eq!(row[0], 0xa0);
        assert_eq!(export.pm_cursor_deadline(), Some(1_001_000));
        export.close(owner);
        assert!(export.pm_cursor.shape().is_none());
    }

    #[test]
    fn pm_desktop_layers_follow_window_geometry_and_queue_lifetime() {
        use crate::sysmem;
        let visible = Cell::new((0, 0));
        let enabled = Cell::new(true);
        let mut layers = std::boxed::Box::new(ChildLayers::new());
        let mut export = GraphicsExport::new(Probe {
            visible: &visible, enabled: &enabled, graphics: true, staging: [0; HGC_FRAME_BYTES],
        }, || Ok(0)).with_sysmem(crate::SharedRam::allocate).with_child_layers(&mut layers);
        let node = export.walk(GraphicsNode::Standard(DeviceNode::Root), b"pmqueue").unwrap();
        let queue = export.open_io(node, O_RDWR, 10).unwrap();
        export.write(queue, 0, &pm_queue::bind(5, 2)).unwrap();
        export.read(queue, 0, &mut [0; 4]).unwrap();
        let mut create_window = |parent| {
            let create = pm_queue::window_request(0, 0, pm_queue::CREATE_WINDOW, parent);
            export.write(queue, 0, &create).unwrap();
            let mut reply = [0; 4];
            export.read(queue, 0, &mut reply).unwrap();
            u32::from_le_bytes(reply)
        };
        let back = create_window(1);
        let front = create_window(1);
        let child = create_window(front);
        let grandchild = create_window(child);
        let position = |hwnd, x: i32, flags, behind| {
            let mut request = [0; 32];
            let y = if hwnd == child || hwnd == grandchild { 0 } else { HGC_HEIGHT as u32 - 1 };
            sysmem::encode(&mut request, &[flags, pm_queue::POSITION_WINDOW, hwnd, x as u32,
                y, 8, 1, behind]);
            request
        };
        export.write(queue, 0, &position(back, 0, 1, 3)).unwrap();
        export.write(queue, 0, &position(front, 0, 1, 3)).unwrap();
        export.write(queue, 0, &position(child, -2, 1, 3)).unwrap();
        export.write(queue, 0, &position(grandchild, 2, 1, 3)).unwrap();
        let hit = |export: &mut GraphicsExport<'_, _>, window, point, descendants| {
            let request = pm_queue::window_from_point(window, point, descendants, false);
            assert_eq!(export.write(queue, 0, &request), Ok(20));
            let mut reply = [0; 4];
            assert_eq!(export.read(queue, 0, &mut reply), Ok(4));
            u32::from_le_bytes(reply)
        };
        assert_eq!(hit(&mut export, front, [0, 0], false), child);
        assert_eq!(hit(&mut export, front, [0, 0], true), grandchild);
        assert_eq!(hit(&mut export, 1, [0, HGC_HEIGHT as i32 - 1], true), grandchild);
        let offset = pm_queue::window_relation(pm_queue::MAP_OFFSET, grandchild, 1);
        assert_eq!(export.write(queue, 0, &offset), Ok(12));
        assert_eq!(export.stat_open(node, queue).unwrap().st_size, 8);
        let mut reply = [0; 8];
        assert_eq!(export.read(queue, 0, &mut reply), Ok(8));
        assert_eq!(sysmem::words::<2>(&reply).unwrap(), [0, HGC_HEIGHT as u32 - 1]);
        let damage = pm_queue::invalidate(front, Some([1, 0, 3, 1]), true);
        export.write(queue, 0, &damage).unwrap();
        let query_damage = |export: &mut GraphicsExport<'_, _>, window| {
            let query = pm_queue::window_request(0, 0, pm_queue::QUERY_DAMAGE, window);
            export.write(queue, 0, &query).unwrap();
            let mut reply = [0; 16];
            assert_eq!(export.read(queue, 0, &mut reply), Ok(16));
            sysmem::words::<4>(&reply).unwrap()
        };
        assert_eq!(query_damage(&mut export, child), [3, 0, 5, 1]);
        assert_eq!(query_damage(&mut export, grandchild), [1, 0, 3, 1]);
        assert_eq!(query_damage(&mut export, back), [0; 4]);
        let validate = pm_queue::window_request(1, 0, pm_queue::VALIDATE_WINDOW, front);
        export.write(queue, 0, &validate).unwrap();
        assert_eq!(query_damage(&mut export, front), [0; 4]);
        assert_eq!(query_damage(&mut export, child), [0; 4]);
        assert_eq!(query_damage(&mut export, grandchild), [0; 4]);
        export.write(queue, 0, &position(child, -2, 0, 0)).unwrap();
        export.write(queue, 0, &damage).unwrap();
        assert_eq!(query_damage(&mut export, child), [0; 4]);
        assert_eq!(query_damage(&mut export, grandchild), [0; 4]);
        export.write(queue, 0, &validate).unwrap();

        for (hwnd, owner, pixels, result) in [(back, 11, 0x80, Err(EPERM)),
            (back, 10, 0x80, Ok(21)), (front, 10, 0x40, Ok(21)),
            (child, 11, 0x20, Err(EPERM)), (child, 10, 0x20, Ok(21))]
        {
            let control = export.open_io(GraphicsNode::Standard(DeviceNode::SysmemControl), O_RDWR, owner).unwrap();
            let mut request = [0; sysmem::CREATE_BYTES];
            request[0] = sysmem::CREATE;
            sysmem::encode(&mut request[1..], &[0, 8, 8, 1, 1, 1, 1, sysmem::MONO1, 1]);
            export.write(control, 0, &request).unwrap();
            let mut info = [0; sysmem::INFO_BYTES];
            export.read(control, sysmem::CREATE_BYTES as u64, &mut info).unwrap();
            let [id, ..] = sysmem::words::<9>(&info).unwrap();
            let buffer = export.open_io(GraphicsNode::Standard(DeviceNode::SysmemBuffer(id)), O_RDWR, owner).unwrap();
            export.write(buffer, 0, &[pixels]).unwrap();
            let mut present = [0; 21];
            present[0] = sysmem::PRESENT_LAYER;
            sysmem::encode(&mut present[1..], &[hwnd, 0, 0, 8, 1]);
            let offset = (sysmem::CREATE_BYTES + sysmem::INFO_BYTES) as u64;
            assert_eq!(export.write(control, offset, &present), result);
            export.close(buffer);
            export.close(control);
        }
        assert_eq!(visible.get().0, 0x40);

        let cached = export.open_io(GraphicsNode::Standard(DeviceNode::SysmemControl), O_RDWR, 10).unwrap();
        let mut request = [0; sysmem::CREATE_BYTES];
        request[0] = sysmem::CREATE;
        sysmem::encode(&mut request[1..], &[0, 16, 16, 1, 1, 1, 1, sysmem::BYTES, 1]);
        export.write(cached, 0, &request).unwrap();
        let mut info = [0; sysmem::INFO_BYTES];
        export.read(cached, sysmem::CREATE_BYTES as u64, &mut info).unwrap();
        let [id, ..] = sysmem::words::<9>(&info).unwrap();
        let buffer = export.open_io(GraphicsNode::Standard(DeviceNode::SysmemBuffer(id)), O_RDWR, 10).unwrap();
        for (right, bits, expected) in [(3, 0x80, 0x60), (4, 0x00, 0x40)] {
            export.write(buffer, 0, &[bits]).unwrap();
            let mut present = [0; 21];
            present[0] = sysmem::PRESENT_LAYER;
            sysmem::encode(&mut present[1..], &[front, 2, 0, right, 1]);
            assert_eq!(export.write(cached, (sysmem::CREATE_BYTES + sysmem::INFO_BYTES) as u64, &present), Ok(21));
            assert_eq!(visible.get().0, expected);
        }
        export.close(buffer);
        export.close(cached);

        export.write(queue, 0, &position(front, 0, 1, 4)).unwrap();
        assert_eq!(visible.get().0, 0x80);
        export.write(queue, 0, &position(front, -1, 1, 3)).unwrap();
        assert_eq!(visible.get().0, 0x80);
        export.write(queue, 0, &position(front, 1, 1, 0)).unwrap();
        assert_eq!(visible.get().0, 0xa0);
        export.write(queue, 0, &position(child, -2, 1, 0)).unwrap();
        assert_eq!(visible.get().0, 0xc0);
        export.write(queue, 0, &position(front, 3, 1, 0)).unwrap();
        assert_eq!(visible.get().0, 0x90);
        export.write(queue, 0, &position(front, 3, 1, 4)).unwrap();
        assert_eq!(visible.get().0, 0x80);
        assert_eq!(hit(&mut export, 1, [3, HGC_HEIGHT as i32 - 1], true), back);
        export.write(queue, 0, &position(front, 3, 1, 3)).unwrap();
        assert_eq!(visible.get().0, 0x90);
        assert_eq!(hit(&mut export, 1, [3, HGC_HEIGHT as i32 - 1], true), grandchild);
        export.write(queue, 0, &position(front, 1, 0, 0)).unwrap();
        assert_eq!(visible.get().0, 0x80);
        export.write(queue, 0, &position(front, 1, 1, 0)).unwrap();
        export.write(queue, 0, &position(child, 2, 3, 0)).unwrap();
        assert_eq!(query_damage(&mut export, front), [0, 0, 4, 1]);
        assert_eq!(query_damage(&mut export, child), [0, 0, 2, 1]);
        export.write(queue, 0, &validate).unwrap();
        export.write(queue, 0, &position(child, 3, 1, 0)).unwrap();
        assert_eq!(query_damage(&mut export, front), [0; 4]);
        assert_eq!(query_damage(&mut export, child), [0; 4]);
        export.write(queue, 0, &position(child, 3, 2, 0)).unwrap();
        assert_eq!(query_damage(&mut export, front), [3, 0, 8, 1]);
        export.write(queue, 0, &validate).unwrap();
        export.write(queue, 0, &position(child, 3, 1, 0)).unwrap();
        let destroy = pm_queue::window_request(0, 0, pm_queue::DESTROY_WINDOW, child);
        export.write(queue, 0, &destroy).unwrap();
        assert_eq!(query_damage(&mut export, front), [3, 0, 8, 1]);
        export.close(queue);
        assert_eq!(visible.get().0, 0);
    }

    #[test]
    fn sysmem_child_layer_checks_owner_and_reads_its_mask_from_a_second_buffer() {
        use crate::sysmem;
        let visible = Cell::new((0, 0));
        let enabled = Cell::new(true);
        let mut layers = std::boxed::Box::new(ChildLayers::new());
        let mut export = GraphicsExport::new(Probe {
            visible: &visible, enabled: &enabled, graphics: true, staging: [0; HGC_FRAME_BYTES],
        }, || Ok(0)).with_sysmem(crate::SharedRam::allocate).with_child_layers(&mut layers);
        let parent = export.windows.reserve(10).unwrap();
        let child = export.windows.reserve(20).unwrap();
        export.windows.publish(parent).unwrap();
        export.windows.publish(child).unwrap();
        export.windows.set_structural_parent(20, child, (10, parent)).unwrap();
        export.windows.replace_top_level(10, [Ok(TopLevelUpdate {
            id: parent, group: 0, raise: false, labels: None, tile_origin: None,
            pointer_bounds: Some([0, 0, 8, 8]),
        })].into_iter()).unwrap();

        let screen = export.open_io(GraphicsNode::SysmemControl(crate::sysmem::HGC_SCANOUT), O_RDWR, 10).unwrap();
        let mut request = [0; sysmem::CREATE_BYTES];
        request[0] = sysmem::CREATE;
        sysmem::encode(&mut request[1..], &[sysmem::HGC_SCANOUT, 720, 720, 348, 348, 1, 1, sysmem::MONO1, 1]);
        export.write(screen, 0, &request).unwrap();
        let offset = (sysmem::CREATE_BYTES + sysmem::INFO_BYTES) as u64;
        export.write(screen, offset, &[sysmem::PRESENT, 0, 0, 0, 0]).unwrap();

        let mut packet = [0; 25];
        packet[0] = sysmem::PRESENT_LAYER;
        sysmem::encode(&mut packet[1..], &[child, 0, 0, 8, 1, 1]);
        for owner in [10, 20] {
            let control = export.open_io(GraphicsNode::Standard(DeviceNode::SysmemControl), O_RDWR, owner).unwrap();
            sysmem::encode(&mut request[1..], &[0, 8, 8, 1, 1, 2, 2, sysmem::MONO1, 1]);
            export.write(control, 0, &request).unwrap();
            let mut info = [0; sysmem::INFO_BYTES];
            export.read(control, sysmem::CREATE_BYTES as u64, &mut info).unwrap();
            let [id, _, _, _, _, _, _, pitch, _] = sysmem::words(&info).unwrap();
            let buffer = export.open_io(GraphicsNode::Standard(DeviceNode::SysmemBuffer(id)), O_RDWR, owner).unwrap();
            export.write(buffer, 0, &[0xff]).unwrap();
            export.write(buffer, u64::from(pitch), &[0x80]).unwrap();
            assert_eq!(visible.get().0, 0);
            assert_eq!(export.write(control, offset, &packet),
                if owner == 20 { Ok(packet.len()) } else { Err(EPERM) });
            export.close(buffer);
            export.close(control);
        }
        assert_eq!(visible.get().0, 0x80);
        export.close(screen);
    }

    impl FrameSink for Probe<'_> {
        fn stage(&mut self, offset: usize, bytes: &[u8]) {
            self.staging[offset..offset + bytes.len()].copy_from_slice(bytes);
        }

        fn read_visible_row(&self, y: usize, row: &mut [u8; HGC_STRIDE]) {
            let start = y * HGC_STRIDE;
            row.copy_from_slice(&self.staging[start..start + HGC_STRIDE]);
        }

        fn write_visible_row(&mut self, y: usize, row: &[u8; HGC_STRIDE]) {
            self.stage(y * HGC_STRIDE, row);
            self.present();
        }

        fn present(&mut self) {
            self.visible
                .set((self.staging[0], self.staging[HGC_FRAME_BYTES - 1]));
        }

        fn set_output_enabled(&mut self, enabled: bool) {
            self.enabled.set(enabled);
        }

        fn graphics_mode(&self) -> bool {
            self.graphics
        }

        fn set_graphics_mode(&mut self, graphics: bool) {
            self.graphics = graphics;
            self.enabled.set(true);
        }
    }

    #[test]
    fn gre_session_reset_invalidates_only_the_owner_and_stale_clunks() {
        let visible = Cell::new((0, 0));
        let enabled = Cell::new(false);
        let mut export = GraphicsExport::new(Probe {
            visible: &visible,
            enabled: &enabled,
            graphics: false,
            staging: [0; HGC_FRAME_BYTES],
        }, || Ok(0));
        let root = GraphicsNode::Standard(DeviceNode::Root);
        let session = export.walk(root, b"gresession").unwrap();
        assert!(matches!(export.open_io(session, O_RDONLY, 7), Err(ENOENT)));
        let mut font_storage = [0; 8];
        let mut export = export.with_gpi_fonts(&mut font_storage);
        assert!(matches!(export.open_io(session, O_RDONLY, 7), Err(ENOENT)));
        let mut export = export.with_gre_segments(|_| Err(crate::ENOMEM));
        assert!(matches!(export.open_io(session, O_RDONLY, 0), Err(EACCES)));
        let first = export.open_io(session, O_RDONLY, 7).unwrap();
        let other = export.open_io(session, O_RDONLY, 8).unwrap();
        export.reset_process(7);
        let replacement = export.open_io(session, O_RDONLY, 7).unwrap();
        export.close(first);
        let mut pid = [0; 4];
        assert_eq!(export.read(first, 0, &mut pid), Err(ENOENT));
        assert_eq!(export.read(replacement, 0, &mut pid), Ok(4));
        assert_eq!(u32::from_le_bytes(pid), 7);
        assert_eq!(export.read(other, 0, &mut pid), Ok(4));
        assert_eq!(u32::from_le_bytes(pid), 8);
        export.close(other);
        assert_eq!(export.read(other, 0, &mut pid), Err(ENOENT));
    }

    #[test]
    fn printer_reset_requires_the_current_writer() {
        let visible = Cell::new((0, 0));
        let enabled = Cell::new(false);
        let mut export = GraphicsExport::new(Probe {
            visible: &visible,
            enabled: &enabled,
            graphics: false,
            staging: [0; HGC_FRAME_BYTES],
        }, || Ok(0)).with_parallel_port(|bytes| Ok(bytes.len()), || {});
        let control = GraphicsNode::PrinterControl(None);
        assert!(matches!(export.open_io(control, O_WRONLY, 7), Err(EPERM)));
        assert!(export.open_io(GraphicsNode::Printer, O_WRONLY, 7).is_ok());
        assert!(matches!(export.open_io(control, O_WRONLY, 8), Err(EPERM)));
        let opened = export.open_io(control, O_WRONLY, 7).unwrap();
        assert_eq!(export.write(opened, 0, b"wrong"), Err(EINVAL));
        assert_eq!(export.write(opened, 0, b"reset"), Ok(5));
        export.close(GraphicsNode::Printer);
        assert!(export.open_io(GraphicsNode::Printer, O_WRONLY, 8).is_ok());
        assert_eq!(export.write(opened, 0, b"reset"), Err(EPERM));
    }

    #[test]
    fn pm_code_page_requests_keep_queue_state_and_process_ownership() {
        let visible = Cell::new((0, 0));
        let enabled = Cell::new(false);
        let mut export = GraphicsExport::new(Probe {
            visible: &visible, enabled: &enabled, graphics: true, staging: [0; HGC_FRAME_BYTES],
        }, || Ok(42_000));
        let mut bind = |pid, tid| {
            let fd = export.open_io(GraphicsNode::PmQueue, O_RDWR, pid).unwrap();
            export.write(fd, 0, &pm_queue::bind(tid, 8)).unwrap();
            let mut field = [0; 4];
            export.read(fd, 0, &mut field).unwrap();
            (fd, u32::from_le_bytes(field))
        };
        let (first, queue) = bind(40, 3);
        let (other, _) = bind(50, 4);
        let current = pm_queue::HMQ_CURRENT;
        let set = |target, page| pm_queue::window_relation(pm_queue::SET_QUEUE_CODE_PAGE, target, page);
        let query = |export: &mut GraphicsExport<'_, Probe<'_>>, fd, target| {
            let request = pm_queue::window_relation(pm_queue::QUERY_QUEUE_CODE_PAGE, target, 0);
            assert_eq!(export.write(fd, 0, &request), Ok(request.len()));
            let mut field = [0; 4];
            assert_eq!(export.read(fd, 0, &mut field), Ok(4));
            u32::from_le_bytes(field)
        };
        assert_eq!(query(&mut export, first, current), 437);
        assert_eq!(export.write(first, 0, &set(current, 850)), Ok(12));
        assert_eq!(query(&mut export, first, current), 850);
        assert_eq!(query(&mut export, other, current), 437);
        assert_eq!(export.write(other, 0, &set(queue, 437)), Err(EPERM));
        assert_eq!(export.write(first, 0, &set(current, 500)), Err(ENOENT));
        assert_eq!(query(&mut export, first, queue), 850);
        let char_message = pm_queue::Message {
            id: u32::from(pm_queue::WM_CHAR), first: 1, second: 0x0010_009b,
            ..pm_queue::Message::default()
        };
        export.post_pm_input_message(queue, char_message).unwrap();
        let get = pm_queue::select(pm_queue::WM_CHAR, pm_queue::WM_CHAR, pm_queue::GET);
        assert_eq!(export.write(first, 0, &get), Ok(get.len()));
        let mut bytes = [0; pm_queue::MESSAGE_BYTES];
        assert_eq!(export.read(first, 0, &mut bytes), Ok(bytes.len()));
        assert_eq!(pm_queue::Message::from_bytes(bytes).second, 0x0010_00bd);
        export.close(first);
        assert_eq!(export.write(other, 0, &set(queue, 850)), Err(EBADF));
    }

    #[test]
    fn pm_system_controls_gate_input_until_the_starting_process_releases_it() {
        let visible = Cell::new((0, 0));
        let enabled = Cell::new(false);
        let mut export = GraphicsExport::new(Probe {
            visible: &visible, enabled: &enabled, graphics: false, staging: [0; HGC_FRAME_BYTES],
        }, || Ok(250_000));
        let control = export.open_io(GraphicsNode::Control, O_WRONLY, 30).unwrap();
        let other_control = export.open_io(GraphicsNode::Control, O_WRONLY, 40).unwrap();
        let command = |operation| [operation as u8];
        assert_eq!(export.write(control, 0, &command(HgcControl::InitializePm)), Ok(1));
        assert!(export.display.graphics_mode());
        assert_eq!(export.write(control, 0, &command(HgcControl::InitializePm)), Err(crate::EALREADY));
        assert_eq!(export.write(control, 0, &command(HgcControl::Text)), Ok(1));
        assert!(!export.display.graphics_mode());
        assert_eq!(export.write(control, 0, &command(HgcControl::Graphics)), Ok(1));

        let fd = export.open_io(GraphicsNode::PmQueue, O_RDWR, 30).unwrap();
        export.write(fd, 0, &pm_queue::bind(2, 8)).unwrap();
        let mut word = [0; 4];
        export.read(fd, 0, &mut word).unwrap();
        let queue = u32::from_le_bytes(word);
        export.write(fd, 0, &pm_queue::window_request(0, 0, pm_queue::CREATE_WINDOW, 1)).unwrap();
        export.read(fd, 0, &mut word).unwrap();
        let hwnd = u32::from_le_bytes(word);
        export.windows.position_pm(hwnd, [10, 0, 20, 10], true, false, 3).unwrap();
        export.windows.begin_pm_focus(30, queue, hwnd).unwrap();
        export.windows.commit_pm_focus(queue, hwnd).unwrap();
        export.windows.end_pm_focus(queue).unwrap();

        let lock = [HgcControl::LockPmStartInput as u8, 31, 0, 0, 0];
        let unlock = [HgcControl::LockPmStartInput as u8, 0, 0, 0, 0];
        assert_eq!(export.write(control, 0, &lock), Ok(lock.len()));
        assert_eq!(export.write(other_control, 0, &unlock), Err(EPERM));
        let get = pm_queue::select(pm_queue::WM_CHAR, pm_queue::WM_CHAR, pm_queue::GET);
        let mut message = [0; pm_queue::MESSAGE_BYTES];
        export.enqueue_hardware_key(u32::from(b'A'), 0x1e, 0).unwrap();
        export.write(fd, 0, &get).unwrap();
        assert_eq!(export.read(fd, 0, &mut message), Err(EAGAIN));
        let target = export.open_io(GraphicsNode::Control, O_WRONLY, 31).unwrap();
        assert_eq!(export.write(target, 0, &unlock), Ok(unlock.len()));
        export.enqueue_hardware_key(u32::from(b'B'), 0x30, 0).unwrap();
        assert_eq!(export.read(fd, 0, &mut message), Ok(pm_queue::MESSAGE_BYTES));

        export.post_pm_input_message(queue, pm_queue::Message {
            window: hwnd, id: u32::from(pm_queue::WM_CHAR), time: 100, ..pm_queue::Message::default()
        }).unwrap();
        let query = export.open_io(GraphicsNode::PmQueue, O_RDWR, 40).unwrap();
        let record = pm_queue::window_relation(pm_queue::QUERY_HUNG_PROCESS, 0, 0);
        assert_eq!(export.write(query, 0, &record), Ok(record.len()));
        let mut owner = [0; 8];
        assert_eq!(export.read(query, 0, &mut owner), Ok(owner.len()));
        assert_eq!(owner, [30, 0, 0, 0, 2, 0, 0, 0]);
        assert_eq!(export.read(fd, 0, &mut message), Ok(pm_queue::MESSAGE_BYTES));
        export.write(query, 0, &record).unwrap();
        assert_eq!(export.read(query, 0, &mut owner), Ok(owner.len()));
        assert_eq!(owner, [0; 8]);
    }

    #[test]
    fn pm_physical_input_switch_preserves_posted_messages_and_device_state() {
        let visible = Cell::new((0, 0));
        let enabled = Cell::new(false);
        let mut export = GraphicsExport::new(Probe {
            visible: &visible, enabled: &enabled, graphics: true, staging: [0; HGC_FRAME_BYTES],
        }, || Ok(42_000));
        let fd = export.open_io(GraphicsNode::PmQueue, O_RDWR, 30).unwrap();
        export.write(fd, 0, &pm_queue::bind(2, 8)).unwrap();
        let mut word = [0; 4];
        export.read(fd, 0, &mut word).unwrap();
        let queue = u32::from_le_bytes(word);
        let create = pm_queue::window_request(0, 0, pm_queue::CREATE_WINDOW, 1);
        export.write(fd, 0, &create).unwrap();
        export.read(fd, 0, &mut word).unwrap();
        let hwnd = u32::from_le_bytes(word);
        export.windows.position_pm(hwnd, [10, 0, 20, 10], true, false, 3).unwrap();
        export.windows.begin_pm_focus(30, queue, hwnd).unwrap();
        export.windows.commit_pm_focus(queue, hwnd).unwrap();
        export.windows.end_pm_focus(queue).unwrap();

        let request = |export: &mut GraphicsExport<'_, Probe<'_>>, desktop, command| {
            let record = pm_queue::window_relation(pm_queue::PHYSICAL_INPUT, desktop, command);
            export.write(fd, 0, &record)?;
            let mut word = [0; 4];
            assert_eq!(export.read(fd, 0, &mut word), Ok(4));
            Ok(u32::from_le_bytes(word))
        };
        assert_eq!(request(&mut export, 1, pm_queue::PHYS_INPUT_QUERY), Ok(1));
        assert_eq!(request(&mut export, 2, pm_queue::PHYS_INPUT_DISABLE), Err(EINVAL));
        assert_eq!(request(&mut export, 1, pm_queue::PHYS_INPUT_DISABLE), Ok(1));
        assert_eq!(request(&mut export, 1, pm_queue::PHYS_INPUT_QUERY), Ok(0));
        let y = HGC_HEIGHT as u16 - 4;
        export.enqueue_hardware_key(u32::from(b'A'), 0x1e, 0).unwrap();
        export.enqueue_hardware_pointer(11, y, 1, 1).unwrap();
        assert_eq!(export.physical_keyboard.take_scan_state(0x1e), 0x8001);
        assert_eq!(export.pointer, [11, i32::from(y)]);

        let read = |export: &mut GraphicsExport<'_, Probe<'_>>, first, last| {
            export.write(fd, 0, &pm_queue::select(first, last, pm_queue::GET))?;
            let mut bytes = [0; pm_queue::MESSAGE_BYTES];
            export.read(fd, 0, &mut bytes)?;
            Ok(pm_queue::Message::from_bytes(bytes))
        };
        assert_eq!(read(&mut export, 0x70, pm_queue::WM_CHAR), Err(EAGAIN));
        let post = export.open_io(GraphicsNode::PmQueue, O_WRONLY, 30).unwrap();
        let record = pm_queue::post_window(hwnd, 0x0601, 0x12, 0x34);
        assert_eq!(export.write(post, 0, &record), Ok(record.len()));
        let posted = read(&mut export, 0x0601, 0x0601).unwrap();
        assert_eq!((posted.window, posted.first, posted.second), (hwnd, 0x12, 0x34));

        assert_eq!(request(&mut export, 1, pm_queue::PHYS_INPUT_ENABLE), Ok(0));
        assert_eq!(request(&mut export, 1, pm_queue::PHYS_INPUT_QUERY), Ok(1));
        export.enqueue_hardware_key(u32::from(b'B'), 0x30, 0).unwrap();
        export.enqueue_hardware_pointer(12, y, 2, 0).unwrap();
        assert_eq!(read(&mut export, pm_queue::WM_CHAR, pm_queue::WM_CHAR).unwrap().window, hwnd);
        assert_eq!(read(&mut export, 0x72, 0x72).unwrap().window, hwnd);
    }

    #[test]
    fn pm_physical_key_state_reports_down_and_unread_presses_independently() {
        let visible = Cell::new((0, 0));
        let enabled = Cell::new(false);
        let mut export = GraphicsExport::new(Probe {
            visible: &visible, enabled: &enabled, graphics: false, staging: [0; HGC_FRAME_BYTES],
        }, || Ok(42_000));
        let query = |export: &mut GraphicsExport<'_, Probe<'_>>, scan| {
            let fd = export.open_io(GraphicsNode::PmSend, O_RDWR, 30).unwrap();
            let request = pm_queue::window_relation(pm_queue::GET_PHYS_KEY_STATE, 1, scan);
            assert_eq!(export.write(fd, 0, &request), Ok(request.len()));
            let mut reply = [0; pm_queue::SEND_RESULT_BYTES];
            assert_eq!(export.read(fd, 0, &mut reply), Ok(reply.len()));
            export.close(fd);
            assert_eq!(reply[..4], [0; 4]);
            u32::from_le_bytes(reply[4..].try_into().unwrap())
        };
        assert_eq!(query(&mut export, 0x1e), 0);
        export.enqueue_key(u32::from(b'A'), 0x1e, 0, false).unwrap();
        assert_eq!(query(&mut export, 0x1e), 0);
        export.enqueue_hardware_key(u32::from(b'A'), 0x1e, 0).unwrap();
        assert_eq!(query(&mut export, 0x30), 0);
        assert_eq!(query(&mut export, 0x1e), 0x8001);
        export.enqueue_hardware_key(u32::from(b'A'), 0x1e, 0).unwrap();
        assert_eq!(query(&mut export, 0x1e), 0x8000);
        export.enqueue_hardware_key(u32::from(b'A'), 0x9e, 0).unwrap();
        assert_eq!(query(&mut export, 0x1e), 0);
        export.enqueue_hardware_key(u32::from(b'A'), 0x1e, 0).unwrap();
        export.enqueue_hardware_key(u32::from(b'A'), 0x9e, 0).unwrap();
        assert_eq!(query(&mut export, 0x1e), 1);
        assert_eq!(query(&mut export, 0x1e), 0);
        assert_eq!(query(&mut export, u32::MAX), 0);
    }

    #[test]
    fn pm_track_rect_keeps_the_capture_and_overlay_in_the_session() {
        let visible = Cell::new((0, 0));
        let enabled = Cell::new(true);
        let mut export = GraphicsExport::new(Probe {
            visible: &visible, enabled: &enabled, graphics: true, staging: [0; HGC_FRAME_BYTES],
        }, || Ok(42_000));
        let mut create_queue = |process| {
            let fd = export.open_io(GraphicsNode::PmQueue, O_RDWR, process).unwrap();
            export.write(fd, 0, &pm_queue::bind(2, 8)).unwrap();
            let mut answer = [0; 4];
            assert_eq!(export.read(fd, 0, &mut answer), Ok(4));
            (fd, u32::from_le_bytes(answer))
        };
        let (owner, queue) = create_queue(30);
        let (other, _) = create_queue(31);
        let mut begin = [0; pm_queue::TRACK_RECT_HEADER_BYTES];
        crate::sysmem::encode(&mut begin, &[1, pm_queue::BEGIN_TRACK_RECT, 0, 2, 1]);
        let capture = pm_queue::window_relation(pm_queue::SET_CAPTURE, 1, HWND_THREADCAPTURE);
        let end = pm_queue::select(0, 0, pm_queue::END_TRACK_RECT);
        assert_eq!(export.write(other, 0, &capture), Ok(capture.len()));
        assert_eq!(export.write(owner, 0, &begin), Err(EBUSY));
        let mut reply = [0; 4];
        assert_eq!(export.read(other, 0, &mut reply), Ok(4));
        let release = pm_queue::window_relation(pm_queue::SET_CAPTURE, 1, 0);
        assert_eq!(export.write(other, 0, &release), Ok(release.len()));
        assert_eq!(export.read(other, 0, &mut reply), Ok(4));

        assert_eq!(export.write(owner, 0, &begin), Ok(begin.len()));
        assert_eq!(export.read(owner, 0, &mut reply), Ok(4));
        assert_eq!(export.windows.pm_capture(), Some((queue, HWND_THREADCAPTURE)));
        assert!(export.windows.pm_output_locked(1));
        assert_eq!(export.write(other, 0, &end), Err(ENOENT));
        let mut update = [0; pm_queue::TRACK_RECT_UPDATE_BYTES];
        crate::sysmem::encode(&mut update, &[0, pm_queue::UPDATE_TRACK_RECT, 20, 20, 40, 40]);
        assert_eq!(export.write(owner, 0, &update), Ok(update.len()));
        export.compose_pm_cursor_overlay();
        let row = (HGC_HEIGHT - 1 - 20) * HGC_STRIDE;
        assert_eq!(export.display.staging[row + 3], 255);
        assert_eq!(export.display.staging[row - HGC_STRIDE + 3], 0);

        let show = |export: &mut GraphicsExport<'_, Probe<'_>>, process, visible| {
            let fd = export.open_io(GraphicsNode::PmSend, O_RDWR, process).unwrap();
            let request = pm_queue::window_relation(pm_queue::SHOW_TRACK_RECT, 1, visible);
            assert_eq!(export.write(fd, 0, &request), Ok(request.len()));
            let mut reply = [0; 8];
            assert_eq!(export.read(fd, 0, &mut reply), Ok(8));
            export.close(fd);
            u32::from_le_bytes(reply[4..].try_into().unwrap())
        };
        export.erase_pm_cursor_overlay();
        assert_eq!(show(&mut export, 31, 0), 0);
        assert_eq!(show(&mut export, 30, 0), 1);
        assert_eq!(show(&mut export, 30, 0), 1);
        assert_eq!(show(&mut export, 30, 1), 1);
        assert_eq!(export.pm_sys_value(46), 1);
        export.compose_pm_cursor_overlay();
        assert_eq!(export.display.staging[row + 3], 0);
        assert_eq!(show(&mut export, 30, 1), 1);
        export.compose_pm_cursor_overlay();
        assert_eq!(export.display.staging[row + 3], 255);

        export.erase_pm_cursor_overlay();
        export.reset_process(30);
        assert!(export.pm_track.is_none());
        assert_eq!(export.windows.pm_capture(), None);
        assert!(!export.windows.pm_output_locked(1));
        assert_eq!(export.pm_sys_value(46), 0);
        export.compose_pm_cursor_overlay();
        assert_eq!(export.display.staging[row + 3], 0);
    }

    #[test]
    fn pm_pointer_hit_test_crosses_queues_and_preserves_the_original_pointer_stamp() {
        let visible = Cell::new((0, 0));
        let enabled = Cell::new(false);
        let mut export = GraphicsExport::new(Probe {
            visible: &visible, enabled: &enabled, graphics: true, staging: [0; HGC_FRAME_BYTES],
        }, || Ok(42_000));
        let mut create = |process, x, operation| {
            let fd = export.open_io(GraphicsNode::PmQueue, O_RDWR, process).unwrap();
            export.write(fd, 0, &pm_queue::bind(2, 8)).unwrap();
            let mut field = [0; 4];
            export.read(fd, 0, &mut field).unwrap();
            let queue = u32::from_le_bytes(field);
            let mut request = [0; 22];
            request[..16].copy_from_slice(&pm_queue::window_request_with_value(0, 0, operation, 1, 0));
            request[20..].copy_from_slice(b"#5");
            export.write(fd, 0, &request).unwrap();
            export.read(fd, 0, &mut field).unwrap();
            let window = u32::from_le_bytes(field);
            export.windows.position_pm(window, [x, 0, 20, 10], true, false, 3).unwrap();
            (fd, queue, window)
        };
        let (below_fd, _, below) = create(30, 15, pm_queue::CREATE_NAMED_WINDOW);
        let (above_fd, above_queue, above) = create(40, 20, pm_queue::CREATE_HIT_TEST_WINDOW);

        let mut query = [0; pm_queue::POINT_HIT_HEADER + 4 * pm_queue::POINT_HIT_LIMIT];
        let request = pm_queue::point_hit_candidate(1, [22, 3], true, &[], &mut query);
        export.write(below_fd, 0, request).unwrap();
        let mut point_reply = [0; 16];
        assert_eq!(export.read(below_fd, 0, &mut point_reply), Ok(point_reply.len()));
        let word = |offset: usize, reply: &[u8]| u32::from_le_bytes(reply[offset..offset+4].try_into().unwrap());
        assert_eq!([0, 4, 8, 12].map(|offset| word(offset, &point_reply)), [above, 1, 2, 3]);
        assert_eq!(export.windows.pm_lock_count(above), 0);

        let call = export.open_io(GraphicsNode::PmSend, O_RDWR, 30).unwrap();
        assert_eq!(export.write(call, 0, &pm_queue::send_message(0, above, 0x400, 0, 0)), Err(EPERM));
        let send = pm_queue::send_message(0, above, pm_queue::WM_HITTEST as u16, 0x0003_0002, 0);
        assert_eq!(export.write(call, 0, &send), Ok(send.len()));
        export.write(above_fd, 0, &pm_queue::select(0, 0, pm_queue::SENT_ONLY)).unwrap();
        let mut query_sent = [0; pm_queue::SEND_BYTES];
        export.read(above_fd, 0, &mut query_sent).unwrap();
        let pending = SessionMessage::from_bytes(query_sent);
        assert_eq!((pending.window, pending.id, pending.wparam), (above, pm_queue::WM_HITTEST, 0x0003_0002));
        export.write(above_fd, 0, &pm_queue::sent_reply(pending.process, pm_queue::HT_TRANSPARENT as u32)).unwrap();
        let mut result = [0; pm_queue::SEND_RESULT_BYTES];
        assert_eq!(export.read(call, 0, &mut result), Ok(result.len()));
        assert_eq!(word(4, &result), pm_queue::HT_TRANSPARENT as u32);
        export.close(call);

        let request = pm_queue::point_hit_candidate(1, [22, 3], true, &[above], &mut query);
        export.write(below_fd, 0, request).unwrap();
        assert_eq!(export.read(below_fd, 0, &mut point_reply), Ok(point_reply.len()));
        assert_eq!([0, 4, 8, 12].map(|offset| word(offset, &point_reply)), [below, 0, 0, 0]);
        assert_eq!(export.windows.pm_lock_count(below), 1);
        export.lock_pm_window(30, below, false).unwrap();

        let select = pm_queue::select(0x71, 0x71, pm_queue::GET);
        let y = HGC_HEIGHT as u16 - 4;
        export.enqueue_hardware_pointer(22, y, 1, 1).unwrap();
        export.write(above_fd, 0, &select).unwrap();
        let mut sent = [0; pm_queue::SEND_BYTES];
        assert_eq!(export.read(above_fd, 0, &mut sent), Ok(sent.len()));
        let hit = SessionMessage::from_bytes(sent);
        assert_eq!((hit.window, hit.id, hit.wparam, hit.lparam), (above, pm_queue::WM_HITTEST, 0x0003_0002, 0));
        let reply = pm_queue::sent_reply(hit.process, pm_queue::HT_TRANSPARENT as u32);
        assert_eq!(export.write(below_fd, 0, &reply), Err(EPERM));
        export.write(above_fd, 0, &reply).unwrap();
        export.write(below_fd, 0, &select).unwrap();
        let mut bytes = [0; pm_queue::MESSAGE_BYTES];
        export.read(below_fd, 0, &mut bytes).unwrap();
        assert_eq!(pm_queue::Message::from_bytes(bytes), pm_queue::Message {
            window: below, id: 0x71, first: 0x0003_0007, second: 0, time: 42, x: 22, y: 3,
        });

        export.windows.set_pm_capture(40, above_queue, above).unwrap();
        export.enqueue_hardware_pointer(5, y, 1, 1).unwrap();
        export.write(above_fd, 0, &select).unwrap();
        assert_eq!(export.read(above_fd, 0, &mut bytes), Ok(bytes.len()));
        let captured = pm_queue::Message::from_bytes(bytes);
        assert_eq!((captured.window, captured.id, captured.first), (above, 0x71, 0x0003_fff1));
    }

    #[test]
    fn pm_capture_routes_pointer_outside_the_window_and_posts_motion_on_release() {
        let visible = Cell::new((0, 0));
        let enabled = Cell::new(false);
        let mut export = GraphicsExport::new(Probe {
            visible: &visible, enabled: &enabled, graphics: true, staging: [0; HGC_FRAME_BYTES],
        }, || Ok(42_000));
        let fd = export.open_io(GraphicsNode::PmQueue, O_RDWR, 30).unwrap();
        export.write(fd, 0, &pm_queue::bind(2, 8)).unwrap();
        let mut reply = [0; 4];
        export.read(fd, 0, &mut reply).unwrap();
        let mut create = |x| {
            export.write(fd, 0, &pm_queue::window_request(0, 0, pm_queue::CREATE_WINDOW, 1)).unwrap();
            export.read(fd, 0, &mut reply).unwrap();
            let window = u32::from_le_bytes(reply);
            let mut position = [0; 32];
            crate::sysmem::encode(&mut position, &[1, pm_queue::POSITION_WINDOW, window, x, 0, 8, 8, 3]);
            export.write(fd, 0, &position).unwrap();
            export.windows.validate_pm(window, true).unwrap();
            window
        };
        let captured = create(4);
        let hit = create(20);
        let set = |window| pm_queue::window_relation(pm_queue::SET_CAPTURE, 1, window);
        let query = |lock| pm_queue::window_relation(pm_queue::QUERY_CAPTURE, 1, lock);
        let request = |export: &mut GraphicsExport<'_, Probe<'_>>, record: &[u8]| {
            export.write(fd, 0, record)?;
            let mut reply = [0; 4];
            export.read(fd, 0, &mut reply)?;
            Ok(u32::from_le_bytes(reply))
        };
        assert_eq!(request(&mut export, &set(captured)), Ok(1));
        assert_eq!(request(&mut export, &set(hit)), Err(EBUSY));
        assert_eq!(request(&mut export, &query(1)), Ok(captured));
        export.lock_pm_window(30, captured, false).unwrap();
        export.enqueue_hardware_pointer(21, HGC_HEIGHT as u16 - 2, 1, 1).unwrap();
        assert_eq!(request(&mut export, &set(0)), Ok(1));
        assert_eq!(request(&mut export, &query(0)), Ok(0));
        assert_eq!(request(&mut export, &set(HWND_THREADCAPTURE)), Ok(1));
        assert_eq!(request(&mut export, &query(1)), Ok(0));
        export.enqueue_hardware_pointer(25, HGC_HEIGHT as u16 - 3, 2, 0).unwrap();
        let mut pointer = || {
            export.write(fd, 0, &pm_queue::select(0x70, 0x79, pm_queue::GET)).unwrap();
            let mut bytes = [0; pm_queue::MESSAGE_BYTES];
            export.read(fd, 0, &mut bytes).unwrap();
            let message = pm_queue::Message::from_bytes(bytes);
            (message.window, message.id, message.first)
        };
        assert_eq!(pointer(), (captured, 0x71, 0x0001_0011));
        assert_eq!(pointer(), (hit, 0x70, 0x0001_0001));
        assert_eq!(pointer(), (0, 0x72, 0x0002_0019));
        export.close(fd);
        assert!(export.windows.pm_capture().is_none());
    }

    #[test]
    fn pm_system_modal_routes_device_input_to_its_subtree() {
        let visible = Cell::new((0, 0));
        let enabled = Cell::new(false);
        let mut export = GraphicsExport::new(Probe {
            visible: &visible, enabled: &enabled, graphics: true, staging: [0; HGC_FRAME_BYTES],
        }, || Ok(42_000));
        let mut open_queue = |process, thread| {
            let fd = export.open_io(GraphicsNode::PmQueue, O_RDWR, process).unwrap();
            export.write(fd, 0, &pm_queue::bind(thread, 8)).unwrap();
            let mut field = [0; 4];
            export.read(fd, 0, &mut field).unwrap();
            (fd, u32::from_le_bytes(field))
        };
        let (modal_fd, modal_queue) = open_queue(30, 2);
        let (other_fd, other_queue) = open_queue(40, 3);
        let mut create = |fd, parent, x| {
            export.write(fd, 0, &pm_queue::window_request(0, 0, pm_queue::CREATE_WINDOW, parent)).unwrap();
            let mut field = [0; 4];
            export.read(fd, 0, &mut field).unwrap();
            let hwnd = u32::from_le_bytes(field);
            let mut position = [0; 32];
            crate::sysmem::encode(&mut position, &[1, pm_queue::POSITION_WINDOW, hwnd, x, 0, 8, 8, 3]);
            export.write(fd, 0, &position).unwrap();
            export.windows.validate_pm(hwnd, true).unwrap();
            hwnd
        };
        let modal = create(modal_fd, 1, 0);
        let child = create(modal_fd, modal, 2);
        let other = create(other_fd, 1, 20);

        export.windows.begin_pm_focus(40, other_queue, other).unwrap();
        export.windows.commit_pm_focus(other_queue, other).unwrap();
        export.windows.end_pm_focus(other_queue).unwrap();
        export.enqueue_hardware_key(u32::from(b'A'), 0x1e, 0).unwrap();
        let other_post = pm_queue::post_window(other, 0x1000, 11, 12);
        let post = export.open_io(GraphicsNode::PmQueue, O_WRONLY, 40).unwrap();
        export.write(post, 0, &other_post).unwrap();
        export.close(post);
        let set = pm_queue::window_relation(pm_queue::SET_SYS_MODAL, 1, modal);
        assert_eq!(export.write(modal_fd, 0, &set), Ok(set.len()));
        let mut field = [0; 4];
        assert_eq!(export.read(modal_fd, 0, &mut field), Ok(4));
        assert_eq!(u32::from_le_bytes(field), 1);
        let query = pm_queue::window_relation(pm_queue::QUERY_SYS_MODAL, 1, 1);
        export.write(other_fd, 0, &query).unwrap();
        export.read(other_fd, 0, &mut field).unwrap();
        assert_eq!(u32::from_le_bytes(field), modal);
        export.lock_pm_window(40, modal, false).unwrap();
        assert!(export.windows.pm_enabled(other));

        export.enqueue_hardware_key(u32::from(b'B'), 0x30, 0).unwrap();
        export.windows.begin_pm_focus(30, modal_queue, child).unwrap();
        export.windows.commit_pm_focus(modal_queue, child).unwrap();
        export.windows.end_pm_focus(modal_queue).unwrap();
        export.enqueue_hardware_key(u32::from(b'C'), 0x2e, 1).unwrap();
        export.enqueue_hardware_pointer(3, HGC_HEIGHT as u16 - 2, 1, 1).unwrap();
        export.enqueue_hardware_pointer(21, HGC_HEIGHT as u16 - 2, 2, 0).unwrap();
        let mask = pm_queue::QS_KEY | pm_queue::QS_MOUSEBUTTON;
        assert_eq!(export.pm_queues.queue_status(modal_queue, 42_000, 0, 0), Ok((mask << 16) | mask));
        let status = 0x0020;
        assert_eq!(export.pm_queues.queue_status(other_queue, 42_000, 0, 0), Ok((status << 16) | status));

        let mut read = |fd, first, last| {
            let select = pm_queue::select(first, last, pm_queue::GET);
            export.write(fd, 0, &select).unwrap();
            let mut record = [0; pm_queue::MESSAGE_BYTES];
            export.read(fd, 0, &mut record).map(|_| pm_queue::Message::from_bytes(record))
        };
        let key = read(modal_fd, 0x7a, 0x7a).unwrap();
        assert_eq!((key.window, key.first, key.second, key.time), (modal, 0x3001_0005, u32::from(b'b'), 42));
        let key = read(modal_fd, 0x7a, 0x7a).unwrap();
        assert_eq!((key.window, key.first, key.second), (child, 0x2e01_000d, u32::from(b'C')));
        let pointer = read(modal_fd, 0x70, 0x79).unwrap();
        assert_eq!((pointer.window, pointer.id, pointer.first, pointer.x, pointer.y), (child, 0x71, 0x0001_0001, 3, 1));
        let pointer = read(modal_fd, 0x70, 0x79).unwrap();
        assert_eq!((pointer.window, pointer.id, pointer.first), (modal, 0x72, 0x0001_0015));
        assert_eq!(read(other_fd, 0x70, 0x7a), Err(EAGAIN));
        assert_eq!(read(other_fd, 0x1000, 0x1000).unwrap().first, 11);

        export.close(modal_fd);
        assert_eq!(export.windows.pm_system_modal(), Some(other));
        export.close(other_fd);
        assert_eq!(export.windows.pm_system_modal(), None);
    }

    #[test]
    fn pm_position_upload_applies_only_a_complete_valid_batch() {
        let visible = Cell::new((0, 0));
        let enabled = Cell::new(false);
        let mut export = GraphicsExport::new(Probe {
            visible: &visible, enabled: &enabled, graphics: true, staging: [0; HGC_FRAME_BYTES],
        }, || Ok(42_000)).with_sysmem(crate::SharedRam::allocate);
        let owner = export.open_io(GraphicsNode::PmQueue, O_RDWR, 40).unwrap();
        export.write(owner, 0, &pm_queue::bind(3, 8)).unwrap();
        let mut field = [0; 4];
        export.read(owner, 0, &mut field).unwrap();
        let queue = u32::from_le_bytes(field);
        let target = export.windows.reserve_pm(40, queue, 1, 0).unwrap();
        const CHUNK_RECORDS: usize = pm_queue::POSITION_RECORDS_PER_WRITE;
        let start = pm_queue::window_request((CHUNK_RECORDS + 1) as u16, 1, pm_queue::BEGIN_POSITION_BATCH, 0);
        let fields = pm_queue::position_fields(target, [95, 94, 10, 10], false, false, 0, pm_queue::PmFramePlacement::Unchanged);
        let header = pm_queue::POSITION_BATCH_CHUNK;
        let mut chunk = [0; 8 + CHUNK_RECORDS * pm_queue::POSITION_FIELDS_BYTES];
        chunk[..8].copy_from_slice(&header);
        for record in chunk[8..].chunks_exact_mut(fields.len()) { record.copy_from_slice(&fields); }
        let mut last = [0; 8 + pm_queue::POSITION_FIELDS_BYTES];
        last[..8].copy_from_slice(&header);
        last[8..].copy_from_slice(&pm_queue::position_fields(0, [0; 4], false, false, 0, pm_queue::PmFramePlacement::Unchanged));
        for final_record in [&last, chunk[..last.len()].try_into().unwrap()] {
            export.write(owner, 0, &start).unwrap();
            assert_eq!(export.write(owner, 12, &chunk), Ok(chunk.len()));
            assert_eq!(export.windows.pm_map_offset(target, 1), Some([0, 0]));
            let result = export.write(owner, 12 + chunk.len() as u64, final_record);
            if final_record == &last {
                assert_eq!(result, Err(ENOENT));
                assert_eq!(export.windows.pm_map_offset(target, 1), Some([0, 0]));
            } else {
                assert_eq!(result, Ok(last.len()));
                assert_eq!(export.windows.pm_map_offset(target, 1), Some([95, 94]));
            }
            assert_eq!(export.write(owner, 0, final_record), Err(ENOENT));
        }

        let legacy = pm_queue::position_fields(target, [21, 22, 10, 10], false, false, 0, pm_queue::PmFramePlacement::Unchanged);
        let mut direct = [0; 8 + pm_queue::LEGACY_POSITION_FIELDS_BYTES];
        direct[..8].copy_from_slice(&pm_queue::POSITION_BATCH_HEADER);
        direct[8..].copy_from_slice(&legacy[..pm_queue::LEGACY_POSITION_FIELDS_BYTES]);
        assert_eq!(export.write(owner, 0, &direct), Ok(direct.len()));
        assert_eq!(export.windows.pm_map_offset(target, 1), Some([21, 22]));

        let start = pm_queue::window_request(2, 0, pm_queue::BEGIN_POSITION_BATCH, 0);
        let mut streamed = direct;
        streamed[..8].copy_from_slice(&header);
        streamed[8..].copy_from_slice(&fields[..pm_queue::LEGACY_POSITION_FIELDS_BYTES]);
        assert_eq!(export.write(owner, 0, &start), Ok(start.len()));
        assert_eq!(export.write(owner, 0, &streamed), Ok(streamed.len()));
        assert_eq!(export.windows.pm_map_offset(target, 1), Some([21, 22]));
        assert_eq!(export.write(owner, 0, &streamed), Ok(streamed.len()));
        assert_eq!(export.windows.pm_map_offset(target, 1), Some([95, 94]));
    }

    #[test]
    fn pm_frame_rectangle_round_trip_requires_the_target_queue() {
        let visible = Cell::new((0, 0));
        let enabled = Cell::new(false);
        let mut export = GraphicsExport::new(Probe {
            visible: &visible, enabled: &enabled, graphics: true, staging: [0; HGC_FRAME_BYTES],
        }, || Ok(42_000));
        let receiver = export.open_io(GraphicsNode::PmQueue, O_RDWR, 40).unwrap();
        let foreign = export.open_io(GraphicsNode::PmQueue, O_RDWR, 50).unwrap();
        let mut field = [0; 4];
        export.write(foreign, 0, &pm_queue::bind(5, 8)).unwrap();
        export.read(foreign, 0, &mut field).unwrap();
        export.write(receiver, 0, &pm_queue::bind(3, 8)).unwrap();
        export.read(receiver, 0, &mut field).unwrap();
        let target = export.windows.reserve_pm(40, u32::from_le_bytes(field), 1, 0).unwrap();
        let caller = export.open_io(GraphicsNode::PmSend, O_RDWR, 30).unwrap();
        let mut request = [0; pm_queue::FRAME_RECT_REQUEST_BYTES];
        request[..16].copy_from_slice(&pm_queue::window_text_request(pm_queue::CALC_FRAME_RECT, target, 0, 2));
        request[16..].fill(42);
        export.write(caller, 0, &request).unwrap();
        export.write(receiver, 0, &pm_queue::select(0, 0, pm_queue::SENT_ONLY)).unwrap();
        let mut sent = [0; pm_queue::SEND_BYTES];
        export.read(receiver, 0, &mut sent).unwrap();
        let message = SessionMessage::from_bytes(sent);
        assert_eq!((message.window, message.id, message.wparam), (target, pm_queue::PM_CALC_FRAME_RECT, 2));
        let take = pm_queue::window_relation(pm_queue::READ_FRAME_RECT, 0, message.process);
        assert_eq!(export.write(foreign, 0, &take), Err(EPERM));
        export.write(receiver, 0, &take).unwrap();
        let mut rect = [0; pm_queue::FRAME_RECT_BYTES];
        assert_eq!(export.read(receiver, 0, &mut rect), Ok(rect.len()));
        assert_eq!(rect, [42; pm_queue::FRAME_RECT_BYTES]);
        let mut reply = [0; pm_queue::FRAME_RECT_REPLY_BYTES];
        reply[..12].copy_from_slice(&pm_queue::window_relation(pm_queue::REPLY_FRAME_RECT, 0, message.process));
        reply[12..].fill(36);
        assert_eq!(export.write(foreign, 0, &reply), Err(EPERM));
        export.write(receiver, 0, &reply).unwrap();
        let mut result = [0; pm_queue::SEND_RESULT_BYTES + pm_queue::FRAME_RECT_BYTES];
        assert_eq!(export.read(caller, 0, &mut result), Ok(result.len()));
        assert_eq!(result[..pm_queue::SEND_RESULT_BYTES], [0; pm_queue::SEND_RESULT_BYTES]);
        assert_eq!(result[pm_queue::SEND_RESULT_BYTES..], [36; pm_queue::FRAME_RECT_BYTES]);
    }

    #[test]
    fn pm_window_placement_returns_one_snapshot_across_process_queues() {
        let visible = Cell::new((0, 0));
        let enabled = Cell::new(false);
        let mut export = GraphicsExport::new(Probe {
            visible: &visible,
            enabled: &enabled,
            graphics: true,
            staging: [0; HGC_FRAME_BYTES],
        }, || Ok(42_000));
        let fd = export.open_io(GraphicsNode::PmQueue, O_RDWR, 40).unwrap();
        export.write(fd, 0, &pm_queue::bind(3, 8)).unwrap();
        let mut queue = [0; 4];
        export.read(fd, 0, &mut queue).unwrap();
        let first = export.windows.reserve_pm(50, 100, 1, 0).unwrap();
        let second = export.windows.reserve_pm(50, 100, 1, 0).unwrap();
        export.windows.position_pm(first, [-4, 6, 40, 30], true, false, 3).unwrap();
        export.windows.position_pm(second, [8, 10, 50, 20], false, false, 3).unwrap();
        for (window, flags, bounds, behind) in [
            (first, 1 << 31, [-4, 6, 40, 30], second),
            (second, 0, [8, 10, 50, 20], 3),
        ] {
            let request = pm_queue::window_request(1, 0, pm_queue::QUERY_APPLIED_PLACEMENT, window);
            assert_eq!(export.write(fd, 0, &request), Ok(request.len()));
            let mut answer = [0; pm_queue::WINDOW_PLACEMENT_BYTES];
            assert_eq!(export.read(fd, 0, &mut answer), Ok(answer.len()));
            let [x, y, width, height] = bounds.map(|value| value as u32);
            assert_eq!(answer, [flags, x, y, width, height, behind].map(u32::to_le_bytes).as_flattened());
        }
        let request = pm_queue::window_request(0, 0, pm_queue::QUERY_APPLIED_PLACEMENT, first);
        assert_eq!(export.write(fd, 0, &request), Ok(request.len()));
        let mut answer = [0; pm_queue::APPLIED_PLACEMENT_BYTES];
        assert_eq!(export.read(fd, 0, &mut answer), Ok(20));
        assert_eq!(answer, [1 << 31, (-4i32) as u32, 6, 40, 30].map(u32::to_le_bytes).as_flattened());
        export.windows.release_pm(first);
        assert_eq!(export.write(fd, 0, &request), Err(ENOENT));
        let desktop = pm_queue::window_request(0, 0, pm_queue::QUERY_APPLIED_PLACEMENT, 1);
        assert_eq!(export.write(fd, 0, &desktop), Ok(desktop.len()));
        assert_eq!(export.read(fd, 0, &mut answer), Ok(answer.len()));
        let screen = [1 << 31, 0, 0, HGC_WIDTH as u32, HGC_HEIGHT as u32];
        assert_eq!(answer, screen.map(u32::to_le_bytes).as_flattened());
    }

    #[test]
    fn pm_owned_position_callback_pins_the_destination_and_uses_a_typed_reply() {
        let visible = Cell::new((0, 0));
        let enabled = Cell::new(false);
        let mut export = GraphicsExport::new(Probe {
            visible: &visible,
            enabled: &enabled,
            graphics: true,
            staging: [0; HGC_FRAME_BYTES],
        }, || Ok(42_000));
        let mut bind = |process, thread| {
            let fd = export.open_io(GraphicsNode::PmQueue, O_RDWR, process).unwrap();
            export.write(fd, 0, &pm_queue::bind(thread, 8)).unwrap();
            let mut handle = [0; 4];
            export.read(fd, 0, &mut handle).unwrap();
            (fd, u32::from_le_bytes(handle))
        };
        let (source, queue) = bind(40, 3);
        let (receiver, destination) = bind(40, 5);
        let (foreign, foreign_queue) = bind(50, 7);
        let root = export.windows.reserve_pm(40, queue, 1, 0).unwrap();
        let target = export.windows.reserve_pm_configured(40, queue, PmWindowSpec {
            parent: 1, owner: root, ..PmWindowSpec::default()
        }).unwrap();
        export.windows.rebind_pm_window(40, target, destination).unwrap();
        let caller = export.open_io(GraphicsNode::PmSend, O_RDWR, 40).unwrap();
        let mut request = [0; pm_queue::WINDOW_POS_REQUEST_BYTES];
        request[..12].copy_from_slice(&pm_queue::window_relation(pm_queue::SEND_WINDOW_POSITIONS, target, queue));
        request[12..16].copy_from_slice(&0x52u32.to_le_bytes());
        request[16..20].copy_from_slice(&root.to_le_bytes());
        request[20..].fill(42);
        assert_eq!(export.write(caller, 0, &request), Ok(request.len()));
        export.write(receiver, 0, &pm_queue::select(0, 0, pm_queue::SENT_ONLY)).unwrap();
        let mut sent = [0; pm_queue::SEND_BYTES];
        export.read(receiver, 0, &mut sent).unwrap();
        let message = SessionMessage::from_bytes(sent);
        assert_eq!((message.window, message.id, message.wparam), (target, pm_queue::PM_WINDOW_POSITIONS, 0x52));
        let rebind = pm_queue::window_request_with_value((-4i16) as u16, 4, pm_queue::SET_WINDOW_DATA, target, queue);
        assert_eq!(export.write(source, 0, &rebind), Err(EBUSY));
        let take = pm_queue::window_relation(pm_queue::READ_WINDOW_POSITIONS, 0, message.process);
        assert_eq!(export.write(foreign, 0, &take), Err(EPERM));
        assert_eq!(export.write(receiver, 0, &take), Ok(take.len()));
        let mut data = [0; pm_queue::WINDOW_POS_PAIR_BYTES];
        assert_eq!(export.read(receiver, 0, &mut data), Ok(data.len()));
        assert_eq!(data, [42; pm_queue::WINDOW_POS_PAIR_BYTES]);
        let mut reply = [0; pm_queue::WINDOW_POS_REPLY_BYTES];
        reply[..12].copy_from_slice(&pm_queue::window_relation(pm_queue::REPLY_WINDOW_POSITION, 0, message.process));
        reply[12..].fill(31);
        assert_eq!(export.write(foreign, 0, &reply), Err(EPERM));
        assert_eq!(export.write(receiver, 0, &reply), Ok(reply.len()));
        let mut result = [0; pm_queue::SEND_RESULT_BYTES + pm_queue::WINDOW_POS_BYTES];
        assert_eq!(export.read(caller, 0, &mut result), Ok(result.len()));
        assert_eq!(result[pm_queue::SEND_RESULT_BYTES..], [31; pm_queue::WINDOW_POS_BYTES]);
        assert_eq!(export.write(source, 0, &rebind), Ok(rebind.len()));
        let mut ack = [0; 4];
        assert_eq!(export.read(source, 0, &mut ack), Ok(ack.len()));
        assert_eq!(u32::from_le_bytes(ack), 1);

        let next = export.windows.reserve_pm(40, destination, 1, 0).unwrap();
        request[..12].copy_from_slice(&pm_queue::window_relation(pm_queue::SEND_WINDOW_POSITIONS, next, queue));
        request[12..16].copy_from_slice(&pm_queue::APPLY_WINDOW_POSITION.to_le_bytes());
        request[16..20].fill(0);
        let foreign_call = export.open_io(GraphicsNode::PmSend, O_RDWR, 50).unwrap();
        assert_eq!(export.write(foreign_call, 0, &request), Err(EPERM));
        request[..12].copy_from_slice(&pm_queue::window_relation(pm_queue::SEND_WINDOW_POSITIONS, next, foreign_queue));
        assert_eq!(export.write(foreign_call, 0, &request), Ok(request.len()));
        export.write(receiver, 0, &pm_queue::select(0, 0, pm_queue::SENT_ONLY)).unwrap();
        export.read(receiver, 0, &mut sent).unwrap();
        let message = SessionMessage::from_bytes(sent);
        assert_eq!((message.window, message.id, message.wparam),
            (next, pm_queue::PM_WINDOW_POSITIONS, pm_queue::APPLY_WINDOW_POSITION));
    }

    #[test]
    fn pm_saved_positions_cross_process_only_after_the_complete_authenticated_reply() {
        let visible = Cell::new((0, 0));
        let enabled = Cell::new(false);
        let mut export = GraphicsExport::new(Probe {
            visible: &visible, enabled: &enabled, graphics: true, staging: [0; HGC_FRAME_BYTES],
        }, || Ok(42_000)).with_sysmem(crate::SharedRam::allocate);
        let mut bind = |process, thread| {
            let fd = export.open_io(GraphicsNode::PmQueue, O_RDWR, process).unwrap();
            export.write(fd, 0, &pm_queue::bind(thread, 8)).unwrap();
            let mut handle = [0; 4];
            export.read(fd, 0, &mut handle).unwrap();
            (fd, u32::from_le_bytes(handle))
        };
        let (source, queue) = bind(30, 2);
        let (receiver, destination) = bind(40, 3);
        let target = export.windows.reserve_pm(40, destination, 1, 0).unwrap();
        let caller = export.open_io(GraphicsNode::PmSend, O_RDWR, 30).unwrap();
        let mut request = [0; pm_queue::WINDOW_POS_REQUEST_BYTES];
        request[..12].copy_from_slice(&pm_queue::window_relation(pm_queue::SEND_WINDOW_POSITIONS, target, queue));
        request[12..16].copy_from_slice(&pm_queue::COLLECT_WINDOW_POSITIONS.to_le_bytes());
        assert_eq!(export.write(caller, 0, &request), Ok(request.len()));
        export.write(receiver, 0, &pm_queue::select(0, 0, pm_queue::SENT_ONLY)).unwrap();
        let mut sent = [0; pm_queue::SEND_BYTES];
        export.read(receiver, 0, &mut sent).unwrap();
        let message = SessionMessage::from_bytes(sent);
        let token = message.process;
        assert_eq!(message.wparam, pm_queue::COLLECT_WINDOW_POSITIONS);
        let limit = pm_queue::SAVED_POSITION_CHUNK_BYTES;
        let size = limit + pm_queue::WINDOW_POS_BYTES;
        let count = (size / pm_queue::WINDOW_POS_BYTES) as u32;
        let begin = pm_queue::window_relation(pm_queue::BEGIN_SAVED_POSITIONS, count, token);
        assert!(export.write(source, 0, &begin).is_err());
        assert_eq!(export.write(receiver, 0, &begin), Ok(begin.len()));
        let finish = pm_queue::window_relation(pm_queue::REPLY_SAVED_POSITIONS, count, token);
        let take = |offset, amount| pm_queue::window_text_request(
            pm_queue::TAKE_SAVED_POSITIONS, offset as u32, 0, amount as u32,
        );
        let mut message = [0; pm_queue::TEXT_REQUEST_BYTES + pm_queue::SAVED_POSITION_CHUNK_BYTES];
        for (offset, amount, pattern) in [(0, limit, 0x31), (limit, pm_queue::WINDOW_POS_BYTES, 0x42)] {
            let header = pm_queue::window_text_request(pm_queue::WRITE_SAVED_POSITIONS, offset as u32, token, amount as u32);
            message[..header.len()].copy_from_slice(&header);
            message[header.len()..header.len() + amount].fill(pattern);
            let record = &message[..header.len() + amount];
            assert_eq!(export.write(receiver, 0, record), Ok(record.len()));
            assert!(export.write(caller, 8, &take(offset, amount)).is_err());
            if offset == 0 { assert_eq!(export.write(receiver, 0, &finish), Err(EINVAL)); }
        }
        assert_eq!(export.write(receiver, 0, &finish), Ok(finish.len()));
        let mut result = [0; pm_queue::SEND_RESULT_BYTES];
        assert_eq!(export.read(caller, 0, &mut result), Ok(result.len()));
        assert_eq!(result, [0, count].map(u32::to_le_bytes).as_flattened());
        let mut result = [0; pm_queue::SAVED_POSITION_CHUNK_BYTES];
        for (offset, amount, pattern) in [(0, limit, 0x31), (limit, pm_queue::WINDOW_POS_BYTES, 0x42)] {
            let request = take(offset, amount);
            assert_eq!(export.write(caller, 8, &request), Ok(request.len()));
            assert_eq!(export.read(caller, 8, &mut result[..amount]), Ok(amount));
            assert!(result[..amount].iter().all(|&byte| byte == pattern));
        }
    }

    #[test]
    fn pm_queried_window_text_is_published_after_the_receiver_replies() {
        let visible = Cell::new((0, 0));
        let enabled = Cell::new(false);
        let mut export = GraphicsExport::new(Probe {
            visible: &visible, enabled: &enabled, graphics: true, staging: [0; HGC_FRAME_BYTES],
        }, || Ok(42_000)).with_sysmem(crate::SharedRam::allocate);
        let receiver = export.open_io(GraphicsNode::PmQueue, O_RDWR, 40).unwrap();
        export.write(receiver, 0, &pm_queue::bind(3, 8)).unwrap();
        let mut field = [0; 4];
        export.read(receiver, 0, &mut field).unwrap();
        let queue = u32::from_le_bytes(field);
        let target = export.windows.reserve_pm(40, queue, 1, 0).unwrap();
        let caller = export.open_io(GraphicsNode::PmSend, O_RDWR, 30).unwrap();
        let mut bytes = [b'Q'; pm_queue::TEXT_CHUNK_BYTES * 2 + 5];
        let length = bytes.len() as u32;
        bytes[length as usize - 1] = 0;
        let request = pm_queue::window_text_request(pm_queue::QUERY_WINDOW_TEXT, target, 0, length);
        export.write(caller, 0, &request).unwrap();
        export.write(receiver, 0, &pm_queue::select(0, 0, pm_queue::SENT_ONLY)).unwrap();
        let mut sent = [0; pm_queue::SEND_BYTES];
        export.read(receiver, 0, &mut sent).unwrap();
        let message = SessionMessage::from_bytes(sent);
        assert_eq!((message.window, message.id, message.wparam), (target, pm_queue::PM_QUERY_WINDOW_TEXT, length));
        let mut chunk_record = [0; pm_queue::TEXT_REQUEST_BYTES + pm_queue::TEXT_CHUNK_BYTES];
        let take = |index, size| pm_queue::window_text_request(pm_queue::TAKE_WINDOW_TEXT_CHUNK, index, 0, size);
        for (index, chunk) in bytes.chunks(pm_queue::TEXT_CHUNK_BYTES).enumerate() {
            let header = pm_queue::window_text_request(pm_queue::WRITE_WINDOW_TEXT_CHUNK,
                (index * pm_queue::TEXT_CHUNK_BYTES) as u32, message.process, chunk.len() as u32);
            chunk_record[..header.len()].copy_from_slice(&header);
            chunk_record[header.len()..header.len() + chunk.len()].copy_from_slice(chunk);
            let request = &chunk_record[..header.len() + chunk.len()];
            assert_eq!(export.write(receiver, 0, request), Ok(request.len()));
        }
        let mut result = [0; pm_queue::SEND_RESULT_BYTES];
        assert_eq!(export.read(caller, 0, &mut result), Err(EAGAIN));
        assert_eq!(export.write(caller, 0, &take(0, 1)), Err(EAGAIN));
        assert_eq!(export.write(receiver, 0, &pm_queue::sent_reply(message.process, 1)), Err(EINVAL));
        let packed = (length << 16) | (length - 1);
        export.write(receiver, 0, &pm_queue::sent_reply(message.process, packed)).unwrap();
        export.read(caller, 0, &mut result).unwrap();
        assert_eq!(result[4..], packed.to_le_bytes());
        let mut out = [0; pm_queue::TEXT_CHUNK_BYTES * 2 + 5];
        let mut position = (pm_queue::TEXT_REQUEST_BYTES + result.len()) as u64;
        for (index, chunk) in out.chunks_mut(pm_queue::TEXT_CHUNK_BYTES).enumerate() {
            let request = take((index * pm_queue::TEXT_CHUNK_BYTES) as u32, chunk.len() as u32);
            assert_eq!(export.write(caller, position, &request), Ok(request.len()));
            position += request.len() as u64;
            assert_eq!(export.read(caller, position, chunk), Ok(chunk.len()));
            position += chunk.len() as u64;
        }
        assert_eq!(out, bytes);
        export.close(caller);
        export.close(receiver);
    }

    #[test]
    fn pm_window_text_is_dispatched_only_after_a_complete_authorized_upload() {
        let visible = Cell::new((0, 0));
        let enabled = Cell::new(false);
        let mut export = GraphicsExport::new(Probe {
            visible: &visible, enabled: &enabled, graphics: true, staging: [0; HGC_FRAME_BYTES],
        }, || Ok(42_000)).with_sysmem(crate::SharedRam::allocate);
        let mut bind = |pid, tid| {
            let fd = export.open_io(GraphicsNode::PmQueue, O_RDWR, pid).unwrap();
            export.write(fd, 0, &pm_queue::bind(tid, 8)).unwrap();
            let mut field = [0; 4];
            export.read(fd, 0, &mut field).unwrap();
            (fd, u32::from_le_bytes(field))
        };
        let (receiver, queue) = bind(40, 3);
        let (other, _) = bind(50, 4);
        let target = export.windows.reserve_pm(40, queue, 1, 0).unwrap();
        let caller = export.open_io(GraphicsNode::PmSend, O_RDWR, 30).unwrap();
        let bytes = [b'Z'; pm_queue::TEXT_CHUNK_BYTES * 2 + 5];
        let request = pm_queue::window_text_request(pm_queue::SET_WINDOW_TEXT, target, 0, bytes.len() as u32);
        export.write(caller, 0, &request).unwrap();
        assert_eq!(export.write(caller, 0, b"bad\0text"), Err(EINVAL));
        for chunk in bytes.chunks(pm_queue::TEXT_CHUNK_BYTES) {
            assert!(!export.calls.pm_call_pending(queue));
            assert_eq!(export.write(caller, 0, chunk), Ok(chunk.len()));
        }
        assert!(export.calls.pm_call_pending(queue));
        export.write(receiver, 0, &pm_queue::select(0, 0, pm_queue::SENT_ONLY)).unwrap();
        let mut sent = [0; pm_queue::SEND_BYTES];
        export.read(receiver, 0, &mut sent).unwrap();
        let call = SessionMessage::from_bytes(sent);
        assert_eq!((call.window, call.id, call.wparam), (target, pm_queue::PM_SET_WINDOW_TEXT, bytes.len() as u32));
        let request = |offset, length| pm_queue::window_text_request(
            pm_queue::READ_WINDOW_TEXT_CHUNK, offset, call.process, length,
        );
        let mut out = [0; pm_queue::TEXT_CHUNK_BYTES * 2 + 5];
        assert_eq!(export.write(other, 0, &request(0, 1)), Err(EPERM));
        for (index, chunk) in out.chunks_mut(pm_queue::TEXT_CHUNK_BYTES).enumerate() {
            let request = request((index * pm_queue::TEXT_CHUNK_BYTES) as u32, chunk.len() as u32);
            assert_eq!(export.write(receiver, 0, &request), Ok(request.len()));
            assert_eq!(export.read(receiver, 0, chunk), Ok(chunk.len()));
        }
        assert_eq!(out, bytes);
        export.write(receiver, 0, &pm_queue::sent_reply(call.process, 1)).unwrap();
        assert_eq!(export.write(receiver, 0, &request(0, 1)), Err(EPERM));
        let mut result = [0; pm_queue::SEND_RESULT_BYTES];
        export.read(caller, 0, &mut result).unwrap();
        assert_eq!(result, [0, 0, 0, 0, 1, 0, 0, 0]);
        export.close(caller);
        export.close(receiver);
        export.close(other);
    }

    #[test]
    fn pm_window_text_length_round_trips_to_the_window_queue() {
        let visible = Cell::new((0, 0));
        let enabled = Cell::new(false);
        let mut export = GraphicsExport::new(Probe {
            visible: &visible, enabled: &enabled, graphics: true, staging: [0; HGC_FRAME_BYTES],
        }, || Ok(42_000));
        let receiver = export.open_io(GraphicsNode::PmQueue, O_RDWR, 40).unwrap();
        export.write(receiver, 0, &pm_queue::bind(3, 8)).unwrap();
        let mut field = [0; 4];
        export.read(receiver, 0, &mut field).unwrap();
        let queue = u32::from_le_bytes(field);
        let target = export.windows.reserve_pm(40, queue, 1, 0).unwrap();
        let caller = export.open_io(GraphicsNode::PmSend, O_RDWR, 30).unwrap();
        let forged = pm_queue::window_relation(pm_queue::QUERY_WINDOW_TEXT_LENGTH, target, queue);
        assert_eq!(export.write(caller, 0, &forged), Err(EPERM));
        let request = pm_queue::window_relation(pm_queue::QUERY_WINDOW_TEXT_LENGTH, target, 0);
        assert_eq!(export.write(caller, 0, &request), Ok(request.len()));
        let mut result = [0; pm_queue::SEND_RESULT_BYTES];
        assert_eq!(export.read(caller, 0, &mut result), Err(EAGAIN));
        export.write(receiver, 0, &pm_queue::select(0, 0, pm_queue::SENT_ONLY)).unwrap();
        let mut sent = [0; pm_queue::SEND_BYTES];
        assert_eq!(export.read(receiver, 0, &mut sent), Ok(sent.len()));
        let call = SessionMessage::from_bytes(sent);
        assert_eq!((call.window, call.id, call.wparam, call.lparam), (target, pm_queue::PM_QUERY_TEXT_LENGTH, 0, 0));
        let reply = pm_queue::sent_reply(call.process, 42);
        assert_eq!(export.write(receiver, 0, &reply), Ok(reply.len()));
        assert_eq!(export.read(caller, 0, &mut result), Ok(result.len()));
        assert_eq!(result, [0, 0, 0, 0, 42, 0, 0, 0]);
        export.close(caller);
        export.close(receiver);
    }

    #[test]
    fn pm_broadcast_targets_descendants_or_thread_queues() {
        use pm_queue::{BMSG_DESCENDANTS, BMSG_FRAMEONLY, BMSG_POSTQUEUE, BMSG_SEND, MESSAGE_BYTES};
        let visible = Cell::new((0, 0));
        let enabled = Cell::new(false);
        let mut export = GraphicsExport::new(Probe {
            visible: &visible, enabled: &enabled, graphics: true, staging: [0; HGC_FRAME_BYTES],
        }, || Ok(42_000));
        let mut bind = |process, thread| {
            let fd = export.open_io(GraphicsNode::PmQueue, O_RDWR, process).unwrap();
            export.write(fd, 0, &pm_queue::bind(thread, 8)).unwrap();
            let mut field = [0; 4];
            export.read(fd, 0, &mut field).unwrap();
            (fd, u32::from_le_bytes(field))
        };
        let (source, queue) = bind(30, 2);
        let (other, other_queue) = bind(40, 3);
        let root = export.windows.reserve_pm(30, queue, 1, 0).unwrap();
        let child = export.windows.reserve_pm(30, queue, root, 0).unwrap();
        let frame = export.windows.reserve_pm_configured(30, queue, PmWindowSpec {
            parent: child, class: b"#1", ..PmWindowSpec::default()
        }).unwrap();
        let other_root = export.windows.reserve_pm(40, other_queue, 1, 0).unwrap();

        let call = export.open_io(GraphicsNode::PmSend, O_RDWR, 30).unwrap();
        let request = pm_queue::broadcast(queue, root, 0x401, 13, 27, (BMSG_SEND | BMSG_DESCENDANTS | BMSG_FRAMEONLY) as u16);
        assert_eq!(export.write(call, 0, &request), Ok(request.len()));
        // The intermediate ordinary window is traversed to reach its frame descendant.
        export.write(source, 0, &pm_queue::select(0, 0, pm_queue::SENT_ONLY)).unwrap();
        let mut sent = [0; pm_queue::SEND_BYTES];
        assert_eq!(export.read(source, 0, &mut sent), Ok(sent.len()));
        let message = SessionMessage::from_bytes(sent);
        assert_eq!((message.window, message.id, message.wparam, message.lparam), (frame, 0x401, 13, 27));
        export.write(source, 0, &pm_queue::sent_reply(message.process, 55)).unwrap();
        let mut result = [0; pm_queue::SEND_RESULT_BYTES];
        assert_eq!(export.read(call, 0, &mut result), Ok(result.len()));
        assert_eq!(result[4..], 1u32.to_le_bytes());
        export.close(call);

        for (parent, flags, expected) in [(root, 0, child), (root, BMSG_POSTQUEUE, 0), (1, 0, root)] {
            let request = pm_queue::broadcast(queue, parent, 0x402, 17, 29, flags as u16);
            let call = export.open_io(GraphicsNode::PmSend, O_RDWR, 30).unwrap();
            export.write(call, 0, &request).unwrap();
            assert_eq!(export.read(call, 0, &mut result), Ok(result.len()));
            assert_eq!(result[4..], 1u32.to_le_bytes());
            export.close(call);
            let mut read = |fd| {
                export.write(fd, 0, &pm_queue::select(0x402, 0x402, pm_queue::GET)).unwrap();
                let mut posted = [0; MESSAGE_BYTES];
                export.read(fd, 0, &mut posted).map(|_| pm_queue::Message::from_bytes(posted))
            };
            let posted = read(source).unwrap();
            assert_eq!((posted.window, posted.first, posted.second, posted.time), (expected, 17, 29, 42));
            match (parent, flags) {
                (1, _) => assert_eq!(read(other).unwrap().window, other_root),
                (_, BMSG_POSTQUEUE) => assert_eq!(read(other).unwrap().window, 0),
                _ => assert_eq!(read(other), Err(EAGAIN)),
            }
            assert_eq!(read(source), Err(EAGAIN));
        }

        let call = export.open_io(GraphicsNode::PmSend, O_RDWR, 30).unwrap();
        let request = pm_queue::broadcast(queue, 1, 0x403, 0, 0, BMSG_SEND as u16);
        export.write(call, 0, &request).unwrap();
        export.reset_process(30);
        assert!(!export.calls.pm_call_pending(other_queue));
        let query = pm_queue::window_relation(pm_queue::QUERY_SYS_VALUE, 1, 20);
        export.write(call, 0, &query).unwrap();
        assert_eq!(export.read(call, 0, &mut result), Ok(result.len()));
        assert_eq!(result[4..], (HGC_WIDTH as u32).to_le_bytes());
        export.close(call);
    }

    #[test]
    fn pm_registered_destroy_reaches_desktop_windows_before_release() {
        let visible = Cell::new((0, 0));
        let enabled = Cell::new(false);
        let mut export = GraphicsExport::new(Probe {
            visible: &visible, enabled: &enabled, graphics: true, staging: [0; HGC_FRAME_BYTES],
        }, || Ok(42_000));
        let mut bind = |process, thread| {
            let fd = export.open_io(GraphicsNode::PmQueue, O_RDWR, process).unwrap();
            export.write(fd, 0, &pm_queue::bind(thread, 8)).unwrap();
            let mut field = [0; 4];
            export.read(fd, 0, &mut field).unwrap();
            (fd, u32::from_le_bytes(field))
        };
        let (source, queue) = bind(30, 2);
        let (other, other_queue) = bind(40, 3);
        let mut create = |fd, parent| {
            let request = pm_queue::window_request(0, 0, pm_queue::CREATE_WINDOW, parent);
            export.write(fd, 0, &request).unwrap();
            let mut field = [0; 4];
            export.read(fd, 0, &mut field).unwrap();
            u32::from_le_bytes(field)
        };
        let root = create(source, 1);
        let child = create(source, root);
        let other_root = create(other, 1);
        let mut word = [0; 4];
        for value in [0, 1, 0] {
            let request = pm_queue::window_relation(pm_queue::REGISTER_WINDOW_DESTROY, child, value);
            export.write(source, 0, &request).unwrap();
            export.read(source, 0, &mut word).unwrap();
            assert_eq!(u32::from_le_bytes(word), 1);
        }
        let call = export.open_io(GraphicsNode::PmSend, O_RDWR, 30).unwrap();
        let request = pm_queue::window_relation(pm_queue::SEND_WINDOW_DESTROYING, child, queue);
        export.write(call, 0, &request).unwrap();
        let mut result = [0; pm_queue::SEND_RESULT_BYTES];
        assert_eq!(export.read(call, 0, &mut result), Ok(result.len()));
        assert_eq!(result, [0; pm_queue::SEND_RESULT_BYTES]);
        export.close(call);

        for value in [1, 1, 0] {
            let request = pm_queue::window_relation(pm_queue::REGISTER_WINDOW_DESTROY, child, value);
            export.write(source, 0, &request).unwrap();
            export.read(source, 0, &mut word).unwrap();
        }
        let unauthenticated = export.open_io(GraphicsNode::PmSend, O_RDWR, 40).unwrap();
        assert_eq!(export.write(unauthenticated, 0, &request), Err(EPERM));
        export.close(unauthenticated);
        let call = export.open_io(GraphicsNode::PmSend, O_RDWR, 30).unwrap();
        export.write(call, 0, &request).unwrap();
        for fd in [source, other] {
            export.write(fd, 0, &pm_queue::select(0, 0, pm_queue::SENT_ONLY)).unwrap();
        }
        for remaining in [1, 0] {
            let (fd, target) = if export.calls.pm_call_pending(other_queue) {
                (other, other_root)
            } else {
                (source, root)
            };
            let mut bytes = [0; pm_queue::SEND_BYTES];
            assert_eq!(export.read(fd, 0, &mut bytes), Ok(bytes.len()));
            let message = SessionMessage::from_bytes(bytes);
            assert_eq!((message.window, message.id, message.wparam, message.lparam),
                (target, u32::from(pm_queue::WM_OTHERWINDOWDESTROYED), child, 0));
            assert!(export.windows.pm_exists(child));
            let reply = pm_queue::sent_reply(message.process, 0);
            export.write(fd, 0, &reply).unwrap();
            assert_eq!(export.read(call, 0, &mut result), if remaining == 1 { Err(EAGAIN) } else { Ok(result.len()) });
        }
        assert_eq!(result[4..], 1u32.to_le_bytes());
        export.close(call);
        export.destroy_pm_window(child).unwrap();
        assert!(!export.windows.pm_exists(child));
        assert!(export.windows.pm_exists(root));
        assert!(export.windows.pm_exists(other_root));
    }

    #[test]
    fn pm_system_colors_notify_every_desktop_window_before_invalidation() {
        let visible = Cell::new((0, 0));
        let enabled = Cell::new(false);
        let mut export = GraphicsExport::new(Probe {
            visible: &visible,
            enabled: &enabled,
            graphics: true,
            staging: [0; HGC_FRAME_BYTES],
        }, || Ok(42_000));
        let mut create = |process, thread| {
            let fd = export.open_io(GraphicsNode::PmQueue, O_RDWR, process).unwrap();
            assert_eq!(export.write(fd, 0, &pm_queue::bind(thread, 1)), Ok(8));
            let mut field = [0; 4];
            assert_eq!(export.read(fd, 0, &mut field), Ok(4));
            let queue = u32::from_le_bytes(field);
            let request = pm_queue::window_request(0, 0, pm_queue::CREATE_WINDOW, 1);
            export.write(fd, 0, &request).unwrap();
            assert_eq!(export.read(fd, 0, &mut field), Ok(4));
            let hwnd = u32::from_le_bytes(field);
            let mut position = [0; 32];
            crate::sysmem::encode(&mut position, &[1, pm_queue::POSITION_WINDOW, hwnd, 0, 0, 8, 8, 3]);
            export.write(fd, 0, &position).unwrap();
            export.windows.validate_pm(hwnd, true).unwrap();
            export.write(fd, 0, &pm_queue::select(0, 0, pm_queue::SENT_ONLY)).unwrap();
            (fd, queue, hwnd)
        };
        let recipients = [create(30, 2), create(40, 3)];
        let call = export.open_io(GraphicsNode::PmSend, O_RDWR, 50).unwrap();
        let mut request = [0; pm_queue::SET_SYS_COLORS_BYTES];
        request[..12].copy_from_slice(&pm_queue::window_relation(pm_queue::SET_SYS_COLORS, 1, 0));
        pm_queue::SystemColorChange::parse(0, 2, -15, &[0x123456]).unwrap()
            .write((&mut request[12..]).try_into().unwrap());
        export.write(call, 0, &request).unwrap();
        assert_eq!(export.pm_system_colors.query(-15), 0x123456);
        let mut result = [0; pm_queue::SEND_RESULT_BYTES];
        let mut delivered = [0; 2];
        for (index, window) in delivered.iter_mut().enumerate() {
            let (fd, _, hwnd) = recipients.iter().copied()
                .find(|&(_, queue, _)| export.calls.pm_call_pending(queue)).unwrap();
            let mut message = [0; pm_queue::SEND_BYTES];
            assert_eq!(export.read(fd, 0, &mut message), Ok(message.len()));
            let message = SessionMessage::from_bytes(message);
            assert_eq!((message.window, message.id, message.wparam, message.lparam),
                (hwnd, u32::from(pm_queue::WM_SYSCOLORCHANGE), 0, 0));
            *window = hwnd;
            for (_, _, hwnd) in recipients { assert_eq!(export.windows.pm_damage(hwnd), Ok(None)); }
            let reply = pm_queue::sent_reply(message.process, 9);
            assert_eq!(export.write(fd, 0, &reply), Ok(reply.len()));
            let expected = if index == 0 { Err(EAGAIN) } else { Ok(result.len()) };
            assert_eq!(export.read(call, 0, &mut result), expected);
        }
        assert_ne!(delivered[0], delivered[1]);
        assert_eq!(result, [0, 0, 0, 0, 1, 0, 0, 0]);
        for (_, _, hwnd) in recipients {
            assert_eq!(export.windows.pm_damage(hwnd), Ok(Some([0, 0, 8, 8])));
        }
        export.close(call);

        let call = export.open_io(GraphicsNode::PmSend, O_RDWR, 50).unwrap();
        export.write(call, 0, &request).unwrap();
        let (gone, _, gone_window) = recipients.iter().copied()
            .find(|&(_, queue, _)| export.calls.pm_call_pending(queue)).unwrap();
        export.close(gone);
        assert_eq!(export.read(call, 0, &mut result), Err(EAGAIN));
        let (remaining, _, _) = recipients.iter().copied().find(|&(_, _, hwnd)| hwnd != gone_window).unwrap();
        let mut message = [0; pm_queue::SEND_BYTES];
        assert_eq!(export.read(remaining, 0, &mut message), Ok(message.len()));
        let message = SessionMessage::from_bytes(message);
        let reply = pm_queue::sent_reply(message.process, 0);
        assert_eq!(export.write(remaining, 0, &reply), Ok(reply.len()));
        assert_eq!(export.read(call, 0, &mut result), Ok(result.len()));
        assert_eq!(result, [0, 0, 0, 0, 1, 0, 0, 0]);
        export.close(call);
    }

    #[test]
    fn pm_desktop_values_share_settings_and_drive_the_speaker() {
        let visible = Cell::new((0, 0));
        let enabled = Cell::new(false);
        let mut export = GraphicsExport::new(Probe {
            visible: &visible,
            enabled: &enabled,
            graphics: true,
            staging: [0; HGC_FRAME_BYTES],
        }, || Ok(9000)).with_pointer_output(|_, _| {}).with_speaker(|first, second| {
            assert_eq!(first, (73 << 16) | (1_193_182 / 900));
            assert_eq!(second, 0);
            Ok(())
        });
        let mut call = |process, verb, desktop, index: i32, set: Option<i32>| -> Result<i32, u32> {
            let opened = export.open_io(GraphicsNode::PmSend, O_RDWR, process)?;
            let mut request = [0; 16];
            request[..12].copy_from_slice(&pm_queue::window_relation(verb, desktop, index as u32));
            let size = if let Some(value) = set {
                request[12..].copy_from_slice(&value.to_le_bytes());
                16
            } else {
                12
            };
            let result = export.write(opened, 0, &request[..size]).and_then(|_| {
                let mut reply = [0; pm_queue::SEND_RESULT_BYTES];
                assert_eq!(export.read(opened, 0, &mut reply), Ok(reply.len()));
                assert_eq!(reply[..4], [0; 4]);
                Ok(i32::from_le_bytes(reply[4..].try_into().unwrap()))
            });
            export.close(opened);
            result
        };
        use pm_queue::{DESKTOP_ALARM, QUERY_SYS_VALUE, SET_SYS_VALUE};
        assert_eq!(call(10, QUERY_SYS_VALUE, 1, 20, None), Ok(HGC_WIDTH as i32));
        assert_eq!(call(10, QUERY_SYS_VALUE, 1, 43, None), Ok(3));
        assert_eq!(call(10, QUERY_SYS_VALUE, 1, 44, None), Ok(0));
        assert_eq!(call(10, QUERY_SYS_VALUE, 1, 48, None), Ok(1));
        assert_eq!(call(10, QUERY_SYS_VALUE, 2, 1, None), Err(EINVAL));
        assert_eq!(call(10, SET_SYS_VALUE, 1, 1, Some(379)), Ok(1));
        assert_eq!(call(11, QUERY_SYS_VALUE, 1, 1, None), Ok(379));
        assert_eq!(call(10, SET_SYS_VALUE, 1, 9, Some(-1)), Ok(1));
        assert_eq!(call(11, QUERY_SYS_VALUE, 1, 9, None), Ok(-1));
        assert_eq!(call(10, SET_SYS_VALUE, 1, 20, Some(32)), Ok(0));
        assert_eq!(call(10, SET_SYS_VALUE, 1, 13, Some(900)), Ok(1));
        assert_eq!(call(10, SET_SYS_VALUE, 1, 16, Some(73)), Ok(1));
        assert_eq!(call(11, DESKTOP_ALARM, 1, 0, None), Ok(1));
        assert_eq!(call(10, SET_SYS_VALUE, 1, 6, Some(0)), Ok(1));
        assert_eq!(call(11, DESKTOP_ALARM, 1, 0, None), Ok(0));
        assert_eq!(call(11, DESKTOP_ALARM, 1, 3, None), Ok(0));
        assert_eq!(export.double_click_time, 379);
        assert_eq!(export.caret_blink_time, u32::MAX);
        assert_eq!(export.caret_blink_changed_at, 9);
    }

    #[test]
    fn speaker_export_accepts_one_atomic_sequence_on_a_write_only_fid() {
        let visible = Cell::new((0, 0));
        let enabled = Cell::new(false);
        let mut export = GraphicsExport::new(Probe {
            visible: &visible,
            enabled: &enabled,
            graphics: true,
            staging: [0; HGC_FRAME_BYTES],
        }, || Ok(0));
        let root = GraphicsNode::Standard(DeviceNode::Root);
        assert!(matches!(export.walk(root, b"speaker"), Err(ENOENT)));
        let mut export = export.with_speaker(|first, second| {
            assert_eq!((first, second), ((33 << 16) | 0x0533, (47 << 16) | 0x0633));
            Ok(())
        });
        let node = export.walk(root, b"speaker").unwrap();
        assert_eq!(export.open(node, O_RDONLY), Err(EACCES));
        assert_eq!(export.open(node, O_WRONLY), Ok(()));
        let mut packet = [0; 8];
        packet[..4].copy_from_slice(&((33_u32 << 16) | 0x0533).to_le_bytes());
        packet[4..].copy_from_slice(&(47_u32 << 16).to_le_bytes());
        assert_eq!(export.write(node, 0, &packet), Err(EINVAL));
        packet[4..].copy_from_slice(&((47_u32 << 16) | 0x0633).to_le_bytes());
        assert_eq!(export.write(node, 1, &packet), Err(EINVAL));
        assert_eq!(export.write(node, 0, &packet), Ok(8));
    }

    #[test]
    fn window_release_reanchors_the_call_before_removing_the_owner() {
        use crate::ninep::ClipboardCommand;

        let visible = Cell::new((0, 0));
        let enabled = Cell::new(false);
        let mut bytes = [0; 8];
        let mut staging = [0; 8];
        let mut export = GraphicsExport::new(Probe {
            visible: &visible,
            enabled: &enabled,
            graphics: true,
            staging: [0; HGC_FRAME_BYTES],
        }, || Ok(19)).with_clipboard(&mut bytes, &mut staging);
        let owner = export.windows.reserve(10).unwrap();
        let viewer = export.windows.reserve(10).unwrap();
        let foreign = export.windows.reserve(20).unwrap();
        for id in [owner, viewer, foreign] {
            export.windows.publish(id).unwrap();
        }
        let fd = export.open_io(GraphicsNode::Clipboard(false), O_RDWR, 10).unwrap();
        let [a, b, c, d] = owner.to_le_bytes();
        assert_eq!(export.write(fd, 0, &[ClipboardCommand::Open as u8, a, b, c, d]), Ok(5));
        assert_eq!(export.write(fd, 5, &[ClipboardCommand::Empty as u8]), Ok(1));
        assert_eq!(export.write(fd, 6, &[ClipboardCommand::Defer as u8, 2, 0, 0, 0]), Ok(5));
        export.close(fd);
        export.viewers.chain.add(ClipboardOwner { process: 10, window: viewer }, || Ok(())).unwrap();

        let call = export.open_io(GraphicsNode::UserSend, O_RDWR, 10).unwrap();
        let mut request = [0; USER_WINDOW_RELEASE_BYTES];
        request[..4].copy_from_slice(&owner.to_le_bytes());
        request[8..].copy_from_slice(&USER_WINDOW_RELEASE.to_le_bytes());
        request[4..8].copy_from_slice(&foreign.to_le_bytes());
        assert_eq!(export.write(call, 0, &request), Err(EBADF));
        assert!(export.windows.owns(10, owner));
        request[4..8].copy_from_slice(&viewer.to_le_bytes());
        assert_eq!(export.write(call, 0, &request), Ok(request.len()));
        assert!(!export.windows.owns(10, owner));
        let mut reply = [0; USER_MESSAGE_BYTES];
        assert_eq!(export.read(call, request.len() as u64, &mut reply), Ok(reply.len()));
        assert_eq!(SessionMessage::from_bytes(reply), SessionMessage {
            process: 10, window: viewer, id: WM_DRAWCLIPBOARD, wparam: 0, lparam: 0,
        });
        export.close(call);

        let call = export.open_io(GraphicsNode::UserSend, O_RDWR, 10).unwrap();
        assert_eq!(export.write(call, 0, &request), Ok(request.len()));
        let mut reply = [0xff; USER_RESULT_BYTES];
        assert_eq!(export.read(call, request.len() as u64, &mut reply), Ok(reply.len()));
        assert_eq!(reply, [0; USER_RESULT_BYTES]);
        export.close(call);

        let call = export.open_io(GraphicsNode::UserSend, O_RDWR, 10).unwrap();
        request[..4].copy_from_slice(&foreign.to_le_bytes());
        assert_eq!(export.write(call, 0, &request), Err(EPERM));
        assert!(export.windows.owns(20, foreign));
    }

    #[test]
    fn window_existence_is_answered_by_the_registry() {
        let visible = Cell::new((0, 0));
        let enabled = Cell::new(false);
        let mut export = GraphicsExport::new(Probe {
            visible: &visible,
            enabled: &enabled,
            graphics: true,
            staging: [0; HGC_FRAME_BYTES],
        }, || Ok(19));
        let caller = export.windows.reserve(10).unwrap();
        let target = export.windows.reserve(20).unwrap();
        export.windows.publish(caller).unwrap();
        let request = SessionMessage {
            process: 20, window: target, id: USER_QUERY_WINDOW_EXISTS, wparam: 0, lparam: 0,
        };
        let send = export.open_io(GraphicsNode::UserSend, O_RDWR, 10).unwrap();
        let post = export.open_io(GraphicsNode::UserEvent, O_WRONLY, 10).unwrap();
        assert_eq!(export.write(post, 0, &request.to_bytes()), Err(EINVAL));
        assert_eq!(export.write(send, 0, &request.to_bytes()), Err(ENOENT));
        export.windows.publish(target).unwrap();
        assert_eq!(export.write(send, 0, &SessionMessage { process: 10, ..request }.to_bytes()), Err(ENOENT));
        assert_eq!(export.write(send, 0, &SessionMessage { wparam: 1, ..request }.to_bytes()), Err(EINVAL));
        assert_eq!(export.write(send, 0, &SessionMessage { lparam: 1, ..request }.to_bytes()), Err(EINVAL));
        assert_eq!(export.write(send, 0, &request.to_bytes()), Ok(USER_MESSAGE_BYTES));
        let mut result = [0; USER_RESULT_BYTES];
        assert_eq!(export.read(send, USER_MESSAGE_BYTES as u64, &mut result), Ok(result.len()));
        assert_eq!(result, [0, 0, 0, 0, 1, 0, 0, 0]);
        assert!(export.release_window(20, target, None).is_ok());
        let next = export.open_io(GraphicsNode::UserSend, O_RDWR, 10).unwrap();
        assert_eq!(export.write(next, 0, &request.to_bytes()), Err(ENOENT));
    }

    #[test]
    fn session_end_calls_require_a_registered_sender_and_valid_parameters() {
        let visible = Cell::new((0, 0));
        let enabled = Cell::new(false);
        let mut export = GraphicsExport::new(Probe {
            visible: &visible,
            enabled: &enabled,
            graphics: true,
            staging: [0; HGC_FRAME_BYTES],
        }, || Ok(19));
        let target = export.windows.reserve(20).unwrap();
        export.windows.publish(target).unwrap();
        let query = SessionMessage {
            process: 20, window: target, id: WM_QUERYENDSESSION, wparam: 2, lparam: 0,
        };
        assert_eq!(export.call_target(10, &query.to_bytes()), Err(EPERM));
        let caller = export.windows.reserve(10).unwrap();
        export.windows.publish(caller).unwrap();
        assert_eq!(export.call_target(10, &query.to_bytes()), Ok(query));
        assert_eq!(export.call_target(10, &SessionMessage { wparam: 1, ..query }.to_bytes()), Err(EINVAL));
        assert_eq!(export.call_target(10, &SessionMessage { lparam: -1, ..query }.to_bytes()), Err(EINVAL));
        for wparam in 0..=2 {
            let notice = SessionMessage { id: WM_ENDSESSION, wparam, ..query };
            assert_eq!(export.call_target(10, &notice.to_bytes()),
                if wparam <= 1 { Ok(notice) } else { Err(EINVAL) });
        }
    }

    #[test]
    fn window_text_calls_reach_a_registered_child_without_top_level_publication() {
        use crate::session_calls::{
            USER_ADD_LISTBOX_STRING, USER_INSERT_LISTBOX_STRING, USER_REPLACE_EDIT_SELECTION,
            USER_SELECT_LISTBOX_STRING, USER_SET_WINDOW_TEXT,
        };

        let visible = Cell::new((0, 0));
        let enabled = Cell::new(false);
        let mut export = GraphicsExport::new(Probe {
            visible: &visible,
            enabled: &enabled,
            graphics: true,
            staging: [0; HGC_FRAME_BYTES],
        }, || Ok(19));
        let caller = export.windows.reserve(10).unwrap();
        let child = export.windows.reserve(20).unwrap();
        for id in [caller, child] {
            export.windows.publish(id).unwrap();
        }
        let receive = export.open_io(GraphicsNode::UserSend, O_RDONLY, 20).unwrap();
        let reply = export.open_io(GraphicsNode::UserSend, O_WRONLY, 20).unwrap();
        let scroll = SessionMessage { process: 20, window: child, id: USER_SCROLL_EDIT, wparam: 0x0406, lparam: i32::MIN };
        assert_eq!(export.call_target(10, &scroll.to_bytes()), Ok(scroll));
        let vertical = SessionMessage { id: USER_SCROLL_EDIT_VERTICAL, ..scroll };
        assert_eq!(export.call_target(10, &vertical.to_bytes()), Ok(vertical));
        let redraw = SessionMessage { id: USER_SET_EDIT_REDRAW, wparam: 2, lparam: 0, ..scroll };
        assert_eq!(export.call_target(10, &redraw.to_bytes()), Ok(redraw));
        assert_eq!(export.call_target(10, &SessionMessage { lparam: 1, ..redraw }.to_bytes()), Err(EINVAL));
        assert_eq!(export.call_target(10, &SessionMessage { process: 10, ..redraw }.to_bytes()), Err(ENOENT));
        let selection = SessionMessage { id: USER_SET_EDIT_SELECTION, wparam: 0x1_0000, lparam: i32::MIN, ..scroll };
        assert_eq!(export.call_target(10, &selection.to_bytes()), Ok(selection));
        assert_eq!(export.call_target(10, &SessionMessage { wparam: 0x0407, ..scroll }.to_bytes()), Err(EINVAL));
        assert_eq!(export.call_target(10, &SessionMessage { process: 10, ..scroll }.to_bytes()), Err(ENOENT));
        for (id, wparam) in [(USER_GET_WINDOW_TEXT, USER_WINDOW_TEXT_BYTES as u32),
            (USER_GET_WINDOW_TEXT, 0), (USER_GET_WINDOW_TEXT_LENGTH, 0),
            (USER_GET_EDIT_LINE, USER_WINDOW_TEXT_BYTES as u32),
            (USER_GET_LISTBOX_TEXT, USER_WINDOW_TEXT_BYTES as u32),
            (USER_GET_LISTBOX_TEXT, 0)]
        {
            let send = export.open_io(GraphicsNode::UserSend, O_RDWR, 10).unwrap();
            let lparam = match id {
                USER_GET_EDIT_LINE => -1,
                USER_GET_LISTBOX_TEXT => 11,
                _ => 0,
            };
            let request = SessionMessage { process: 20, window: child, id, wparam, lparam };
            if id == USER_GET_EDIT_LINE {
                for bad in [0, USER_WINDOW_TEXT_BYTES as u32 + 1] {
                    assert_eq!(export.write(send, 0, &SessionMessage { wparam: bad, ..request }.to_bytes()), Err(EINVAL));
                }
            }
            if id == USER_GET_LISTBOX_TEXT {
                let bad = SessionMessage { wparam: USER_WINDOW_TEXT_BYTES as u32 + 1, ..request };
                assert_eq!(export.write(send, 0, &bad.to_bytes()), Err(EINVAL));
            }
            assert_eq!(export.write(send, 0, &SessionMessage { process: 10, ..request }.to_bytes()), Err(ENOENT));
            assert_eq!(export.write(send, 0, &request.to_bytes()), Ok(USER_MESSAGE_BYTES));
            let mut incoming = [0; USER_CALL_BYTES];
            assert_eq!(export.read(receive, 0, &mut incoming), Ok(incoming.len()));
            assert_eq!(&incoming[4..], &request.to_bytes());
            let mut response = [b'X'; USER_REPLY_BYTES + USER_WINDOW_TEXT_BYTES];
            response[..4].copy_from_slice(&incoming[..4]);
            response[4..USER_REPLY_BYTES].fill(0);
            if wparam != 0 {
                *response.last_mut().unwrap() = 0;
                assert_eq!(export.write(reply, 0, &response), Ok(response.len()));
            }
            assert_eq!(export.write(reply, 0, &response[..USER_REPLY_BYTES]), Ok(USER_REPLY_BYTES));
            let mut result = [0xff; USER_RESULT_BYTES + USER_WINDOW_TEXT_BYTES];
            assert_eq!(export.read(send, USER_MESSAGE_BYTES as u64, &mut result), Ok(USER_RESULT_BYTES + wparam as usize));
            assert_eq!(&result[USER_RESULT_BYTES..USER_RESULT_BYTES + wparam as usize], &response[USER_REPLY_BYTES..USER_REPLY_BYTES + wparam as usize]);
            export.close(send);
        }

        let text = b"O\xc9M";
        let request = SessionMessage { process: 20, window: child, id: USER_SET_WINDOW_TEXT, wparam: text.len() as u32, lparam: 0 };
        let start = USER_SET_WINDOW_TEXT_PREFIX.len() + USER_MESSAGE_BYTES;
        let mut response = [0; USER_REPLY_BYTES];
        for request in [
            request,
            SessionMessage { id: USER_REPLACE_EDIT_SELECTION, ..request },
            SessionMessage { id: USER_SELECT_LISTBOX_STRING, lparam: 70_000, ..request },
            SessionMessage { id: USER_ADD_LISTBOX_STRING, ..request },
            SessionMessage { id: USER_INSERT_LISTBOX_STRING, lparam: -1, ..request },
        ] {
            let send = export.open_io(GraphicsNode::UserSend, O_RDWR, 10).unwrap();
            let mut bytes = [0; USER_SET_WINDOW_TEXT_PREFIX.len() + USER_MESSAGE_BYTES + 3];
            assert_eq!(export.write(send, 0, &request.to_bytes()), Err(EINVAL));
            bytes[USER_SET_WINDOW_TEXT_PREFIX.len()..start].copy_from_slice(&request.to_bytes());
            assert_eq!(export.write(send, 0, &bytes), Err(EINVAL));
            bytes[start..].copy_from_slice(text);
            assert_eq!(export.write(send, 0, &bytes[..bytes.len() - 1]), Err(EINVAL));
            assert_eq!(export.write(send, 0, &bytes), Ok(bytes.len()));
            assert_eq!(export.read(receive, 0, &mut [0; USER_CALL_BYTES]), Err(EINVAL));
            let mut incoming = [0; USER_CALL_BYTES + 3];
            assert_eq!(export.read(receive, 0, &mut incoming), Ok(incoming.len()));
            assert_eq!(&incoming[4..USER_CALL_BYTES], &request.to_bytes());
            assert_eq!(&incoming[USER_CALL_BYTES..], text);
            response[..4].copy_from_slice(&incoming[..4]);
            assert_eq!(export.write(reply, 0, &response), Ok(response.len()));
            assert_eq!(export.read(send, bytes.len() as u64, &mut [0; USER_RESULT_BYTES]), Ok(USER_RESULT_BYTES));
            export.close(send);
        }

        let send = export.open_io(GraphicsNode::UserSend, O_RDWR, 10).unwrap();
        let rect = [-70_000_i32, -1, 150_000, 80_000];
        let mut bytes = [0; USER_MESSAGE_BYTES + USER_WINDOW_RECT_BYTES];
        let coordinates = &mut bytes[USER_MESSAGE_BYTES..];
        for (field, coordinate) in coordinates.chunks_exact_mut(4).zip(rect) {
            field.copy_from_slice(&coordinate.to_le_bytes());
        }
        let request = SessionMessage { id: USER_SET_EDIT_RECT, wparam: 0, ..request };
        assert_eq!(export.write(send, 0, &request.to_bytes()), Err(EINVAL));
        for invalid in [
            SessionMessage { process: 10, ..request },
            SessionMessage { wparam: 2, ..request },
            SessionMessage { lparam: 1, ..request },
        ] {
            bytes[..USER_MESSAGE_BYTES].copy_from_slice(&invalid.to_bytes());
            assert_eq!(export.write(send, 0, &bytes), Err(if invalid.process == 10 { ENOENT } else { EINVAL }));
        }
        bytes[..USER_MESSAGE_BYTES].copy_from_slice(&request.to_bytes());
        assert_eq!(export.write(send, 0, &bytes), Ok(bytes.len()));
        let mut incoming = [0; USER_CALL_BYTES + USER_WINDOW_RECT_BYTES];
        assert_eq!(export.read(receive, 0, &mut incoming), Ok(incoming.len()));
        assert_eq!(&incoming[4..], &bytes);
        response[..4].copy_from_slice(&incoming[..4]);
        assert_eq!(export.write(reply, 0, &response), Ok(response.len()));
        assert_eq!(export.read(send, bytes.len() as u64, &mut [0; USER_RESULT_BYTES]), Ok(USER_RESULT_BYTES));
    }

    #[test]
    fn enable_window_requires_a_boolean_and_routes_to_the_registered_owner() {
        let visible = Cell::new((0, 0));
        let enabled = Cell::new(false);
        let mut export = GraphicsExport::new(Probe {
            visible: &visible,
            enabled: &enabled,
            graphics: true,
            staging: [0; HGC_FRAME_BYTES],
        }, || Ok(19));
        let caller = export.windows.reserve(10).unwrap();
        let child = export.windows.reserve(20).unwrap();
        export.windows.publish(caller).unwrap();
        export.windows.publish(child).unwrap();
        let send = export.open_io(GraphicsNode::UserSend, O_RDWR, 10).unwrap();
        let receive = export.open_io(GraphicsNode::UserSend, O_RDONLY, 20).unwrap();
        let request = SessionMessage { process: 20, window: child, id: USER_ENABLE_WINDOW, wparam: 1, lparam: 0 };
        assert_eq!(export.write(send, 0, &SessionMessage { wparam: 2, ..request }.to_bytes()), Err(EINVAL));
        assert_eq!(export.write(send, 0, &SessionMessage { lparam: 1, ..request }.to_bytes()), Err(EINVAL));
        assert_eq!(export.write(send, 0, &SessionMessage { process: 10, ..request }.to_bytes()), Err(ENOENT));
        assert_eq!(export.write(send, 0, &request.to_bytes()), Ok(USER_MESSAGE_BYTES));
        let mut incoming = [0; USER_CALL_BYTES];
        assert_eq!(export.read(receive, 0, &mut incoming), Ok(incoming.len()));
        assert_eq!(&incoming[4..], &request.to_bytes());
    }

    #[test]
    fn class_name_requests_are_bounded_and_accept_registered_child_windows() {
        let visible = Cell::new((0, 0));
        let enabled = Cell::new(false);
        let mut export = GraphicsExport::new(Probe {
            visible: &visible,
            enabled: &enabled,
            graphics: true,
            staging: [0; HGC_FRAME_BYTES],
        }, || Ok(19));
        let caller = export.windows.reserve(10).unwrap();
        let child = export.windows.reserve(20).unwrap();
        export.windows.publish(caller).unwrap();
        export.windows.publish(child).unwrap();
        let send = export.open_io(GraphicsNode::UserSend, O_RDWR, 10).unwrap();
        let receive = export.open_io(GraphicsNode::UserSend, O_RDONLY, 20).unwrap();
        let reply = export.open_io(GraphicsNode::UserSend, O_WRONLY, 20).unwrap();
        let request = SessionMessage { process: 20, window: child, id: USER_GET_CLASS_NAME, wparam: 4, lparam: 0 };
        assert_eq!(export.write(send, 0, &SessionMessage {
            wparam: USER_WINDOW_CLASS_BYTES as u32 + 2, ..request
        }.to_bytes()), Err(EINVAL));
        assert_eq!(export.write(send, 0, &SessionMessage { lparam: 1, ..request }.to_bytes()), Err(EINVAL));
        assert_eq!(export.write(send, 0, &request.to_bytes()), Ok(USER_MESSAGE_BYTES));
        assert_eq!(export.write(send, 0, &SessionMessage { process: 10, ..request }.to_bytes()), Err(ENOENT));
        let mut incoming = [0; USER_CALL_BYTES];
        assert_eq!(export.read(receive, 0, &mut incoming), Ok(incoming.len()));
        assert_eq!(&incoming[4..], &request.to_bytes());
        let mut response = [0; USER_REPLY_BYTES + 5];
        response[..4].copy_from_slice(&incoming[..4]);
        response[USER_REPLY_BYTES..].copy_from_slice(b"ABCD\0");
        assert_eq!(export.write(reply, 0, &response), Err(EINVAL));
        response[USER_REPLY_BYTES..USER_REPLY_BYTES + 4].copy_from_slice(b"#51\0");
        assert_eq!(export.write(reply, 0, &response[..USER_REPLY_BYTES + 4]), Ok(USER_REPLY_BYTES + 4));
        assert_eq!(export.write(reply, 0, &response[..USER_REPLY_BYTES]), Ok(USER_REPLY_BYTES));
        let mut output = [0; USER_RESULT_BYTES + 4];
        assert_eq!(export.read(send, USER_MESSAGE_BYTES as u64, &mut output), Ok(output.len()));
        assert_eq!(&output[USER_RESULT_BYTES..], b"#51\0");
    }

    #[test]
    fn geometry_queries_deliver_one_authenticated_binary_reply() {
        use crate::session_calls::{USER_EDIT_SELECTION_BYTES, USER_WINDOW_POINT_BYTES, USER_WINDOW_RECT_BYTES};

        let visible = Cell::new((0, 0));
        let enabled = Cell::new(false);
        let mut export = GraphicsExport::new(Probe {
            visible: &visible,
            enabled: &enabled,
            graphics: true,
            staging: [0; HGC_FRAME_BYTES],
        }, || Ok(19));
        let caller = export.windows.reserve(10).unwrap();
        let target = export.windows.reserve(20).unwrap();
        for id in [caller, target] {
            export.windows.publish(id).unwrap();
        }
        let receive = export.open_io(GraphicsNode::UserSend, O_RDONLY, 20).unwrap();
        let reply = export.open_io(GraphicsNode::UserSend, O_WRONLY, 20).unwrap();
        let other = export.open_io(GraphicsNode::UserSend, O_WRONLY, 10).unwrap();
        for (id, wparam, lparam, size, include_payload) in [
            (USER_CLIENT_TO_SCREEN, (-90_000_i32) as u32, 130_000, USER_WINDOW_POINT_BYTES, true),
            (USER_SCREEN_TO_CLIENT, (-155_540_i32) as u32, 211_271, USER_WINDOW_POINT_BYTES, false),
            (USER_QUERY_WINDOW_RECT, 0, 0, USER_WINDOW_RECT_BYTES, true),
            (USER_QUERY_CLIENT_RECT, 0, 0, USER_WINDOW_RECT_BYTES, false),
            (USER_QUERY_CLIENT_RECT, USER_CLIENT_RECT_SCREEN, 0, USER_WINDOW_RECT_BYTES, true),
            (USER_QUERY_EDIT_RECT, 0, 0, USER_WINDOW_RECT_BYTES, true),
            (USER_GET_EDIT_SELECTION, 0, 0, USER_EDIT_SELECTION_BYTES, true),
        ] {
            let send = export.open_io(GraphicsNode::UserSend, O_RDWR, 10).unwrap();
            let request = SessionMessage { process: 20, window: target, id, wparam, lparam };
            if size == USER_WINDOW_RECT_BYTES || id == USER_GET_EDIT_SELECTION {
                assert_eq!(export.write(send, 0, &SessionMessage { wparam: 2, ..request }.to_bytes()), Err(EINVAL));
            }
            assert_eq!(export.write(send, 0, &request.to_bytes()), Ok(USER_MESSAGE_BYTES));
            let mut incoming = [0; USER_CALL_BYTES];
            assert_eq!(export.read(receive, 0, &mut incoming), Ok(incoming.len()));
            assert_eq!(&incoming[4..], &request.to_bytes());
            let mut packet = [0; USER_REPLY_BYTES + USER_WINDOW_RECT_BYTES];
            let response = &mut packet[..USER_REPLY_BYTES + size];
            response[..4].copy_from_slice(&incoming[..4]);
            for (field, value) in response[USER_REPLY_BYTES..].chunks_exact_mut(4)
                .zip([-65_540_i32, 81_271, -65_525, 81_288]) {
                field.copy_from_slice(&value.to_le_bytes());
            }
            assert_eq!(export.write(other, 0, response), Err(EPERM));
            assert_eq!(export.write(reply, 0, &response[..response.len() - 1]), Err(EINVAL));
            let mut result = [0; USER_RESULT_BYTES + USER_WINDOW_RECT_BYTES];
            if include_payload {
                assert_eq!(export.write(reply, 0, response), Ok(response.len()));
                let expected = &response[4..];
                assert_eq!(export.read(send, USER_MESSAGE_BYTES as u64, &mut result), Ok(expected.len()));
                assert_eq!(&result[..expected.len()], expected);
            } else {
                assert_eq!(export.write(reply, 0, &response[..USER_REPLY_BYTES]), Ok(USER_REPLY_BYTES));
                assert_eq!(export.read(send, USER_MESSAGE_BYTES as u64, &mut result), Ok(USER_RESULT_BYTES));
                assert_eq!(&result[..4], &crate::EIO.to_le_bytes());
            }
            export.close(send);
        }
    }

    #[test]
    fn window_queries_check_identity_and_use_a_scalar_reply() {
        check_scalar_window_query(USER_QUERY_WINDOW_VISIBILITY, 1);
        check_scalar_window_query(USER_QUERY_WINDOW_ENABLED, 1);
        check_scalar_window_query(USER_QUERY_WINDOW_PARENT, 0xfedc_ba98);
        check_scalar_window_query(USER_QUERY_WINDOW_CHILD, 1);
    }

    #[test]
    fn detaching_a_foreign_window_discards_its_surface_and_in_flight_upload() {
        let visible = Cell::new((0, 0));
        let enabled = Cell::new(false);
        let mut layers = std::boxed::Box::new(ChildLayers::new());
        let mut export = GraphicsExport::new(Probe {
            visible: &visible, enabled: &enabled, graphics: true, staging: [0; HGC_FRAME_BYTES],
        }, || Ok(42)).with_child_layers(&mut layers);
        let parent = export.windows.reserve(10).unwrap();
        let child = export.windows.reserve(20).unwrap();
        export.windows.publish(parent).unwrap();
        export.windows.publish(child).unwrap();
        export.windows.set_structural_parent(20, child, (10, parent)).unwrap();
        export.windows.replace_top_level(10, [Ok(TopLevelUpdate {
            id: parent, group: 0, raise: false, labels: None, tile_origin: None,
            pointer_bounds: Some([0, 0, 8, 8]),
        })].into_iter()).unwrap();

        let display = export.open_io(GraphicsNode::Hgc, O_WRONLY, 10).unwrap();
        assert_eq!(export.write(display, 0, &[0; HGC_FRAME_BYTES]), Ok(HGC_FRAME_BYTES));
        let mut header = [0; 20];
        for (field, word) in header.chunks_exact_mut(4).zip([child, 0, 0, 8, 2]) {
            field.copy_from_slice(&word.to_le_bytes());
        }
        let layer = export.open_io(GraphicsNode::ChildLayer, O_WRONLY, 20).unwrap();
        export.write(layer, 0, &header).unwrap();
        export.write(layer, 20, &[0xff, 0xff]).unwrap();
        export.close(layer);
        assert_eq!(visible.get().0, 0xff);
        let pending = export.open_io(GraphicsNode::ChildLayer, O_WRONLY, 20).unwrap();
        export.write(pending, 0, &header).unwrap();
        export.write(pending, 20, &[0xff]).unwrap();
        let writer = export.open_io(GraphicsNode::WindowIdentity, O_WRONLY, 20).unwrap();
        let mut detach = [0; 12];
        detach[..4].copy_from_slice(&child.to_le_bytes());
        assert_eq!(export.write(writer, 0, &detach), Ok(detach.len()));
        assert_eq!(visible.get().0, 0);
        assert_eq!(export.write(pending, 21, &[0xff]), Err(EBADF));
        assert!(export.windows.owns(20, child));
    }

    #[test]
    fn child_layers_clip_and_commit_without_exposing_partial_base_or_layer_uploads() {
        let visible = Cell::new((0, 0));
        let enabled = Cell::new(false);
        let mut layers = std::boxed::Box::new(ChildLayers::new());
        let mut export = GraphicsExport::new(Probe {
            visible: &visible, enabled: &enabled, graphics: true, staging: [0; HGC_FRAME_BYTES],
        }, || Ok(42)).with_child_layers(&mut layers);
        let parent = export.windows.reserve(10).unwrap();
        let child = export.windows.reserve(20).unwrap();
        export.windows.publish(parent).unwrap();
        export.windows.publish(child).unwrap();
        export.windows.set_structural_parent(20, child, (10, parent)).unwrap();
        export.windows.replace_top_level(10, core::iter::once(Ok(TopLevelUpdate {
            id: parent, group: 0, raise: false, labels: None, tile_origin: None, pointer_bounds: Some([0, 0, 4, 3]),
        }))).unwrap();

        let display = export.open_io(GraphicsNode::Hgc, O_WRONLY, 10).unwrap();
        let mut base = [0; HGC_FRAME_BYTES];
        base[0] = 0xa1;
        assert_eq!(export.write(display, 0, &base), Ok(base.len()));
        assert_eq!(export.write(display, HGC_FRAME_BYTES as u64, &[0x42]), Ok(1));

        let mut header = [0; 20];
        for (field, word) in header.chunks_exact_mut(4).zip([child, 2, 0, 6, 2]) {
            field.copy_from_slice(&word.to_le_bytes());
        }
        let foreign = export.open_io(GraphicsNode::ChildLayer, O_WRONLY, 10).unwrap();
        assert_eq!(export.write(foreign, 0, &header), Err(EPERM));
        export.close(foreign);
        let partial = export.open_io(GraphicsNode::ChildLayer, O_WRONLY, 20).unwrap();
        assert_eq!(export.write(partial, 0, &header), Ok(header.len()));
        assert_eq!(export.write(partial, 20, &[0xff]), Ok(1));
        assert_eq!(visible.get(), (0xa1, 0));
        export.close(partial);

        let upload = export.open_io(GraphicsNode::ChildLayer, O_WRONLY, 20).unwrap();
        assert_eq!(export.write(upload, 0, &header), Ok(header.len()));
        assert_eq!(export.write(upload, 20, &[0xff, 0xff]), Ok(2));
        export.close(upload);
        assert_eq!(visible.get(), (0xb1, 0));

        let mut masked = [0; super::super::USER_CHILD_LAYER_MASKED_HEADER_BYTES];
        masked[..header.len()].copy_from_slice(&header);
        masked[header.len()..].copy_from_slice(&super::super::USER_CHILD_LAYER_MASKED.to_le_bytes());
        let upload = export.open_io(GraphicsNode::ChildLayer, O_WRONLY, 20).unwrap();
        assert_eq!(export.write(upload, 0, &masked), Ok(masked.len()));
        assert_eq!(export.write(upload, 24, &[0x40, 0xff]), Ok(2));
        assert_eq!(visible.get(), (0xb1, 0));
        assert_eq!(export.write(upload, 26, &[0x80]), Ok(1));
        assert_eq!(visible.get(), (0xb1, 0));
        assert_eq!(export.write(upload, 27, &[0x00]), Ok(1));
        assert_eq!(visible.get(), (0x81, 0));
        export.close(upload);

        let nested = export.windows.reserve(30).unwrap();
        export.windows.publish(nested).unwrap();
        export.windows.set_structural_parent(30, nested, (20, child)).unwrap();
        for (field, word) in header.chunks_exact_mut(4).zip([nested, 1, 0, 5, 1]) {
            field.copy_from_slice(&word.to_le_bytes());
        }
        let upload = export.open_io(GraphicsNode::ChildLayer, O_WRONLY, 30).unwrap();
        assert_eq!(export.write(upload, 0, &header), Ok(header.len()));
        assert_eq!(export.write(upload, header.len() as u64, &[0xf0]), Ok(1));
        export.close(upload);
        assert_eq!(visible.get(), (0xa1, 0));

        let front = export.windows.reserve(40).unwrap();
        export.windows.publish(front).unwrap();
        export.windows.set_structural_parent(40, front, (10, parent)).unwrap();
        for (process, id) in [(20, child), (30, nested), (40, front)] {
            let writer = export.open_io(GraphicsNode::WindowIdentity, O_WRONLY, process).unwrap();
            let mut packet = [0; 21];
            packet[0] = USER_CHILD_POINTER_BOUNDS_UPDATE;
            for (field, word) in packet[1..].chunks_exact_mut(4).zip([id, 1, 0, 4, 1]) {
                field.copy_from_slice(&word.to_le_bytes());
            }
            assert_eq!(export.write(writer, 0, &packet), Ok(packet.len()));
            export.close(writer);
        }
        for (field, word) in header.chunks_exact_mut(4).zip([front, 2, 0, 4, 1]) {
            field.copy_from_slice(&word.to_le_bytes());
        }
        let upload = export.open_io(GraphicsNode::ChildLayer, O_WRONLY, 40).unwrap();
        assert_eq!(export.write(upload, 0, &header), Ok(header.len()));
        assert_eq!(export.write(upload, header.len() as u64, &[0]), Ok(1));
        export.close(upload);

        let mut raise = [0; 5];
        raise[0] = USER_CHILD_RAISE;
        raise[1..].copy_from_slice(&child.to_le_bytes());
        let wrong_owner = export.open_io(GraphicsNode::WindowIdentity, O_WRONLY, 40).unwrap();
        assert_eq!(export.write(wrong_owner, 0, &raise), Err(EPERM));
        export.close(wrong_owner);
        let owner = export.open_io(GraphicsNode::WindowIdentity, O_WRONLY, 20).unwrap();
        for (process, target, visible_byte) in [(40u32, front, 0x81), (30, nested, 0xa1)] {
            if target == nested {
                assert_eq!(export.write(owner, 0, &raise), Ok(raise.len()));
            }
            assert_eq!(visible.get(), (visible_byte, 0));
            export.enqueue_hardware_pointer(2, 0, 1, 1).unwrap();
            let SessionInput::Pointer(pointer) = export.input.take(process, false).unwrap() else { panic!() };
            assert_eq!(pointer.target, target);

            let query = export.open_io(GraphicsNode::FindWindow, O_RDWR, 10).unwrap();
            let mut request = [0; 9];
            request[0] = super::super::USER_WINDOW_FIND_POINT;
            request[1..5].copy_from_slice(&2i32.to_le_bytes());
            assert_eq!(export.write(query, 0, &request), Ok(request.len()));
            let mut identity = [0; 8];
            assert_eq!(export.read(query, request.len() as u64, &mut identity), Ok(8));
            assert_eq!(identity[..4], process.to_le_bytes());
            assert_eq!(identity[4..], target.to_le_bytes());
            export.close(query);
        }
        export.close(owner);
        export.reset_process(40);
        export.reset_process(30);
        assert_eq!(visible.get(), (0x81, 0));
        export.reset_process(20);
        assert_eq!(visible.get(), (0xa1, 0));
        assert_eq!(export.write(display, HGC_FRAME_BYTES as u64 + 1, &base[1..]), Ok(base.len() - 1));
        assert_eq!(visible.get(), (0x42, 0));
    }

    #[test]
    fn base_child_coverage_commits_with_the_complete_frame() {
        let visible = Cell::new((0, 0));
        let enabled = Cell::new(false);
        let mut layers = std::boxed::Box::new(ChildLayers::new());
        let mut export = GraphicsExport::new(Probe {
            visible: &visible, enabled: &enabled, graphics: true, staging: [0; HGC_FRAME_BYTES],
        }, || Ok(42)).with_child_layers(&mut layers);
        let [root, foreign, local] = [10, 20, 10].map(|process| {
            let id = export.windows.reserve(process).unwrap();
            export.windows.publish(id).unwrap();
            id
        });
        export.windows.set_structural_parent(20, foreign, (10, root)).unwrap();
        export.windows.set_structural_parent(10, local, (10, root)).unwrap();
        let pointer = export.open_io(GraphicsNode::WindowIdentity, O_WRONLY, 20).unwrap();
        let mut pointer_bounds = [0; 21];
        pointer_bounds[0] = USER_CHILD_POINTER_BOUNDS_UPDATE;
        for (field, word) in pointer_bounds[1..].chunks_exact_mut(4).zip([foreign, 1, 0, 3, 1]) {
            field.copy_from_slice(&word.to_le_bytes());
        }
        assert_eq!(export.write(pointer, 0, &pointer_bounds), Ok(pointer_bounds.len()));
        export.close(pointer);
        let local_pointer = export.open_io(GraphicsNode::WindowIdentity, O_WRONLY, 10).unwrap();
        pointer_bounds[1..5].copy_from_slice(&local.to_le_bytes());
        assert_eq!(export.write(local_pointer, 0, &pointer_bounds), Ok(pointer_bounds.len()));
        export.windows.replace_top_level(10, core::iter::once(Ok(TopLevelUpdate {
            id: root, group: 0, raise: false, labels: None, tile_origin: None, pointer_bounds: Some([0, 0, 4, 3]),
        }))).unwrap();
        let display = export.open_io(GraphicsNode::Hgc, O_WRONLY, 10).unwrap();
        let base = [0; HGC_FRAME_BYTES];
        assert_eq!(export.write(display, 0, &base), Ok(base.len()));

        let upload = export.open_io(GraphicsNode::ChildLayer, O_WRONLY, 20).unwrap();
        let mut header = [0; 20];
        for (field, word) in header.chunks_exact_mut(4).zip([foreign, 1, 0, 3, 1]) {
            field.copy_from_slice(&word.to_le_bytes());
        }
        assert_eq!(export.write(upload, 0, &header), Ok(header.len()));
        assert_eq!(export.write(upload, 20, &[0xc0]), Ok(1));
        export.close(upload);
        assert_eq!(visible.get(), (0x60, 0));

        let query_point = |export: &mut GraphicsExport<'_, Probe<'_>>, expected: &[(u32, u32)]| {
            let query = export.open_io(GraphicsNode::FindWindow, O_RDWR, 10).unwrap();
            let mut request = [0; 9];
            request[0] = super::super::USER_WINDOW_FIND_POINT;
            request[1..5].copy_from_slice(&1i32.to_le_bytes());
            assert_eq!(export.write(query, 0, &request), Ok(request.len()));
            let mut offset = request.len() as u64;
            let mut identity = [0; 8];
            for &(process, window) in expected {
                assert_eq!(export.read(query, offset, &mut identity), Ok(8));
                assert_eq!(identity[..4], process.to_le_bytes());
                assert_eq!(identity[4..], window.to_le_bytes());
                offset += identity.len() as u64;
            }
            assert_eq!(export.read(query, offset, &mut identity), Ok(0));
            export.close(query);
        };
        let mut packet = [0; 41];
        packet[0] = USER_BASE_COVERAGE;
        for (field, word) in packet[1..].chunks_exact_mut(4).zip([local, 1, 0, 2, 1].into_iter().cycle()) {
            field.copy_from_slice(&word.to_le_bytes());
        }
        let foreign_writer = export.open_io(GraphicsNode::WindowIdentity, O_WRONLY, 20).unwrap();
        assert_eq!(export.write(foreign_writer, 0, &packet), Err(EPERM));
        export.close(foreign_writer);
        let local_writer = export.open_io(GraphicsNode::WindowIdentity, O_WRONLY, 10).unwrap();
        assert_eq!(export.write(local_writer, 0, &packet), Ok(packet.len()));
        assert_eq!(export.write(display, base.len() as u64, &base[..1]), Ok(1));
        assert_eq!(export.write(local_writer, 0, &[USER_BASE_COVERAGE]), Err(EBUSY));
        export.redraw_child_layers(false);
        assert_eq!(visible.get(), (0x60, 0));
        query_point(&mut export, &[(20, foreign), (10, root)]);
        export.enqueue_hardware_pointer(1, 0, 0, 0).unwrap();
        let SessionInput::Pointer(pointer) = export.input.take(20, false).unwrap() else { panic!() };
        assert_eq!(pointer.target, foreign);
        assert_eq!(export.write(display, base.len() as u64 + 1, &base[1..]), Ok(base.len() - 1));
        assert_eq!(visible.get(), (0x20, 0));
        query_point(&mut export, &[(10, local), (20, foreign), (10, root)]);
        export.enqueue_hardware_pointer(1, 0, 0, 0).unwrap();
        let SessionInput::Pointer(pointer) = export.input.take(10, false).unwrap() else { panic!() };
        assert_eq!(pointer.target, local);

        export.windows.update_capture(20, foreign, true).unwrap();
        export.enqueue_hardware_pointer(1, 0, 0, 0).unwrap();
        let SessionInput::Pointer(pointer) = export.input.take(20, false).unwrap() else { panic!() };
        assert_eq!(pointer.target, 0);
        export.windows.update_capture(20, foreign, false).unwrap();
        pointer_bounds[5..].fill(0);
        assert_eq!(export.write(local_pointer, 0, &pointer_bounds), Ok(pointer_bounds.len()));
        export.enqueue_hardware_pointer(1, 0, 0, 0).unwrap();
        let SessionInput::Pointer(pointer) = export.input.take(20, false).unwrap() else { panic!() };
        assert_eq!(pointer.target, foreign);

        for (field, word) in pointer_bounds[1..].chunks_exact_mut(4).zip([local, 1, 0, 3, 1]) {
            field.copy_from_slice(&word.to_le_bytes());
        }
        assert_eq!(export.write(local_pointer, 0, &pointer_bounds), Ok(pointer_bounds.len()));
        let foreign_pointer = export.open_io(GraphicsNode::WindowIdentity, O_WRONLY, 20).unwrap();
        pointer_bounds[1..5].copy_from_slice(&foreign.to_le_bytes());
        pointer_bounds[5..].fill(0);
        assert_eq!(export.write(foreign_pointer, 0, &pointer_bounds), Ok(pointer_bounds.len()));
        export.enqueue_hardware_pointer(1, 0, 0, 0).unwrap();
        let SessionInput::Pointer(pointer) = export.input.take(10, false).unwrap() else { panic!() };
        assert_eq!(pointer.target, 0);
        for (field, word) in pointer_bounds[1..].chunks_exact_mut(4).zip([foreign, 1, 0, 3, 1]) {
            field.copy_from_slice(&word.to_le_bytes());
        }
        assert_eq!(export.write(foreign_pointer, 0, &pointer_bounds), Ok(pointer_bounds.len()));
        export.close(foreign_pointer);
        export.close(local_pointer);

        assert_eq!(export.write(display, (2 * base.len()) as u64, &base), Ok(base.len()));
        assert_eq!(visible.get(), (0x60, 0));
        query_point(&mut export, &[(20, foreign), (10, root)]);
    }

    #[test]
    fn a_top_level_pointer_offer_falls_through_only_after_the_owner_declines() {
        let visible = Cell::new((0, 0));
        let enabled = Cell::new(false);
        let mut export = GraphicsExport::new(Probe {
            visible: &visible,
            enabled: &enabled,
            graphics: true,
            staging: [0; HGC_FRAME_BYTES],
        }, || Ok(42));
        let [back, front] = [10, 20].map(|process| {
            let id = export.windows.reserve(process).unwrap();
            export.windows.publish(id).unwrap();
            export.windows.replace_top_level(process, core::iter::once(Ok(TopLevelUpdate {
                id, group: 0, raise: true, labels: None, tile_origin: None, pointer_bounds: Some([0, 0, 4, 3]),
            }))).unwrap();
            id
        });
        let front_input = export.open_io(GraphicsNode::UserInput, O_RDONLY, 20).unwrap();
        let front_reply = export.open_io(GraphicsNode::WindowIdentity, O_WRONLY, 20).unwrap();
        let back_input = export.open_io(GraphicsNode::UserInput, O_RDONLY, 10).unwrap();
        let back_reply = export.open_io(GraphicsNode::WindowIdentity, O_WRONLY, 10).unwrap();
        for decline in [0, 1] {
            export.enqueue_hardware_pointer(1, 2, 1, 1).unwrap();
            let mut reply = [0; 5 + SESSION_KEY_BYTES];
            reply[0] = USER_POINTER_REPLY;
            reply[1] = decline;
            assert_eq!(export.read(front_input, 0, &mut reply[5..]), Ok(SESSION_KEY_BYTES));
            let Some(SessionInput::Pointer(sample)) = SessionInput::from_bytes(reply[5..].try_into().unwrap()) else { panic!() };
            assert_eq!((sample.target, sample.target_subtree), (front, true));
            let mut bytes = [0; SESSION_KEY_BYTES];
            assert_eq!(export.read(back_input, 0, &mut bytes), Err(EAGAIN));
            assert_eq!(export.write(front_reply, 0, &reply), Ok(reply.len()));
            if decline == 0 {
                assert_eq!(export.read(back_input, 0, &mut bytes), Err(EAGAIN));
            } else {
                assert_eq!(export.read(back_input, 0, &mut bytes), Ok(bytes.len()));
                assert_eq!(SessionInput::from_bytes(bytes), Some(SessionInput::Pointer(SessionPointer {
                    process: 10, target: back, target_subtree: true, ..sample
                })));
            }
        }
        for (action, buttons) in [(1, 1), (2, 0)] {
            export.enqueue_hardware_pointer(1, 2, action, buttons).unwrap();
        }
        for _ in 0..2 {
            let mut reply = [0; 5 + SESSION_KEY_BYTES];
            reply[0] = USER_POINTER_REPLY;
            reply[1] = 1;
            assert_eq!(export.read(front_input, 0, &mut reply[5..]), Ok(SESSION_KEY_BYTES));
            assert_eq!(export.write(front_reply, 0, &reply), Ok(reply.len()));
        }
        for (action, buttons) in [(1, 1), (2, 0)] {
            let mut accepted = [0; 5 + SESSION_KEY_BYTES];
            accepted[0] = USER_POINTER_REPLY;
            assert_eq!(export.read(back_input, 0, &mut accepted[5..]), Ok(SESSION_KEY_BYTES));
            let Some(SessionInput::Pointer(sample)) = SessionInput::from_bytes(accepted[5..].try_into().unwrap()) else { panic!() };
            assert_eq!((sample.target, sample.action, sample.buttons, sample.time_us), (back, action, buttons, 42));
            assert_eq!(export.write(back_reply, 0, &accepted), Ok(accepted.len()));
        }

        export.enqueue_hardware_pointer(1, 2, 1, 1).unwrap();
        let next = SessionInput::Key(SessionKey {
            process: 10, window: back, virtual_key: 65, scan: 0x9e, modifiers: 0, time_us: 42,
        });
        for _ in 0..29 {
            export.input.push(next).unwrap();
        }
        assert_eq!(export.input.push(next), Err(EAGAIN));
        export.enqueue_hardware_pointer(2, 2, 0, 1).unwrap();

        let mut reply = [0; 5 + SESSION_KEY_BYTES];
        reply[0] = USER_POINTER_REPLY;
        reply[1] = 1;
        assert_eq!(export.read(front_input, 0, &mut reply[5..]), Ok(SESSION_KEY_BYTES));
        assert_eq!(export.write(front_reply, 0, &reply), Ok(reply.len()));
        let mut bytes = [0; SESSION_KEY_BYTES];
        assert_eq!(export.read(back_input, 0, &mut bytes), Ok(bytes.len()));
        let Some(SessionInput::Pointer(sample)) = SessionInput::from_bytes(bytes) else { panic!() };
        assert_eq!((sample.target, sample.action, sample.buttons), (back, 1, 1));
        assert_eq!(export.input.push(next), Err(EAGAIN));
        reply[1] = 0;
        reply[5..].copy_from_slice(&bytes);
        assert_eq!(export.read(front_input, 0, &mut bytes), Err(EAGAIN));
        assert_eq!(export.write(back_reply, 0, &reply), Ok(reply.len()));
        assert_eq!(export.read(front_input, 0, &mut bytes), Ok(bytes.len()));
        let Some(SessionInput::Pointer(motion)) = SessionInput::from_bytes(bytes) else { panic!() };
        assert_eq!((motion.target, motion.x, motion.action), (front, 2, 0));
        let other_front_window = export.windows.reserve(20).unwrap();
        export.windows.publish(other_front_window).unwrap();
        export.release_window(20, front, None).unwrap();
        reply[1] = 1;
        reply[5..].copy_from_slice(&bytes);
        assert_eq!(export.write(front_reply, 0, &reply), Ok(reply.len()));
        assert_eq!(export.input.pending_bytes(10, false), 30 * SESSION_KEY_BYTES);
    }

    #[test]
    fn pointer_reply_continues_one_authentic_sample_through_remaining_branches() {
        let visible = Cell::new((0, 0));
        let enabled = Cell::new(false);
        let mut export = GraphicsExport::new(Probe {
            visible: &visible, enabled: &enabled, graphics: true, staging: [0; HGC_FRAME_BYTES],
        }, || Ok(42));
        let [root, back, middle, front] = [10, 20, 30, 40].map(|process| {
            let id = export.windows.reserve(process).unwrap();
            export.windows.publish(id).unwrap();
            id
        });
        for (process, id) in [(20, back), (30, middle), (40, front)] {
            export.windows.set_structural_parent(process, id, (10, root)).unwrap();
            let writer = export.open_io(GraphicsNode::WindowIdentity, O_WRONLY, process).unwrap();
            let mut packet = [0; 21];
            packet[0] = USER_CHILD_POINTER_BOUNDS_UPDATE;
            for (field, word) in packet[1..].chunks_exact_mut(4).zip([id, 0, 0, 4, 3]) {
                field.copy_from_slice(&word.to_le_bytes());
            }
            assert_eq!(export.write(writer, 0, &packet), Ok(packet.len()));
            export.close(writer);
        }
        export.windows.replace_top_level(10, core::iter::once(Ok(TopLevelUpdate {
            id: root, group: 0, raise: false, labels: None, tile_origin: None, pointer_bounds: Some([0, 0, 4, 3]),
        }))).unwrap();
        export.enqueue_hardware_pointer(1, 2, 3, 2).unwrap();
        for (process, id) in [(40, front), (30, middle), (20, back)] {
            let reader = export.open_io(GraphicsNode::UserInput, O_RDONLY, process).unwrap();
            let writer = export.open_io(GraphicsNode::WindowIdentity, O_WRONLY, process).unwrap();
            let mut packet = [0; 5 + SESSION_KEY_BYTES];
            packet[0] = USER_POINTER_REPLY;
            packet[1] = 1;
            assert_eq!(export.read(reader, 0, &mut packet[5..]), Ok(SESSION_KEY_BYTES));
            let wire = packet[5..].try_into().unwrap();
            assert_eq!(SessionInput::from_bytes(wire), Some(SessionInput::Pointer(SessionPointer {
                process, capture: 0, target: id, target_subtree: false, x: 1, y: 2, action: 3, buttons: 2, swapped: false, time_us: 42,
            })));
            if process == 40 {
                let wrong = export.open_io(GraphicsNode::WindowIdentity, O_WRONLY, 10).unwrap();
                assert_eq!(export.write(wrong, 0, &packet), Err(EPERM));
                export.close(wrong);
                packet[5 + 12] = 3;
                assert_eq!(export.write(writer, 0, &packet), Err(ENOENT));
                packet[5..].copy_from_slice(&wire);
            }
            if process == 20 {
                export.windows.update_capture(10, root, true).unwrap();
            }
            assert_eq!(export.write(writer, 0, &packet), Ok(packet.len()));
            assert_eq!(export.write(writer, 0, &packet), Err(ENOENT));
            export.close(reader);
            export.close(writer);
        }
        let reader = export.open_io(GraphicsNode::UserInput, O_RDONLY, 10).unwrap();
        let mut bytes = [0; SESSION_KEY_BYTES];
        assert_eq!(export.read(reader, 0, &mut bytes), Ok(bytes.len()));
        assert_eq!(SessionInput::from_bytes(bytes), Some(SessionInput::Pointer(SessionPointer {
            process: 10, capture: root, target: 0, target_subtree: false, x: 1, y: 2, action: 3, buttons: 2, swapped: false, time_us: 42,
        })));
        assert_eq!(export.read(reader, 0, &mut bytes), Err(EAGAIN));

        export.windows.update_capture(10, root, false).unwrap();
        export.enqueue_hardware_pointer(1, 2, 0, 0).unwrap();
        let reader = export.open_io(GraphicsNode::UserInput, O_RDONLY, 40).unwrap();
        let writer = export.open_io(GraphicsNode::WindowIdentity, O_WRONLY, 40).unwrap();
        let mut accepted = [0; 5 + SESSION_KEY_BYTES];
        accepted[0] = USER_POINTER_REPLY;
        assert_eq!(export.read(reader, 0, &mut accepted[5..]), Ok(SESSION_KEY_BYTES));
        assert_eq!(export.write(writer, 0, &accepted), Ok(accepted.len()));
        accepted[1] = 1;
        assert_eq!(export.write(writer, 0, &accepted), Err(ENOENT));
        assert_eq!(export.input.take(30, false), Err(EAGAIN));
        export.close(reader);
        export.close(writer);

        export.enqueue_hardware_pointer(1, 2, 1, 1).unwrap();
        for (process, id) in [(40, front), (30, middle), (20, back), (10, root)] {
            let reader = export.open_io(GraphicsNode::UserInput, O_RDONLY, process).unwrap();
            let writer = export.open_io(GraphicsNode::WindowIdentity, O_WRONLY, process).unwrap();
            assert_eq!(export.read(reader, 0, &mut accepted[5..]), Ok(SESSION_KEY_BYTES));
            let wire = accepted[5..].try_into().unwrap();
            assert_eq!(SessionInput::from_bytes(wire), Some(SessionInput::Pointer(SessionPointer {
                process, capture: 0, target: id, target_subtree: false, x: 1, y: 2, action: 1, buttons: 1, swapped: false, time_us: 42,
            })));
            assert_eq!(export.write(writer, 0, &accepted), Ok(accepted.len()));
            export.close(reader);
            export.close(writer);
        }
        for process in [10, 20, 30, 40] {
            assert_eq!(export.input.take(process, false), Err(EAGAIN));
        }
    }

    #[test]
    fn foreign_child_pointer_routing_respects_capture_and_top_level_occlusion() {
        let visible = Cell::new((0, 0));
        let enabled = Cell::new(false);
        let mut layers = std::boxed::Box::new(ChildLayers::new());
        let mut export = GraphicsExport::new(Probe {
            visible: &visible, enabled: &enabled, graphics: true, staging: [0; HGC_FRAME_BYTES],
        }, || Ok(42)).with_child_layers(&mut layers);
        let [root, child, overlay] = [10, 20, 30].map(|process| {
            let id = export.windows.reserve(process).unwrap();
            export.windows.publish(id).unwrap();
            id
        });
        export.windows.set_structural_parent(20, child, (10, root)).unwrap();
        let writer = export.open_io(GraphicsNode::WindowIdentity, O_WRONLY, 20).unwrap();
        let mut packet = [0; 21];
        packet[0] = USER_CHILD_POINTER_BOUNDS_UPDATE;
        for (field, word) in packet[1..].chunks_exact_mut(4).zip([child, 10, 10, 30, 30]) {
            field.copy_from_slice(&word.to_le_bytes());
        }
        assert_eq!(export.write(writer, 0, &packet), Ok(packet.len()));
        let top = |id, group, pointer_bounds| TopLevelUpdate {
            id, group, raise: false, labels: None, tile_origin: None, pointer_bounds: Some(pointer_bounds),
        };
        export.windows.replace_top_level(10, core::iter::once(Ok(top(root, 0, [0, 0, 40, 40])))).unwrap();
        export.enqueue_hardware_pointer(20, 20, 1, 1).unwrap();
        let SessionInput::Pointer(pointer) = export.input.take(20, false).unwrap() else { panic!() };
        assert_eq!(pointer.target, child);

        let _display = export.open_io(GraphicsNode::Hgc, O_WRONLY, 10).unwrap();
        let mut header = [0; super::super::USER_CHILD_LAYER_MASKED_HEADER_BYTES];
        for (field, word) in header.chunks_exact_mut(4).zip([
            child, 20, 20, 22, 21, super::super::USER_CHILD_LAYER_MASKED,
        ]) {
            field.copy_from_slice(&word.to_le_bytes());
        }
        let layer = export.open_io(GraphicsNode::ChildLayer, O_WRONLY, 20).unwrap();
        assert_eq!(export.write(layer, 0, &header), Ok(header.len()));
        assert_eq!(export.write(layer, header.len() as u64, &[0]), Ok(1));
        export.enqueue_hardware_pointer(21, 20, 2, 0).unwrap();
        let SessionInput::Pointer(pointer) = export.input.take(20, false).unwrap() else { panic!() };
        assert_eq!(pointer.target, child);
        assert_eq!(export.write(layer, header.len() as u64 + 1, &[0x80]), Ok(1));
        export.close(layer);
        export.enqueue_hardware_pointer(20, 20, 1, 1).unwrap();
        let SessionInput::Pointer(pointer) = export.input.take(20, false).unwrap() else { panic!() };
        assert_eq!(pointer.target, child);
        let nested = export.windows.reserve(40).unwrap();
        export.windows.publish(nested).unwrap();
        export.windows.set_structural_parent(40, nested, (20, child)).unwrap();
        let writer = export.open_io(GraphicsNode::WindowIdentity, O_WRONLY, 40).unwrap();
        for (field, word) in packet[1..].chunks_exact_mut(4).zip([nested, 20, 20, 22, 21]) {
            field.copy_from_slice(&word.to_le_bytes());
        }
        assert_eq!(export.write(writer, 0, &packet), Ok(packet.len()));
        export.enqueue_hardware_pointer(20, 20, 1, 1).unwrap();
        let SessionInput::Pointer(pointer) = export.input.take(40, false).unwrap() else { panic!() };
        assert_eq!(pointer.target, nested);
        export.enqueue_hardware_pointer(21, 20, 2, 0).unwrap();
        assert_eq!(export.input.take(20, false), Err(EAGAIN));
        assert_eq!(export.input.take(40, false), Err(EAGAIN));
        let SessionInput::Pointer(pointer) = export.input.take(10, false).unwrap() else { panic!() };
        assert_eq!(pointer.target, 0);

        for (x, expected) in [(20i32, &[(40, nested), (20, child), (10, root)][..]), (21, &[(10, root)][..])] {
            let query = export.open_io(GraphicsNode::FindWindow, O_RDWR, 10).unwrap();
            let mut request = [super::super::USER_WINDOW_FIND_POINT; 9];
            request[1..5].copy_from_slice(&x.to_le_bytes());
            request[5..].copy_from_slice(&20i32.to_le_bytes());
            assert_eq!(export.write(query, 0, &request), Ok(request.len()));
            let mut offset = request.len() as u64;
            let mut identity = [0; 8];
            for &(process, id) in expected {
                assert_eq!(export.read(query, offset, &mut identity), Ok(8));
                assert_eq!(identity[..4], u32::to_le_bytes(process));
                assert_eq!(identity[4..], id.to_le_bytes());
                offset += identity.len() as u64;
            }
            assert_eq!(export.read(query, offset, &mut identity), Ok(0));
            export.close(query);
        }

        export.windows.replace_top_level(30, core::iter::once(Ok(top(overlay, 2, [0, 0, 40, 40])))).unwrap();
        export.enqueue_hardware_pointer(20, 20, 2, 0).unwrap();
        assert_eq!(export.input.take(20, false), Err(EAGAIN));
        let SessionInput::Pointer(pointer) = export.input.take(30, false).unwrap() else { panic!() };
        assert_eq!((pointer.target, pointer.target_subtree), (overlay, true));
        export.windows.update_capture(20, child, true).unwrap();
        export.enqueue_hardware_pointer(21, 20, 1, 1).unwrap();
        let SessionInput::Pointer(pointer) = export.input.take(20, false).unwrap() else { panic!() };
        assert_eq!(pointer.target, 0);
    }

    #[test]
    fn client_bounds_updates_are_owned_and_coalesce_for_foreign_children() {
        use crate::session_calls::USER_PARENT_CLIENT_CHANGED;
        let visible = Cell::new((0, 0));
        let enabled = Cell::new(false);
        let mut export = GraphicsExport::new(Probe {
            visible: &visible,
            enabled: &enabled,
            graphics: true,
            staging: [0; HGC_FRAME_BYTES],
        }, || Ok(19));
        let [parent, child, local] = [10, 20, 10].map(|process| {
            let id = export.windows.reserve(process).unwrap();
            export.windows.publish(id).unwrap();
            id
        });
        export.windows.set_structural_parent(20, child, (10, parent)).unwrap();
        export.windows.set_structural_parent(10, local, (10, parent)).unwrap();
        let writer = export.open_io(GraphicsNode::WindowIdentity, O_WRONLY, 10).unwrap();
        let foreign_writer = export.open_io(GraphicsNode::WindowIdentity, O_WRONLY, 20).unwrap();
        let receive = export.open_io(GraphicsNode::UserSend, O_RDONLY, 20).unwrap();
        let local_receive = export.open_io(GraphicsNode::UserSend, O_RDONLY, 10).unwrap();
        let mut packet = [0; 21];
        let bounds = |bytes: &mut [u8; 21], [left, top, right, bottom]: [i32; 4]| {
            bytes[0] = USER_CLIENT_BOUNDS_UPDATE;
            for (field, word) in bytes[1..].chunks_exact_mut(4).zip([parent, left as u32, top as u32, right as u32, bottom as u32]) {
                field.copy_from_slice(&word.to_le_bytes());
            }
        };
        bounds(&mut packet, [0, 0, 20, 20]);
        assert_eq!(export.write(foreign_writer, 0, &packet), Err(EPERM));
        assert_eq!(export.write(writer, 0, &packet), Ok(packet.len()));
        let latest = [-20, 6, 62, 71];
        bounds(&mut packet, latest);
        assert_eq!(export.write(writer, 0, &packet), Ok(packet.len()));
        assert!(export.stat_open(GraphicsNode::UserSend, receive).unwrap().st_size > 0);
        let mut notice = [0; USER_CALL_BYTES + USER_WINDOW_RECT_BYTES];
        assert_eq!(export.read(receive, 0, &mut notice[..USER_CALL_BYTES]), Err(EINVAL));
        assert_eq!(export.read(receive, 0, &mut notice), Ok(notice.len()));
        assert_eq!(&notice[..4], &[0; 4]);
        let message = SessionMessage { process: 20, window: child, id: USER_PARENT_CLIENT_CHANGED, wparam: parent, lparam: 10 };
        assert_eq!(&notice[4..USER_CALL_BYTES], &message.to_bytes());
        for (field, word) in notice[USER_CALL_BYTES..].chunks_exact(4).zip(latest) {
            assert_eq!(field, &word.to_le_bytes());
        }
        assert_eq!(export.write(writer, 0, &packet), Ok(packet.len()));
        assert_eq!(export.read(receive, 0, &mut notice), Err(EAGAIN));
        assert_eq!(export.read(local_receive, 0, &mut notice), Err(EAGAIN));
    }

    #[test]
    fn foreign_parent_loss_notifies_the_child_process_on_release_and_reset() {
        use crate::session_calls::USER_DESTROY_ORPHANED_CHILD;
        let visible = Cell::new((0, 0));
        let enabled = Cell::new(false);
        let mut export = GraphicsExport::new(Probe {
            visible: &visible,
            enabled: &enabled,
            graphics: true,
            staging: [0; HGC_FRAME_BYTES],
        }, || Ok(19));
        let [first, child, second, replacement] = [10, 20, 10, 30].map(|process| {
            let id = export.windows.reserve(process).unwrap();
            export.windows.publish(id).unwrap();
            id
        });
        let node = GraphicsNode::UserSend;
        let receive = export.open_io(node, O_RDONLY, 20).unwrap();
        let other_receive = export.open_io(node, O_RDONLY, 30).unwrap();
        let owner_send = export.open_io(node, O_RDWR, 30).unwrap();
        let release = export.open_io(GraphicsNode::WindowIdentity, O_WRONLY, 10).unwrap();
        let mut incoming = [0; USER_CALL_BYTES];
        export.windows.set_structural_parent(20, child, (10, first)).unwrap();
        let forged = SessionMessage { process: 20, window: child, id: USER_DESTROY_ORPHANED_CHILD, wparam: 0, lparam: 0 };
        assert_eq!(export.write(owner_send, 0, &forged.to_bytes()), Err(EINVAL));
        assert_eq!(export.stat_open(node, receive).unwrap().st_size, 0);
        assert_eq!(export.write(release, 0, &first.to_le_bytes()), Ok(4));
        assert_eq!(export.stat_open(node, receive).unwrap().st_size, USER_CALL_BYTES as i64);
        assert_eq!(export.stat_open(node, other_receive).unwrap().st_size, 0);
        assert_eq!(export.read(receive, 0, &mut incoming[..4]), Err(EINVAL));
        assert_eq!(export.read(receive, 0, &mut incoming), Ok(USER_CALL_BYTES));
        assert_eq!(&incoming[..4], &[0; 4]);
        assert_eq!(&incoming[4..], &forged.to_bytes());
        assert_eq!(export.read(receive, 0, &mut incoming), Err(EAGAIN));

        export.windows.set_structural_parent(20, child, (10, second)).unwrap();
        export.reset_process(10);
        assert_eq!(export.stat_open(node, receive).unwrap().st_size, USER_CALL_BYTES as i64);
        assert_eq!(export.read(receive, 0, &mut incoming), Ok(USER_CALL_BYTES));
        export.reset_process(10);
        assert_eq!(export.read(receive, 0, &mut incoming), Err(EAGAIN));

        let last = export.windows.reserve(10).unwrap();
        export.windows.publish(last).unwrap();
        export.windows.set_structural_parent(20, child, (10, last)).unwrap();
        export.reset_process(10);
        export.windows.set_structural_parent(20, child, (30, replacement)).unwrap();
        assert_eq!(export.read(receive, 0, &mut incoming), Err(EAGAIN));
    }

    #[test]
    fn size_box_command_requires_its_registered_structural_parent() {
        use crate::session_calls::USER_SIZE_BOX_COMMAND;
        let visible = Cell::new((0, 0));
        let enabled = Cell::new(false);
        let mut export = GraphicsExport::new(Probe {
            visible: &visible,
            enabled: &enabled,
            graphics: true,
            staging: [0; HGC_FRAME_BYTES],
        }, || Ok(19));
        let [parent, child, unrelated] = [10, 20, 10].map(|process| {
            let id = export.windows.reserve(process).unwrap();
            export.windows.publish(id).unwrap();
            id
        });
        export.windows.set_structural_parent(20, child, (10, parent)).unwrap();
        let caller = export.open_io(GraphicsNode::UserSend, O_RDWR, 20).unwrap();
        let foreign = export.open_io(GraphicsNode::UserSend, O_RDWR, 10).unwrap();
        let receiver = export.open_io(GraphicsNode::UserSend, O_RDONLY, 10).unwrap();
        let mut request = [0; USER_MESSAGE_BYTES + USER_WINDOW_RECT_BYTES];
        let mut message = SessionMessage { process: 10, window: unrelated, id: USER_SIZE_BOX_COMMAND, wparam: 0xf004, lparam: 0 };
        request[..USER_MESSAGE_BYTES].copy_from_slice(&message.to_bytes());
        for (field, word) in request[USER_MESSAGE_BYTES..].chunks_exact_mut(4).zip([child, 0, (-90_000_i32) as u32, 130_000]) {
            field.copy_from_slice(&word.to_le_bytes());
        }
        assert_eq!(export.write(caller, 0, &request), Err(EPERM));
        message.window = parent;
        request[..USER_MESSAGE_BYTES].copy_from_slice(&message.to_bytes());
        assert_eq!(export.write(foreign, 0, &request), Err(EPERM));
        assert_eq!(export.write(caller, 0, &request), Ok(request.len()));
        let mut delivered = [0; USER_CALL_BYTES + USER_WINDOW_RECT_BYTES];
        assert_eq!(export.read(receiver, 0, &mut delivered), Ok(delivered.len()));
        assert_eq!(&delivered[4..USER_CALL_BYTES], &message.to_bytes());
        assert_eq!(&delivered[USER_CALL_BYTES..USER_CALL_BYTES + 4], &child.to_le_bytes());
        assert_eq!(&delivered[USER_CALL_BYTES + 4..USER_CALL_BYTES + 8], &20u32.to_le_bytes());
        assert_eq!(&delivered[USER_CALL_BYTES + 8..], &request[USER_MESSAGE_BYTES + 8..]);
    }

    #[test]
    fn foreign_popup_ownership_validates_mixed_cycles_and_notifies_the_popup_process() {
        use crate::session_calls::{
            USER_DESTROY_ORPHANED_CHILD, USER_POPUP_OWNER_CLOSED, USER_POPUP_OWNER_OPENED,
            USER_POPUP_OWNER_UPDATE, USER_POPUP_OWNER_VISIBILITY, USER_WINDOW_RELATION_UPDATE,
        };
        let visible = Cell::new((0, 0));
        let enabled = Cell::new(false);
        let mut export = GraphicsExport::new(Probe {
            visible: &visible,
            enabled: &enabled,
            graphics: true,
            staging: [0; HGC_FRAME_BYTES],
        }, || Ok(19));
        let [owner, popup, child, replacement] = [10, 20, 20, 30].map(|process| {
            let id = export.windows.reserve(process).unwrap();
            export.windows.publish(id).unwrap();
            id
        });
        let node = GraphicsNode::WindowIdentity;
        let popup_writer = export.open_io(node, O_WRONLY, 20).unwrap();
        let owner_writer = export.open_io(node, O_WRONLY, 10).unwrap();
        let reader = export.open_io(GraphicsNode::UserSend, O_RDONLY, 20).unwrap();
        let packet = |kind, fields: &[u32], output: &mut [u8]| {
            output[0] = kind;
            for (field, word) in output[1..].chunks_exact_mut(4).zip(fields) {
                field.copy_from_slice(&word.to_le_bytes());
            }
        };
        let mut link = [0; 13];
        packet(USER_POPUP_OWNER_UPDATE, &[popup, 10, owner], &mut link);
        assert_eq!(export.write(owner_writer, 0, &link), Err(EPERM));
        assert_eq!(export.write(popup_writer, 0, &link), Ok(link.len()));
        assert_eq!(export.windows.structural_parent((20, popup)), None);
        assert_eq!(export.windows.parent_or_owner((20, popup)), Some((10, owner)));
        export.windows.set_structural_parent(20, child, (20, popup)).unwrap();
        assert_eq!(export.windows.set_structural_parent(10, owner, (20, child)), Err(EINVAL));
        packet(USER_POPUP_OWNER_UPDATE, &[owner, 20, child], &mut link);
        assert_eq!(export.write(owner_writer, 0, &link), Err(EINVAL));

        let mut role = [0; 17];
        packet(USER_WINDOW_RELATION_UPDATE, &[popup, 10, owner, 1], &mut role);
        assert_eq!(export.write(owner_writer, 0, &role), Err(EPERM));
        assert_eq!(export.write(popup_writer, 0, &role), Ok(role.len()));
        assert_eq!(export.windows.structural_parent((20, popup)), Some((10, owner)));
        assert_eq!(export.windows.parent_or_owner((20, popup)), Some((10, owner)));
        packet(USER_WINDOW_RELATION_UPDATE, &[popup, 20, child, 0], &mut role);
        assert_eq!(export.write(popup_writer, 0, &role), Err(EINVAL));
        assert_eq!(export.windows.structural_parent((20, popup)), Some((10, owner)));
        packet(USER_WINDOW_RELATION_UPDATE, &[popup, 10, owner, 0], &mut role);
        assert_eq!(export.write(popup_writer, 0, &role), Ok(role.len()));
        assert_eq!(export.windows.structural_parent((20, popup)), None);
        assert_eq!(export.windows.parent_or_owner((20, popup)), Some((10, owner)));

        let mut bytes = [0; USER_CALL_BYTES];
        let mut visibility = [0; 9];
        for (show, id) in [(0, USER_POPUP_OWNER_CLOSED), (1, USER_POPUP_OWNER_OPENED)] {
            packet(USER_POPUP_OWNER_VISIBILITY, &[owner, show], &mut visibility);
            assert_eq!(export.write(popup_writer, 0, &visibility), Err(EPERM));
            assert_eq!(export.write(owner_writer, 0, &visibility), Ok(visibility.len()));
            assert_eq!(export.read(reader, 0, &mut bytes), Ok(USER_CALL_BYTES));
            assert_eq!(&bytes[..4], &[0; 4]);
            assert_eq!(&bytes[4..], &SessionMessage { process: 20, window: popup, id, wparam: owner, lparam: 10 }.to_bytes());
        }
        assert_eq!(export.write(owner_writer, 0, &owner.to_le_bytes()), Ok(4));
        assert_eq!(export.read(reader, 0, &mut bytes), Ok(USER_CALL_BYTES));
        assert_eq!(SessionMessage::from_bytes(bytes[4..].try_into().unwrap()).id, USER_DESTROY_ORPHANED_CHILD);

        packet(USER_POPUP_OWNER_UPDATE, &[popup, 30, replacement], &mut link);
        assert_eq!(export.write(popup_writer, 0, &link), Ok(link.len()));
        export.reset_process(30);
        packet(USER_POPUP_OWNER_UPDATE, &[popup, 0, 0], &mut link);
        assert_eq!(export.write(popup_writer, 0, &link), Ok(link.len()));
        assert_eq!(export.read(reader, 0, &mut bytes), Err(EAGAIN));
    }

    #[test]
    fn foreign_child_cursor_skips_local_and_removed_children() {
        let visible = Cell::new((0, 0));
        let enabled = Cell::new(false);
        let mut export = GraphicsExport::new(Probe {
            visible: &visible,
            enabled: &enabled,
            graphics: true,
            staging: [0; HGC_FRAME_BYTES],
        }, || Ok(19));
        let [root, local, first, second] = [10, 10, 20, 30].map(|process| {
            let id = export.windows.reserve(process).unwrap();
            export.windows.publish(id).unwrap();
            id
        });
        for (process, child) in [(10, local), (20, first), (30, second)] {
            export.windows.set_structural_parent(process, child, (10, root)).unwrap();
        }
        let query = |export: &mut GraphicsExport<'_, Probe<'_>>, after, expected: [u32; 2]| {
            let send = export.open_io(GraphicsNode::UserSend, O_RDWR, 10).unwrap();
            let request = SessionMessage {
                process: 10, window: root, id: USER_QUERY_FOREIGN_CHILD, wparam: after, lparam: 0,
            };
            assert_eq!(export.write(send, 0, &SessionMessage { lparam: 1, ..request }.to_bytes()), Err(EINVAL));
            assert_eq!(export.write(send, 0, &request.to_bytes()), Ok(USER_MESSAGE_BYTES));
            let mut result = [0; USER_RESULT_BYTES + 8];
            assert_eq!(export.read(send, USER_MESSAGE_BYTES as u64, &mut result), Ok(result.len()));
            assert_eq!(&result[..USER_RESULT_BYTES], &[0; USER_RESULT_BYTES]);
            for (field, word) in result[USER_RESULT_BYTES..].chunks_exact(4).zip(expected) {
                assert_eq!(field, &word.to_le_bytes());
            }
            export.close(send);
        };
        query(&mut export, 0, [20, first]);
        export.reset_process(20);
        query(&mut export, first, [30, second]);
        query(&mut export, second, [0, 0]);
    }

    #[test]
    fn session_ancestry_follows_live_structural_parents_across_processes() {
        let visible = Cell::new((0, 0));
        let enabled = Cell::new(false);
        let mut export = GraphicsExport::new(Probe {
            visible: &visible,
            enabled: &enabled,
            graphics: true,
            staging: [0; HGC_FRAME_BYTES],
        }, || Ok(19));
        let [root, middle, leaf] = [10, 20, 30].map(|process| {
            let id = export.windows.reserve(process).unwrap();
            export.windows.publish(id).unwrap();
            id
        });
        let [root_writer, middle_writer, leaf_writer] = [10, 20, 30].map(|process| {
            export.open_io(GraphicsNode::WindowIdentity, O_WRONLY, process).unwrap()
        });
        let edge = |child, process, parent| {
            let mut bytes = [0; 12];
            for (field, value) in bytes.chunks_exact_mut(4).zip([child, process, parent]) {
                field.copy_from_slice(&u32::to_le_bytes(value));
            }
            bytes
        };
        assert_eq!(export.write(root_writer, 0, &edge(middle, 10, root)), Err(EPERM));
        assert_eq!(export.write(middle_writer, 0, &edge(middle, 20, root)), Err(ENOENT));
        assert_eq!(export.write(middle_writer, 1, &edge(middle, 10, root)), Err(EINVAL));
        assert_eq!(export.write(middle_writer, 0, &edge(middle, 10, root)), Ok(12));
        assert_eq!(export.write(leaf_writer, 0, &edge(leaf, 20, middle)), Ok(12));
        assert_eq!(export.write(root_writer, 0, &edge(root, 30, leaf)), Err(EINVAL));
        let query = |export: &mut GraphicsExport<'_, Probe<'_>>, parent_process, parent_id, expected: u32| {
            let send = export.open_io(GraphicsNode::UserSend, O_RDWR, 10).unwrap();
            let request = SessionMessage {
                process: 30, window: leaf, id: USER_QUERY_SESSION_ANCESTOR,
                wparam: parent_id, lparam: parent_process,
            };
            assert_eq!(export.write(send, 0, &request.to_bytes()), Ok(USER_MESSAGE_BYTES));
            let mut result = [0; USER_RESULT_BYTES];
            assert_eq!(export.read(send, USER_MESSAGE_BYTES as u64, &mut result), Ok(result.len()));
            assert_eq!(&result[..4], &[0; 4]);
            assert_eq!(&result[4..], &expected.to_le_bytes());
            export.close(send);
        };
        let get_parent = |export: &mut GraphicsExport<'_, Probe<'_>>, process: u32, id: u32| {
            let parent_query = SessionMessage {
                process: 30, window: leaf, id: USER_QUERY_WINDOW_PARENT, wparam: USER_PARENT_IDENTITY, lparam: 0,
            };
            let send = export.open_io(GraphicsNode::UserSend, O_RDWR, 10).unwrap();
            assert_eq!(export.write(send, 0, &parent_query.to_bytes()), Ok(USER_MESSAGE_BYTES));
            let mut result = [0; USER_RESULT_BYTES + 8];
            assert_eq!(export.read(send, USER_MESSAGE_BYTES as u64, &mut result), Ok(result.len()));
            assert_eq!(&result[..USER_RESULT_BYTES], &[0; USER_RESULT_BYTES]);
            assert_eq!(&result[USER_RESULT_BYTES..][..4], &process.to_le_bytes());
            assert_eq!(&result[USER_RESULT_BYTES + 4..], &id.to_le_bytes());
            export.close(send);
        };
        get_parent(&mut export, 20, middle);

        query(&mut export, 10, root, 1);
        query(&mut export, 20, middle, 1);
        query(&mut export, 30, leaf, 0);
        export.reset_process(20);
        get_parent(&mut export, 0, 0);
        query(&mut export, 10, root, 0);
        query(&mut export, 20, middle, 0);
    }

    fn check_scalar_window_query(query_id: u32, scalar: u32) {
        let visible = Cell::new((0, 0));
        let enabled = Cell::new(false);
        let mut export = GraphicsExport::new(Probe {
            visible: &visible,
            enabled: &enabled,
            graphics: true,
            staging: [0; HGC_FRAME_BYTES],
        }, || Ok(19));
        let caller = export.windows.reserve(10).unwrap();
        let target = export.windows.reserve(20).unwrap();
        for id in [caller, target] {
            export.windows.publish(id).unwrap();
        }
        let send = export.open_io(GraphicsNode::UserSend, O_RDWR, 10).unwrap();
        let receive = export.open_io(GraphicsNode::UserSend, O_RDONLY, 20).unwrap();
        let reply = export.open_io(GraphicsNode::UserSend, O_WRONLY, 20).unwrap();
        let other = export.open_io(GraphicsNode::UserSend, O_WRONLY, 10).unwrap();
        let post = export.open_io(GraphicsNode::UserEvent, O_WRONLY, 10).unwrap();
        let wparam = if query_id == USER_QUERY_WINDOW_CHILD {
            let ancestor = export.windows.reserve(20).unwrap();
            export.windows.publish(ancestor).unwrap();
            ancestor
        } else {
            0
        };
        let request = SessionMessage { process: 20, window: target, id: query_id, wparam, lparam: 0 };
        assert_eq!(export.write(post, 0, &request.to_bytes()), Err(EINVAL));
        let invalid_wparam = if query_id == USER_QUERY_WINDOW_PARENT { 2 } else { u32::from(wparam == 0) };
        let malformed = SessionMessage { wparam: invalid_wparam, ..request };
        assert_eq!(export.write(send, 0, &malformed.to_bytes()), Err(EINVAL));
        if query_id == USER_QUERY_WINDOW_CHILD {
            assert_eq!(export.write(send, 0, &SessionMessage { wparam: caller, ..request }.to_bytes()), Err(ENOENT));
        }
        assert_eq!(export.write(send, 0, &SessionMessage { lparam: 1, ..request }.to_bytes()), Err(EINVAL));
        assert_eq!(export.write(send, 0, &SessionMessage { process: 10, ..request }.to_bytes()), Err(ENOENT));
        assert_eq!(export.write(send, 0, &request.to_bytes()), Ok(USER_MESSAGE_BYTES));
        let mut incoming = [0; USER_CALL_BYTES];
        assert_eq!(export.read(receive, 0, &mut incoming), Ok(incoming.len()));
        assert_eq!(&incoming[4..], &request.to_bytes());
        let mut response = [0; USER_REPLY_BYTES];
        response[..4].copy_from_slice(&incoming[..4]);
        response[8..].copy_from_slice(&scalar.to_le_bytes());
        assert_eq!(export.write(other, 0, &response), Err(EPERM));
        assert_eq!(export.write(reply, 0, &response), Ok(response.len()));
        let mut result = [0; USER_RESULT_BYTES];
        assert_eq!(export.read(send, USER_MESSAGE_BYTES as u64, &mut result), Ok(result.len()));
        assert_eq!(&result, &response[4..]);
    }

    #[test]
    fn pmqueue_posts_cross_processes_and_report_selected_readiness() {
        let visible = Cell::new((0, 0));
        let enabled = Cell::new(false);
        let mut export = GraphicsExport::new(Probe {
            visible: &visible,
            enabled: &enabled,
            graphics: true,
            staging: [0; HGC_FRAME_BYTES],
        }, || Ok(42_000));
        let node = export.walk(GraphicsNode::Standard(DeviceNode::Root), b"pmqueue").unwrap();
        assert_eq!(export.stat(node).st_rdev, PM_QUEUE_RDEV);
        assert_eq!(export.open_io(node, O_RDWR, 0).err(), Some(EPERM));
        let receiver = export.open_io(node, O_RDWR, 10).unwrap();
        let sender = export.open_io(node, O_WRONLY, 20).unwrap();
        assert_eq!(export.write(receiver, 0, &pm_queue::bind(5, 1)), Ok(8));
        let mut handle = [0; 4];
        assert_eq!(export.read(receiver, 0, &mut handle), Ok(4));
        let handle = u32::from_le_bytes(handle);
        assert_eq!(export.stat_open(node, receiver).unwrap().st_size, 0);
        export.enqueue_hardware_pointer(14, 22, 0, 0).unwrap();
        let payload = pm_queue::post(handle, 0x401, 2, 3);
        assert_eq!(export.write(sender, 0, &payload), Ok(payload.len()));
        assert_eq!(export.write(receiver, 0, &pm_queue::select(0x402, 0x402, pm_queue::GET)), Ok(8));
        assert_eq!(export.stat_open(node, receiver).unwrap().st_size, 0);
        assert_eq!(export.write(receiver, 0, &pm_queue::select(0x401, 0x401, pm_queue::GET)), Ok(8));
        assert_eq!(export.stat_open(node, receiver).unwrap().st_size, pm_queue::MESSAGE_BYTES as i64);
        let mut bytes = [0; pm_queue::MESSAGE_BYTES];
        assert_eq!(export.read(receiver, 0, &mut bytes), Ok(bytes.len()));
        assert_eq!(pm_queue::Message::from_bytes(bytes), pm_queue::Message {
            window: 0, id: 0x401, first: 2, second: 3, time: 42, x: 14, y: HGC_HEIGHT as i32 - 23,
        });
        assert_eq!(export.write(receiver, 0, &pm_queue::select(0, 0, pm_queue::DESTROY)), Ok(8));
        assert_eq!(export.stat_open(node, receiver).err(), Some(EBADF));
        assert_eq!(export.write(sender, 0, &payload), Err(ENOENT));
    }

    #[test]
    fn pmqueue_rebinds_windows_within_the_process_and_preserves_enqueued_messages() {
        let visible = Cell::new((0, 0));
        let enabled = Cell::new(false);
        let mut export = GraphicsExport::new(Probe {
            visible: &visible,
            enabled: &enabled,
            graphics: true,
            staging: [0; HGC_FRAME_BYTES],
        }, || Ok(42_000));
        let node = export.walk(GraphicsNode::Standard(DeviceNode::Root), b"pmqueue").unwrap();
        let mut bound_queue = |process, thread| {
            let fid = export.open_io(node, O_RDWR, process).unwrap();
            assert_eq!(export.write(fid, 0, &pm_queue::bind(thread, 4)), Ok(8));
            let mut handle = [0; 4];
            assert_eq!(export.read(fid, 0, &mut handle), Ok(4));
            (fid, u32::from_le_bytes(handle))
        };
        let (source, original) = bound_queue(10, 5);
        let (target, destination) = bound_queue(10, 6);
        let (foreign, outsider) = bound_queue(20, 7);
        let post = export.open_io(node, O_WRONLY, 10).unwrap();
        let create = pm_queue::window_request(0, 0, pm_queue::CREATE_WINDOW, pm_queue::HWND_OBJECT);
        assert_eq!(export.write(source, 0, &create), Ok(create.len()));
        let mut reply = [0; 4];
        assert_eq!(export.read(source, 0, &mut reply), Ok(4));
        let window = u32::from_le_bytes(reply);
        let enqueue = |export: &mut GraphicsExport<'_, _>, id| {
            assert_eq!(export.write(post, 0, &pm_queue::post_window(window, id, 11, 0)), Ok(20));
        };
        let set = |hmq| pm_queue::window_request_with_value((-4i16) as u16, 4, pm_queue::SET_WINDOW_DATA, window, hmq);
        enqueue(&mut export, 0x1700);
        assert_eq!(export.windows.set_pm_capture(10, original, window), Ok(false));
        assert_eq!(export.write(foreign, 0, &set(outsider)), Err(EPERM));
        assert_eq!(export.write(source, 0, &set(outsider)), Err(EPERM));
        assert_eq!(export.windows.pm_queue(window), Some(original));
        assert_eq!(export.write(source, 0, &set(destination)), Ok(16));
        assert_eq!(export.read(source, 0, &mut reply), Ok(4));
        assert_eq!(u32::from_le_bytes(reply), 1);
        assert_eq!(export.windows.pm_capture(), Some((destination, window)));
        enqueue(&mut export, 0x1701);
        for (fid, id) in [(source, 0x1700), (target, 0x1701)] {
            let get = pm_queue::window_request(0x1700, 0x1701, pm_queue::GET, window);
            assert_eq!(export.write(fid, 0, &get), Ok(get.len()));
            let mut message = [0; pm_queue::MESSAGE_BYTES];
            assert_eq!(export.read(fid, 0, &mut message), Ok(message.len()));
            let message = pm_queue::Message::from_bytes(message);
            assert_eq!((message.window, message.id), (window, id));
        }
        let destroy = pm_queue::select(0, 0, pm_queue::DESTROY);
        assert_eq!(export.write(source, 0, &destroy), Ok(8));
        assert_eq!(export.windows.pm_queue(window), Some(destination));
        assert_eq!(export.windows.pm_capture(), Some((destination, window)));
        assert_eq!(export.write(target, 0, &destroy), Ok(8));
        assert!(!export.windows.pm_exists(window));
    }

    #[test]
    fn pmqueue_routes_window_subtrees_and_revokes_destroyed_handles() {
        let visible = Cell::new((0, 0));
        let enabled = Cell::new(false);
        let mut export = GraphicsExport::new(Probe {
            visible: &visible,
            enabled: &enabled,
            graphics: true,
            staging: [0; HGC_FRAME_BYTES],
        }, || Ok(42_000));
        let node = export.walk(GraphicsNode::Standard(DeviceNode::Root), b"pmqueue").unwrap();
        let receiver = export.open_io(node, O_RDWR, 10).unwrap();
        let other_queue = export.open_io(node, O_RDWR, 20).unwrap();
        let sender = export.open_io(node, O_WRONLY, 20).unwrap();
        for owner in [receiver, other_queue] {
            assert_eq!(export.write(owner, 0, &pm_queue::bind(5, 2)), Ok(8));
            assert_eq!(export.read(owner, 0, &mut [0; 4]), Ok(4));
        }
        let query = export.open_io(node, O_RDWR, 30).unwrap();

        let mut create = |parent| {
            let request = pm_queue::window_request(0, 0, pm_queue::CREATE_WINDOW, parent);
            assert_eq!(export.write(receiver, 0, &request), Ok(request.len()));
            let mut handle = [0; 4];
            assert_eq!(export.read(receiver, 0, &mut handle), Ok(4));
            u32::from_le_bytes(handle)
        };
        let parent = create(pm_queue::HWND_OBJECT);
        let child = create(parent);
        let sibling = create(pm_queue::HWND_OBJECT);
        let exists = pm_queue::window_relation(pm_queue::IS_WINDOW, child, 0);
        assert_eq!(export.write(query, 0, &exists), Ok(12));
        assert_eq!(export.stat_open(node, query).unwrap().st_size, 4);
        let mut reply = [0; 4];
        assert_eq!(export.read(query, 0, &mut reply), Ok(4));
        assert_eq!(u32::from_le_bytes(reply), 1);
        let relation = pm_queue::window_relation(pm_queue::IS_CHILD, child, parent);
        assert_eq!(export.write(query, 0, &relation), Ok(12));
        assert_eq!(export.read(query, 0, &mut reply), Ok(4));
        assert_eq!(u32::from_le_bytes(reply), 1);
        let get_parent = pm_queue::window_request(0x401, 0x401, pm_queue::GET, parent);
        assert_eq!(export.write(receiver, 0, &get_parent), Ok(12));
        assert_eq!(export.write(other_queue, 0, &get_parent), Err(ENOENT));
        assert_eq!(export.write(sender, 0, &pm_queue::post_window(sibling, 0x401, 1, 2)), Ok(20));
        assert_eq!(export.stat_open(node, receiver).unwrap().st_size, 0);
        let payload = pm_queue::post_window(child, 0x401, 3, 4);
        assert_eq!(export.write(sender, 0, &payload), Ok(20));
        assert_eq!(export.stat_open(node, receiver).unwrap().st_size, pm_queue::MESSAGE_BYTES as i64);
        let mut bytes = [0; pm_queue::MESSAGE_BYTES];
        assert_eq!(export.read(receiver, 0, &mut bytes), Ok(bytes.len()));
        assert_eq!(pm_queue::Message::from_bytes(bytes).window, child);
        assert_eq!(export.write(sender, 0, &payload), Ok(20));
        let destroy = pm_queue::window_request(0, 0, pm_queue::DESTROY_WINDOW, parent);
        assert_eq!(export.write(other_queue, 0, &destroy), Err(EPERM));
        assert_eq!(export.write(receiver, 0, &destroy), Ok(12));
        assert_eq!(export.write(query, 0, &exists), Ok(12));
        assert_eq!(export.read(query, 0, &mut reply), Ok(4));
        assert_eq!(u32::from_le_bytes(reply), 0);
        let map = pm_queue::window_relation(pm_queue::MAP_OFFSET, child, parent);
        assert_eq!(export.write(query, 0, &map), Err(ENOENT));
        export.close(query);
        assert_eq!(export.write(sender, 0, &payload), Err(ENOENT));
        assert_eq!(export.write(receiver, 0, &pm_queue::select(0, 0, pm_queue::GET)), Ok(8));
        assert_eq!(export.read(receiver, 0, &mut bytes), Ok(bytes.len()));
        assert_eq!(pm_queue::Message::from_bytes(bytes).window, sibling);
        assert_eq!(export.stat_open(node, receiver).unwrap().st_size, 0);
        export.close(receiver);
        assert_eq!(export.write(sender, 0, &pm_queue::post_window(sibling, 0x401, 0, 0)), Err(ENOENT));
    }

    #[test]
    fn pmqueue_window_update_rechecks_damage_and_ownership_between_callbacks() {
        let visible = Cell::new((0, 0));
        let enabled = Cell::new(false);
        let mut export = GraphicsExport::new(Probe {
            visible: &visible, enabled: &enabled, graphics: true, staging: [0; HGC_FRAME_BYTES],
        }, || Ok(0));
        let node = export.walk(GraphicsNode::Standard(DeviceNode::Root), b"pmqueue").unwrap();
        let owner = export.open_io(node, O_RDWR, 10).unwrap();
        let foreign = export.open_io(node, O_RDWR, 20).unwrap();
        let mut reply = [0; 4];
        export.write(owner, 0, &pm_queue::bind(5, 2)).unwrap();
        export.read(owner, 0, &mut reply).unwrap();
        let queue = u32::from_le_bytes(reply);
        export.write(foreign, 0, &pm_queue::bind(6, 2)).unwrap();
        export.read(foreign, 0, &mut reply).unwrap();
        let foreign_queue = u32::from_le_bytes(reply);
        let parent = export.windows.reserve_pm(10, queue, 1, 0).unwrap();
        let child = export.windows.reserve_pm(10, queue, parent, 12).unwrap();
        let other = export.windows.reserve_pm(20, foreign_queue, 1, 13).unwrap();
        export.windows.reparent_pm_window(other, parent, false).unwrap();
        for hwnd in [parent, child, other] {
            export.windows.position_pm(hwnd, [0, 0, 20, 20], true, true, 3).unwrap();
        }
        let scope = pm_queue::window_request(0, 0, pm_queue::WINDOW_UPDATE_SCOPE, parent);
        assert_eq!(export.write(foreign, 0, &scope), Err(EPERM));
        assert_eq!(export.write(owner, 0, &scope), Ok(scope.len()));
        let mut windows = [0; pm_queue::WINDOW_SCOPE_BYTES];
        assert_eq!(export.read(owner, 0, &mut windows), Ok(windows.len()));
        let fields = windows.as_chunks::<4>().0;
        assert_eq!([fields[0], fields[1], fields[2], fields[3]].map(u32::from_le_bytes), [3, parent, other, child]);

        let mut ready = |export: &mut GraphicsExport<'_, Probe<'_>>, hwnd| {
            let request = pm_queue::window_relation(pm_queue::WINDOW_UPDATE_TARGET, hwnd, parent);
            assert_eq!(export.write(owner, 0, &request), Ok(request.len()));
            assert_eq!(export.read(owner, 0, &mut reply), Ok(4));
            u32::from_le_bytes(reply)
        };
        assert_eq!(ready(&mut export, parent), 1);
        assert_eq!(ready(&mut export, child), 0);
        export.windows.set_pm_data(10, parent, -2, 4, 0xa000_0000).unwrap();
        assert_eq!(ready(&mut export, child), 1);
        export.windows.set_pm_data(10, parent, -2, 4, 0x8000_0000).unwrap();
        export.windows.validate_pm(parent, false).unwrap();
        assert_eq!(ready(&mut export, child), 1);
        assert_eq!(ready(&mut export, other), 0);
        export.windows.position_pm(child, [21, 0, 20, 20], true, false, 0).unwrap();
        assert_eq!(ready(&mut export, child), 0);
        export.windows.position_pm(parent, [HGC_WIDTH as i32, 0, 40, 20], true, false, 0).unwrap();
        export.windows.validate_pm(parent, false).unwrap();
        assert_eq!(ready(&mut export, child), 0);
        export.windows.reparent_pm_window(child, 1, false).unwrap();
        assert_eq!(ready(&mut export, child), 0);
    }

    #[test]
    fn pmqueue_takes_exact_damage_only_after_a_complete_read() {
        let visible = Cell::new((0, 0));
        let enabled = Cell::new(false);
        let mut export = GraphicsExport::new(Probe {
            visible: &visible, enabled: &enabled, graphics: true, staging: [0; HGC_FRAME_BYTES],
        }, || Ok(0));
        let node = export.walk(GraphicsNode::Standard(DeviceNode::Root), b"pmqueue").unwrap();
        let fd = export.open_io(node, O_RDWR, 10).unwrap();
        export.write(fd, 0, &pm_queue::bind(5, 2)).unwrap();
        let mut word = [0; 4];
        export.read(fd, 0, &mut word).unwrap();
        let window = export.windows.reserve_pm(10, u32::from_le_bytes(word), 1, 0).unwrap();
        export.windows.position_pm(window, [0, 0, 20, 20], true, true, 0).unwrap();
        let cut = pm_queue::validate_rectangle(window, [5, 0, 15, 20], false);
        assert_eq!(export.write(fd, 0, &cut), Ok(cut.len()));

        let take = pm_queue::window_request(0, 0, pm_queue::TAKE_DAMAGE, window);
        export.write(fd, 0, &take).unwrap();
        assert_eq!(export.read(fd, 0, &mut [0; 12]), Err(EINVAL));
        assert_eq!(export.windows.pm_damage(window), Ok(Some([0, 0, 20, 20])));
        export.write(fd, 0, &take).unwrap();
        let mut bytes = [0; pm_queue::PAINT_DAMAGE_BYTES];
        assert_eq!(export.read(fd, 0, &mut bytes), Ok(20));
        assert_eq!(&bytes[..4], &2u32.to_le_bytes());
        let rects = bytes[4..20].as_chunks::<2>().0;
        assert_eq!(core::array::from_fn::<_, 8, _>(|i| u16::from_le_bytes(rects[i])), [0, 0, 5, 20, 15, 0, 20, 20]);
        assert_eq!(export.windows.pm_damage(window), Ok(None));

        let width = HGC_WIDTH as i32 + 5;
        let height = HGC_HEIGHT as i32 + 5;
        export.windows.position_pm(window, [0, 0, width, height], true, true, 0).unwrap();
        export.windows.invalidate_pm(window, None, false).unwrap();
        export.write(fd, 0, &take).unwrap();
        assert_eq!(export.read(fd, 0, &mut bytes), Ok(12));
        let rect = bytes[4..12].as_chunks::<2>().0;
        assert_eq!(core::array::from_fn::<_, 4, _>(|i| u16::from_le_bytes(rect[i])), [0, 0, width as u16, height as u16]);
        assert_eq!(export.windows.pm_damage(window), Ok(None));

        let desktop_patch = pm_queue::invalidate(1, Some([-1, 3, 7, 9]), false);
        assert_eq!(export.write(fd, 0, &desktop_patch), Ok(desktop_patch.len()));
        assert_eq!(export.windows.pm_damage_rectangles(1), Ok(&[[0, 3, 7, 9]][..]));
        let cut = pm_queue::validate_rectangle(1, [2, 0, 4, 20], false);
        assert_eq!(export.write(fd, 0, &cut), Ok(cut.len()));
        let take_desktop = pm_queue::window_request(0, 0, pm_queue::TAKE_DAMAGE, 1);
        export.write(fd, 0, &take_desktop).unwrap();
        assert_eq!(export.read(fd, 0, &mut [0; 12]), Err(EINVAL));
        assert_eq!(export.windows.pm_damage_rectangles(1), Ok(&[[0, 3, 2, 9], [4, 3, 7, 9]][..]));
        export.write(fd, 0, &take_desktop).unwrap();
        assert_eq!(export.read(fd, 0, &mut bytes), Ok(20));
        assert_eq!(export.windows.pm_damage(1), Ok(None));

        let hidden = export.windows.reserve_pm(10, u32::from_le_bytes(word), 1, 0).unwrap();
        for target in [2, hidden] {
            let take = pm_queue::window_request(0, 0, pm_queue::TAKE_DAMAGE, target);
            export.write(fd, 0, &take).unwrap();
            assert_eq!(export.read(fd, 0, &mut bytes), Ok(4));
            assert_eq!(&bytes[..4], &[0; 4]);
        }
    }

    #[test]
    fn pm_resize_batch_copies_clean_pixels_and_invalidates_only_exposed_area() {
        use super::super::pm_window_dc::{span_header, READ_SPAN, WRITE_SPAN};
        let visible = Cell::new((0, 0));
        let enabled = Cell::new(false);
        let mut layers = std::boxed::Box::new(ChildLayers::new());
        let mut export = GraphicsExport::new(Probe {
            visible: &visible, enabled: &enabled, graphics: true, staging: [0; HGC_FRAME_BYTES],
        }, || Ok(42_000)).with_sysmem(crate::SharedRam::allocate).with_child_layers(&mut layers);
        let owner = export.open_io(GraphicsNode::PmQueue, O_RDWR, 40).unwrap();
        export.write(owner, 0, &pm_queue::bind(3, 8)).unwrap();
        let mut field = [0; 4];
        export.read(owner, 0, &mut field).unwrap();
        let queue = u32::from_le_bytes(field);
        let window = export.windows.reserve_pm(40, queue, 1, 0).unwrap();
        export.windows.position_pm(window, [10, 10, 10, 10], true, false, 0).unwrap();
        let dc = export.open_io(GraphicsNode::PmWindowDc { window, cached: false }, O_RDWR, 40).unwrap();
        let write = [&span_header(WRITE_SPAN, 2, 2, 3)[..], &[1, 1, 1]].concat();
        assert_eq!(export.write(dc, 0, &write), Ok(write.len()));
        export.windows.invalidate_pm(window, Some([3, 2, 4, 3]), false).unwrap();
        let setup = pm_queue::window_request(1, 1 | pm_queue::RESIZE_POSITION_BATCH, pm_queue::BEGIN_POSITION_BATCH, 0);
        export.write(owner, 0, &setup).unwrap();
        let placement = pm_queue::position_fields(window, [10, 10, 15, 14], true, true, 0, pm_queue::PmFramePlacement::Unchanged);
        let copy = pm_queue::PmResizeCopy { source: [0, 0], target: [0, 4], size: [10, 10] }.fields();
        let chunk = [&pm_queue::POSITION_BATCH_CHUNK[..], &placement, &copy].concat();
        assert_eq!(export.write(owner, 0, &chunk), Ok(chunk.len()));
        let read = span_header(READ_SPAN, 2, 6, 3);
        assert_eq!(export.write(dc, 0, &read), Ok(read.len()));
        let mut pels = [0xff; 3];
        assert_eq!(export.read(dc, 0, &mut pels), Ok(3));
        assert_eq!(pels, [1, 0, 1]);
        let dirty = export.windows.pm_damage_rectangles(window).unwrap();
        let invalid = |x, y| dirty.iter().any(|&[left, bottom, right, top]| {
            (left..right).contains(&x) && (bottom..top).contains(&y)
        });
        assert!(!invalid(2, 6) && invalid(3, 6) && !invalid(4, 6));
        assert!(invalid(0, 0) && invalid(10, 6));
    }

    #[test]
    fn pm_scroll_window_returns_damage_before_the_sync_paint_scope() {
        let visible = Cell::new((0, 0));
        let enabled = Cell::new(false);
        let mut export = GraphicsExport::new(Probe {
            visible: &visible, enabled: &enabled, graphics: true, staging: [0; HGC_FRAME_BYTES],
        }, || Ok(42_000)).with_sysmem(crate::SharedRam::allocate);
        let owner = export.open_io(GraphicsNode::PmQueue, O_RDWR, 40).unwrap();
        export.write(owner, 0, &pm_queue::bind(3, 8)).unwrap();
        let mut field = [0; 4];
        export.read(owner, 0, &mut field).unwrap();
        let queue = u32::from_le_bytes(field);
        let window = export.windows.reserve_pm(40, queue, 1, 0).unwrap();
        export.windows.position_pm(window, [0, 0, 20, 20], true, false, 0).unwrap();
        export.windows.set_pm_data(40, window, -2, 4, 0x8200_0000).unwrap();
        export.windows.validate_pm(window, false).unwrap();
        let flags = pm_queue::SW_INVALIDATERGN;
        let request = pm_queue::scroll_window(window, [3, 0], Some([0, 0, 10, 8]), None, flags);
        assert_eq!(export.write(owner, 0, &request), Ok(request.len()));
        let mut reply = [0; pm_queue::UPDATE_REGION_PAGE];
        assert_eq!(export.read(owner, 0, &mut reply), Ok(24));
        let words = reply[..24].as_chunks::<4>().0;
        assert_eq!(core::array::from_fn::<_, 6, _>(|i| i32::from_le_bytes(words[i])), [1, 0, 0, 0, 10, 8]);
        let request = pm_queue::window_request(0, 0, pm_queue::SCROLL_PAINT_SCOPE, 0);
        assert_eq!(export.write(owner, 0, &request), Ok(request.len()));
        assert_eq!(export.read(owner, 0, &mut reply), Ok(pm_queue::WINDOW_SCOPE_BYTES));
        assert_eq!(&reply[..4], &1u32.to_le_bytes());
        assert_eq!(&reply[4..8], &window.to_le_bytes());
    }

    #[test]
    fn pm_rect_invalidation_reports_the_synchronous_paint_scope() {
        let visible = Cell::new((0, 0));
        let enabled = Cell::new(false);
        let mut export = GraphicsExport::new(Probe {
            visible: &visible, enabled: &enabled, graphics: true, staging: [0; HGC_FRAME_BYTES],
        }, || Ok(42_000)).with_sysmem(crate::SharedRam::allocate);
        let owner = export.open_io(GraphicsNode::PmQueue, O_RDWR, 40).unwrap();
        export.write(owner, 0, &pm_queue::bind(3, 8)).unwrap();
        let mut field = [0; 4];
        export.read(owner, 0, &mut field).unwrap();
        let queue = u32::from_le_bytes(field);
        let window = export.windows.reserve_pm(40, queue, 1, 0).unwrap();
        export.windows.position_pm(window, [0, 0, 20, 20], true, false, 0).unwrap();
        export.windows.set_pm_data(40, window, -2, 4, 0x8200_0000).unwrap();
        let mut request = pm_queue::invalidate(window, Some([4, 6, 8, 10]), false);
        request[0] |= pm_queue::INVALIDATE_RECT_PAINT_SCOPE as u8;
        assert_eq!(export.write(owner, 0, &request), Ok(request.len()));
        let mut reply = [0; pm_queue::WINDOW_SCOPE_BYTES];
        assert_eq!(export.read(owner, 0, &mut reply), Ok(reply.len()));
        let [count, first] = reply[..8].as_chunks::<4>().0 else { unreachable!() };
        assert_eq!((u32::from_le_bytes(*count), u32::from_le_bytes(*first)), (1, window));
        assert_eq!(export.windows.pm_damage(window), Ok(Some([4, 6, 8, 10])));
    }

    #[test]
    fn pm_invalidation_upload_returns_sync_scope_after_the_complete_region() {
        let visible = Cell::new((0, 0));
        let enabled = Cell::new(false);
        let mut export = GraphicsExport::new(Probe {
            visible: &visible, enabled: &enabled, graphics: true, staging: [0; HGC_FRAME_BYTES],
        }, || Ok(42_000)).with_sysmem(crate::SharedRam::allocate);
        let owner = export.open_io(GraphicsNode::PmQueue, O_RDWR, 40).unwrap();
        export.write(owner, 0, &pm_queue::bind(3, 8)).unwrap();
        let mut field = [0; 4];
        export.read(owner, 0, &mut field).unwrap();
        let queue = u32::from_le_bytes(field);
        let target = export.windows.reserve_pm(40, queue, 1, 0).unwrap();
        export.windows.position_pm(target, [0, 0, 520, 20], true, false, 0).unwrap();
        export.windows.set_pm_data(40, target, -2, 4, 0x8200_0000).unwrap();
        export.windows.validate_pm(target, false).unwrap();
        let start = pm_queue::window_request(0, 260, pm_queue::BEGIN_INVALIDATE_REGION, target);
        let pack = |range: core::ops::Range<i32>| {
            let mut chunk = pm_queue::REGION_CHUNK.to_vec();
            for index in range {
                for coordinate in [index * 2, 0, index * 2 + 1, 20] {
                    chunk.extend_from_slice(&coordinate.to_le_bytes());
                }
            }
            chunk
        };
        let first = pack(0..250);
        let overlap = pack(249..259);
        let last = pack(250..260);
        export.write(owner, 0, &start).unwrap();
        assert_eq!(export.write(owner, 12, &first), Ok(first.len()));
        assert_eq!(export.write(owner, 12 + first.len() as u64, &overlap), Err(EINVAL));
        assert_eq!(export.windows.pm_damage(target), Ok(None));
        export.write(owner, 0, &start).unwrap();
        assert_eq!(export.write(owner, 12, &first), Ok(first.len()));
        assert_eq!(export.windows.pm_damage(target), Ok(None));
        assert_eq!(export.write(owner, 12 + first.len() as u64, &last), Ok(last.len()));
        assert_eq!(export.windows.pm_damage_rectangles(target).unwrap().len(), 260);
        let mut scope = [0; pm_queue::WINDOW_SCOPE_BYTES];
        assert_eq!(export.read(owner, 0, &mut scope[..4]), Err(EINVAL));
        assert_eq!(export.read(owner, 0, &mut scope), Ok(scope.len()));
        let records = scope.as_chunks::<4>().0;
        assert_eq!(u32::from_le_bytes(records[0]), 1);
        assert_eq!(u32::from_le_bytes(records[1]), target);
        let ready = pm_queue::window_request(0, 0, pm_queue::SYNC_PAINT_READY, target);
        export.write(owner, 0, &ready).unwrap();
        export.read(owner, 0, &mut field).unwrap();
        assert_eq!(u32::from_le_bytes(field), 1);
        export.windows.validate_pm(target, false).unwrap();
        export.write(owner, 0, &ready).unwrap();
        export.read(owner, 0, &mut field).unwrap();
        assert_eq!(u32::from_le_bytes(field), 0);
    }

    #[test]
    fn pm_invalidation_marks_foreign_sync_windows_without_dispatching_them() {
        let visible = Cell::new((0, 0));
        let enabled = Cell::new(false);
        let mut export = GraphicsExport::new(Probe {
            visible: &visible, enabled: &enabled, graphics: true, staging: [0; HGC_FRAME_BYTES],
        }, || Ok(42_000)).with_sysmem(crate::SharedRam::allocate);
        let caller = export.open_io(GraphicsNode::PmQueue, O_RDWR, 40).unwrap();
        let receiver = export.open_io(GraphicsNode::PmQueue, O_RDWR, 40).unwrap();
        let mut field = [0; 4];
        for (fd, thread) in [(caller, 8), (receiver, 9)] {
            export.write(fd, 0, &pm_queue::bind(thread, 3)).unwrap();
            export.read(fd, 0, &mut field).unwrap();
        }
        let receiver_queue = u32::from_le_bytes(field);
        let target = export.windows.reserve_pm(40, receiver_queue, 1, 0).unwrap();
        export.windows.position_pm(target, [200, 30, 50, 20], true, false, 0).unwrap();
        export.windows.set_pm_data(40, target, -2, 4, 0x8200_0000).unwrap();
        for (hwnd, children) in [(target, 0), (1, 1)] {
            export.windows.validate_pm(target, false).unwrap();
            let start = pm_queue::window_request(children, pm_queue::WHOLE_UPDATE_REGION, pm_queue::BEGIN_INVALIDATE_REGION, hwnd);
            export.write(caller, 0, &start).unwrap();
            let mut scope = [0; pm_queue::WINDOW_SCOPE_BYTES];
            assert_eq!(export.read(caller, 0, &mut scope), Ok(scope.len()));
            assert_eq!(scope, [0; pm_queue::WINDOW_SCOPE_BYTES]);
            assert_eq!(export.windows.pm_damage(target), Ok(Some([0, 0, 50, 20])));
        }
    }

    #[test]
    fn pm_validation_upload_changes_damage_only_after_the_complete_valid_region() {
        let visible = Cell::new((0, 0));
        let enabled = Cell::new(false);
        let mut export = GraphicsExport::new(Probe {
            visible: &visible, enabled: &enabled, graphics: true, staging: [0; HGC_FRAME_BYTES],
        }, || Ok(42_000)).with_sysmem(crate::SharedRam::allocate);
        let owner = export.open_io(GraphicsNode::PmQueue, O_RDWR, 40).unwrap();
        export.write(owner, 0, &pm_queue::bind(3, 8)).unwrap();
        let mut field = [0; 4];
        export.read(owner, 0, &mut field).unwrap();
        let queue = u32::from_le_bytes(field);
        let target = export.windows.reserve_pm(40, queue, 1, 0).unwrap();
        export.windows.position_pm(target, [0, 0, 520, 20], true, false, 0).unwrap();
        export.windows.invalidate_pm(target, None, false).unwrap();
        let start = pm_queue::window_request(0, 260, pm_queue::BEGIN_VALIDATE_REGION, target);
        let pack = |range: core::ops::Range<i32>| {
            let mut chunk = pm_queue::REGION_CHUNK.to_vec();
            for index in range {
                for coordinate in [index * 2, 0, index * 2 + 1, 20] {
                    chunk.extend_from_slice(&coordinate.to_le_bytes());
                }
            }
            chunk
        };
        let first = pack(0..250);
        let last = pack(250..260);
        let overlapping = pack(249..259);
        for (page, valid) in [(&overlapping, false), (&last, true)] {
            export.write(owner, 0, &start).unwrap();
            assert_eq!(export.write(owner, 12, &first), Ok(first.len()));
            assert_eq!(export.windows.pm_damage(target), Ok(Some([0, 0, 520, 20])));
            let applied = export.write(owner, 12 + first.len() as u64, page);
            assert_eq!(applied, if valid { Ok(page.len()) } else { Err(EINVAL) });
        }
        let remaining = export.windows.pm_damage_rectangles(target).unwrap();
        assert_eq!(remaining.len(), 260);
        assert!(remaining.iter().enumerate().all(|(index, rect)| {
            let x = index as i32 * 2 + 1;
            *rect == [x, 0, x + 1, 20]
        }));
    }

    #[test]
    fn pm_exclusion_snapshot_distinguishes_whole_damage_without_consuming_it() {
        let visible = Cell::new((0, 0));
        let enabled = Cell::new(false);
        let mut export = GraphicsExport::new(Probe {
            visible: &visible, enabled: &enabled, graphics: true, staging: [0; HGC_FRAME_BYTES],
        }, || Ok(42_000));
        let receiver = export.open_io(GraphicsNode::PmQueue, O_RDWR, 40).unwrap();
        let target = export.windows.reserve_pm(40, 4, 1, 0).unwrap();
        export.windows.position_pm(target, [200, 30, 50, 20], true, false, 0).unwrap();
        let request = pm_queue::window_request(0, 0, pm_queue::QUERY_EXCLUDED_DAMAGE, target);
        let mut reply = [0; pm_queue::UPDATE_REGION_HEADER + pm_queue::UPDATE_REGION_RECTANGLE];
        for (bounds, size, total) in [
            (Some([1, 2, 3, 4]), reply.len(), 1),
            (None, pm_queue::UPDATE_REGION_HEADER, pm_queue::ENTIRE_WINDOW_DAMAGE),
        ] {
            export.windows.invalidate_pm(target, bounds, false).unwrap();
            export.write(receiver, 0, &request).unwrap();
            assert_eq!(export.read(receiver, 0, &mut reply), Ok(size));
            assert_eq!(u32::from_le_bytes(reply[..4].try_into().unwrap()), total);
            assert_eq!(export.windows.pm_damage(target), Ok(Some(bounds.unwrap_or([0, 0, 50, 20]))));
        }
    }

    #[test]
    fn pmqueue_reads_an_unchanged_region_across_multiple_pages() {
        let visible = Cell::new((0, 0));
        let enabled = Cell::new(false);
        let mut export = GraphicsExport::new(Probe {
            visible: &visible, enabled: &enabled, graphics: true, staging: [0; HGC_FRAME_BYTES],
        }, || Ok(0));
        let node = export.walk(GraphicsNode::Standard(DeviceNode::Root), b"pmqueue").unwrap();
        let fd = export.open_io(node, O_RDWR, 20).unwrap();
        let window = export.windows.reserve_pm(10, 7, 1, 0).unwrap();
        export.windows.position_pm(window, [0, 0, 100_000, 20], true, false, 0).unwrap();
        for x in (70_000..70_520).step_by(2) {
            export.windows.invalidate_pm(window, Some([x, 0, x + 1, 20]), false).unwrap();
        }
        let query = pm_queue::window_request(0, 0, pm_queue::QUERY_UPDATE_REGION, window);
        assert_eq!(export.write(fd, 0, &query), Ok(query.len()));
        assert_eq!(export.read(fd, 0, &mut [0; 8]), Err(EINVAL));
        let mut page = [0; pm_queue::UPDATE_REGION_PAGE];
        let first = (page.len() - pm_queue::UPDATE_REGION_HEADER) / pm_queue::UPDATE_REGION_RECTANGLE;
        assert_eq!(export.read(fd, 0, &mut page), Ok(pm_queue::UPDATE_REGION_HEADER + first * pm_queue::UPDATE_REGION_RECTANGLE));
        let header = |page: &[u8]| {
            let (words, _) = page[..8].as_chunks::<4>();
            [u32::from_le_bytes(words[0]), u32::from_le_bytes(words[1])]
        };
        assert_eq!(header(&page), [260, 0]);

        export.windows.validate_pm(window, false).unwrap();
        export.windows.invalidate_pm(window, Some([1, 2, 3, 4]), false).unwrap();
        assert_eq!(export.read(fd, 0, &mut page), Ok(pm_queue::UPDATE_REGION_HEADER + (260 - first) * pm_queue::UPDATE_REGION_RECTANGLE));
        assert_eq!(header(&page), [260, first as u32]);
        assert_eq!(i32::from_le_bytes(page[8..12].try_into().unwrap()), 70_000 + 2 * first as i32);

        assert_eq!(export.write(fd, 0, &query), Ok(query.len()));
        assert_eq!(export.read(fd, 0, &mut page), Ok(24));
        assert_eq!(header(&page), [1, 0]);
        assert_eq!(export.windows.pm_damage(window), Ok(Some([1, 2, 3, 4])));
        export.close(fd);
    }

    #[test]
    fn pmqueue_waits_for_locked_descendants_and_reaps_process_locks() {
        let visible = Cell::new((0, 0));
        let enabled = Cell::new(false);
        let mut export = GraphicsExport::new(Probe {
            visible: &visible, enabled: &enabled, graphics: true, staging: [0; HGC_FRAME_BYTES],
        }, || Ok(0));
        let node = export.walk(GraphicsNode::Standard(DeviceNode::Root), b"pmqueue").unwrap();
        let owner = export.open_io(node, O_RDWR, 10).unwrap();
        let locker = export.open_io(node, O_RDWR, 20).unwrap();
        let other = export.open_io(node, O_RDWR, 30).unwrap();
        export.write(owner, 0, &pm_queue::bind(5, 2)).unwrap();
        let mut reply = [0; 4];
        export.read(owner, 0, &mut reply).unwrap();
        let mut create = |parent| {
            export.write(owner, 0, &pm_queue::window_request(0, 0, pm_queue::CREATE_WINDOW, parent)).unwrap();
            export.read(owner, 0, &mut reply).unwrap();
            u32::from_le_bytes(reply)
        };
        let parent = create(pm_queue::HWND_OBJECT);
        let child = create(parent);
        let lock = pm_queue::window_request(1, 0, pm_queue::LOCK_WINDOW, child);
        export.write(locker, 0, &lock).unwrap();
        export.read(locker, 0, &mut reply).unwrap();
        assert_eq!(u32::from_le_bytes(reply), child);
        let prepare = pm_queue::window_request(0, 0, pm_queue::PREPARE_WINDOW_DESTROY, parent);
        export.write(owner, 0, &prepare).unwrap();
        let mut scope = [0; pm_queue::WINDOW_SCOPE_BYTES];
        assert_eq!(export.read(owner, 0, &mut scope), Ok(scope.len()));
        assert_eq!(export.write(other, 0, &lock), Ok(lock.len()));
        assert_eq!(export.read(other, 0, &mut reply), Ok(4));
        let unlock = pm_queue::window_request(0, 0, pm_queue::LOCK_WINDOW, child);
        assert_eq!(export.write(other, 0, &unlock), Ok(unlock.len()));
        assert_eq!(export.read(other, 0, &mut reply), Ok(4));
        let destroy = pm_queue::window_request(1, 0, pm_queue::DESTROY_WINDOW, parent);
        export.write(owner, 0, &destroy).unwrap();
        assert_eq!(export.stat_open(node, owner).unwrap().st_size, 0);
        assert_eq!(export.read(owner, 0, &mut reply), Err(EAGAIN));
        assert_eq!(export.write(other, 0, &lock), Err(EBUSY));
        assert_eq!(export.write(other, 0, &unlock), Err(EPERM));
        let cancel = pm_queue::window_request(0, 0, pm_queue::CANCEL_DESTROY_WINDOW, parent);
        export.write(owner, 0, &cancel).unwrap();
        export.write(owner, 0, &destroy).unwrap();
        export.close(locker);
        assert_eq!(export.stat_open(node, owner).unwrap().st_size, 0);
        export.reset_process(20);
        assert_eq!(export.stat_open(node, owner).unwrap().st_size, 4);
        assert_eq!(export.read(owner, 0, &mut [0; 3]), Err(EINVAL));
        assert!(export.windows.pm_exists(child));
        assert_eq!(export.read(owner, 0, &mut reply), Ok(4));
        assert_eq!(u32::from_le_bytes(reply), parent);
        assert!(!export.windows.pm_exists(parent) && !export.windows.pm_exists(child));
    }

    #[test]
    fn window_dc_writes_visible_pels_immediately_and_keeps_cropped_canvas_coordinates() {
        use super::super::pm_window_dc::{span_header, READ_SPAN, WRITE_SPAN};

        let visible = Cell::new((0, 0));
        let enabled = Cell::new(false);
        let mut layers = ChildLayers::new();
        let mut export = GraphicsExport::new(Probe {
            visible: &visible, enabled: &enabled, graphics: true, staging: [0; HGC_FRAME_BYTES],
        }, || Ok(0)).with_child_layers(&mut layers);
        let root = GraphicsNode::Standard(DeviceNode::Root);
        let directory = export.walk(root, b"pmwindowdc").unwrap();
        let window = export.windows.reserve_pm(10, 20, 1, 0).unwrap();
        let handle = std::format!("{window}");
        let node = export.walk(directory, handle.as_bytes()).unwrap();
        let open = export.open_io(node, O_RDWR, 10).unwrap();
        let write = |export: &mut GraphicsExport<'_, Probe<'_>>, node, x, y, input: &[u8]| {
            let header = span_header(WRITE_SPAN, x, y, input.len() as u32);
            let request = [&header[..], input].concat();
            export.write(node, 0, &request).map(|length| length - header.len())
        };
        let read = |export: &mut GraphicsExport<'_, Probe<'_>>, node, x, y, output: &mut [u8]| {
            let header = span_header(READ_SPAN, x, y, output.len() as u32);
            assert_eq!(export.write(node, 0, &header), Ok(header.len()));
            export.read(node, 0, output)
        };
        let row = (HGC_HEIGHT - 1 - 5) * HGC_STRIDE;
        let mut pels = [0; 5];

        export.windows.position_pm(window, [-2, 0, 30, 20], true, false, 0).unwrap();
        assert_eq!(write(&mut export, open, 0, 5, &[1, 1, 1, 0, 1]), Ok(5));
        assert_eq!(read(&mut export, open, 0, 5, &mut pels), Ok(5));
        assert_eq!(pels, [0, 0, 1, 0, 1]);
        assert_eq!(export.display.staging[row], 0b1010_0000);
        assert_eq!(write(&mut export, open, 29, 5, &[1, 1]), Err(EINVAL));
        assert_eq!(write(&mut export, open, 2, 5, &[2]), Err(EINVAL));

        export.windows.position_pm(window, [-1000, 0, 1200, 20], true, false, 0).unwrap();
        assert_eq!(write(&mut export, open, 1003, 5, &[1]), Ok(1));
        assert_eq!(export.display.staging[row], 0b0001_0000);
        export.windows.position_pm(window, [-1002, 0, 1200, 20], true, false, 0).unwrap();
        assert_eq!(write(&mut export, open, 1004, 5, &[1]), Ok(1));
        assert_eq!(read(&mut export, open, 1002, 5, &mut pels), Ok(5));
        assert_eq!(pels, [0, 1, 1, 0, 0]);
        assert_eq!(export.display.staging[row], 0b0110_0000);

        export.windows.lock_pm_update(10, 20, window, [HGC_WIDTH as i32, HGC_HEIGHT as i32]).unwrap();
        assert_eq!(write(&mut export, open, 1003, 5, &[0]), Ok(1));
        assert_eq!(read(&mut export, open, 1002, 5, &mut pels), Ok(5));
        assert_eq!(pels, [0; 5]);
        assert_eq!(export.display.staging[row], 0b0110_0000);

        let desktop = export.walk(directory, b"1").unwrap();
        let desktop = export.open_io(desktop, O_RDWR, 10).unwrap();
        assert_eq!(write(&mut export, desktop, 240, 5, &[1]), Ok(1));
        assert_eq!(export.display.staging[row + 30], 0x80);
        export.destroy_pm_window(window).unwrap();
        assert_eq!(read(&mut export, desktop, 240, 5, &mut pels), Ok(5));
        assert_eq!(pels, [1, 0, 0, 0, 0]);
        assert_eq!(export.display.staging[row + 30], 0x80);
    }

    #[test]
    fn window_dc_overdraws_child_on_screen_without_changing_either_backing_surface() {
        use super::super::pm_window_dc::{span_header, READ_SPAN, WRITE_SPAN};

        let visible = Cell::new((0, 0));
        let enabled = Cell::new(false);
        let mut layers = ChildLayers::new();
        let mut export = GraphicsExport::new(Probe {
            visible: &visible, enabled: &enabled, graphics: true, staging: [0; HGC_FRAME_BYTES],
        }, || Ok(0)).with_child_layers(&mut layers);
        let root = GraphicsNode::Standard(DeviceNode::Root);
        let directory = export.walk(root, b"pmwindowdc").unwrap();
        let parent = export.windows.reserve_pm(10, 20, 1, 0).unwrap();
        let child = export.windows.reserve_pm(10, 20, parent, 12).unwrap();
        export.windows.position_pm(parent, [0, 0, 30, 20], true, false, 0).unwrap();
        export.windows.position_pm(child, [4, 5, 6, 8], true, false, 0).unwrap();
        let open = |export: &mut GraphicsExport<'_, Probe<'_>>, window| {
            let path = std::format!("{window}");
            let node = export.walk(directory, path.as_bytes()).unwrap();
            export.open_io(node, O_RDWR, 10).unwrap()
        };
        let parent_dc = open(&mut export, parent);
        let child_dc = open(&mut export, child);
        let draw = |export: &mut GraphicsExport<'_, Probe<'_>>, dc, x, y, pel| {
            let header = span_header(WRITE_SPAN, x, y, 1);
            let request = [&header[..], &[pel]].concat();
            assert_eq!(export.write(dc, 0, &request), Ok(request.len()));
        };
        let read = |export: &mut GraphicsExport<'_, Probe<'_>>, dc, x, y| {
            let header = span_header(READ_SPAN, x, y, 1);
            assert_eq!(export.write(dc, 0, &header), Ok(header.len()));
            let mut pel = [0xff];
            assert_eq!(export.read(dc, 0, &mut pel), Ok(1));
            pel[0]
        };
        let row = (HGC_HEIGHT - 1 - 5) * HGC_STRIDE;
        draw(&mut export, parent_dc, 4, 5, 0);
        draw(&mut export, child_dc, 0, 0, 0);

        draw(&mut export, parent_dc, 4, 5, 1);
        assert_eq!(read(&mut export, child_dc, 0, 0), 1);
        assert_eq!(export.display.staging[row] & 8, 8);
        draw(&mut export, parent_dc, 3, 5, 1);
        assert_eq!(read(&mut export, child_dc, 0, 0), 1);

        export.redraw_child_layers(false);
        assert_eq!(read(&mut export, child_dc, 0, 0), 0);
        export.windows.position_pm(child, [4, 5, 6, 8], false, false, 0).unwrap();
        export.redraw_child_layers(false);
        assert_eq!(read(&mut export, parent_dc, 4, 5), 0);
        assert_eq!(read(&mut export, parent_dc, 3, 5), 1);
    }

    #[test]
    fn cached_parent_clip_exposes_signed_coordinates_without_overwriting_parent_backing() {
        use super::super::pm_window_dc::{span_header, GEOMETRY_HEADER_BYTES, READ_SPAN, WRITE_SPAN};

        let visible = Cell::new((0, 0));
        let enabled = Cell::new(false);
        let mut layers = ChildLayers::new();
        let mut export = GraphicsExport::new(Probe {
            visible: &visible, enabled: &enabled, graphics: true, staging: [0; HGC_FRAME_BYTES],
        }, || Ok(0)).with_child_layers(&mut layers);
        let parent = export.windows.reserve_pm(10, 20, 1, 0).unwrap();
        let spec = PmWindowSpec { parent, style: 0x0800_0000, ..PmWindowSpec::default() };
        let child = export.windows.reserve_pm_configured(10, 20, spec).unwrap();
        export.windows.position_pm(parent, [5, 6, 15, 15], true, false, 0).unwrap();
        export.windows.position_pm(child, [3, 4, 6, 7], true, false, 0).unwrap();
        let open = |export: &mut GraphicsExport<'_, Probe<'_>>, directory, window| {
            let path = std::format!("{window}");
            let directory = export.walk(GraphicsNode::Standard(DeviceNode::Root), directory).unwrap();
            let node = export.walk(directory, path.as_bytes()).unwrap();
            export.open_io(node, O_RDWR, 10).unwrap()
        };
        let parent_dc = open(&mut export, b"pmwindowdc", parent);
        let regular = open(&mut export, b"pmwindowdc", child);
        let cached = open(&mut export, b"pmwindowps", child);
        let draw = |export: &mut GraphicsExport<'_, Probe<'_>>, dc, x, y, pel| {
            let header = span_header(WRITE_SPAN, x, y, 1);
            let request = [&header[..], &[pel]].concat();
            export.write(dc, 0, &request)
        };
        let read = |export: &mut GraphicsExport<'_, Probe<'_>>, dc, x, y| {
            let header = span_header(READ_SPAN, x, y, 1);
            assert_eq!(export.write(dc, 0, &header), Ok(header.len()));
            let mut pel = [0xff];
            assert_eq!(export.read(dc, 0, &mut pel), Ok(1));
            pel[0]
        };
        let mut record = [0; GEOMETRY_HEADER_BYTES + 8];
        assert_eq!(export.read(cached, 0, &mut record), Ok(record.len()));
        let head = record[..GEOMETRY_HEADER_BYTES].as_chunks::<4>().0;
        assert_eq!(core::array::from_fn::<_, 5, _>(|i| i32::from_le_bytes(head[i])), [6, 7, 8, 10, 1]);
        let edges = record[GEOMETRY_HEADER_BYTES..].as_chunks::<2>().0;
        assert_eq!(core::array::from_fn::<_, 4, _>(|i| u16::from_le_bytes(edges[i])), [5, 6, 20, 21]);

        // A temporary PS may be the first drawing on the display, entirely
        // outside its own canvas.
        assert!(draw(&mut export, cached, -2, -3, 1).is_ok());
        assert_eq!(read(&mut export, cached, -2, -3), 1);
        export.redraw_child_layers(true);
        assert_eq!(read(&mut export, cached, -2, -3), 0);

        assert!(draw(&mut export, parent_dc, 1, 1, 0).is_ok());
        assert_eq!(draw(&mut export, regular, -2, -3, 1), Err(EINVAL));
        assert!(draw(&mut export, cached, -2, -3, 1).is_ok());
        assert_eq!(read(&mut export, parent_dc, 1, 1), 1);
        assert!(draw(&mut export, cached, -4, -3, 1).is_ok());
        assert_eq!(read(&mut export, cached, -4, -3), 0);
        export.redraw_child_layers(false);
        assert_eq!(read(&mut export, parent_dc, 1, 1), 0);
    }

    #[test]
    fn clipped_cache_profiles_match_pm499_directions_precedence_and_update_lock() {
        use super::super::pm_window_dc::*;

        let visible = Cell::new((0, 0));
        let enabled = Cell::new(false);
        let mut export = GraphicsExport::new(Probe {
            visible: &visible, enabled: &enabled, graphics: true, staging: [0; HGC_FRAME_BYTES],
        }, || Ok(0));
        let parent = export.windows.reserve_pm(10, 20, 1, 0).unwrap();
        let spec = PmWindowSpec { parent, style: 0x3000_0000, ..PmWindowSpec::default() };
        let target = export.windows.reserve_pm_configured(10, 20, spec).unwrap();
        let front = export.windows.reserve_pm(10, 20, parent, 0).unwrap();
        let back = export.windows.reserve_pm(10, 20, parent, 0).unwrap();
        let nested = export.windows.reserve_pm(10, 20, target, 0).unwrap();
        for (window, bounds, behind) in [
            (parent, [20, 30, 100, 100], 3),
            (target, [5, 6, 15, 15], 3),
            (front, [10, 6, 6, 6], 3),
            (back, [15, 16, 5, 5], 4),
            (nested, [0, 0, 3, 3], 3),
        ] {
            export.windows.position_pm(window, bounds, true, false, behind).unwrap();
        }

        let root = GraphicsNode::Standard(DeviceNode::Root);
        let directory = export.walk(root, b"pmwindowps").unwrap();
        let node = export.walk(directory, std::format!("{target}").as_bytes()).unwrap();
        let visible = |export: &mut GraphicsExport<'_, Probe<'_>>, flags| {
            let open = export.open_io(node, O_RDWR, 10).unwrap();
            if let Some(flags) = flags {
                let setup = cache_clip(flags);
                assert_eq!(export.write(open, 0, &setup), Ok(setup.len()));
            }
            let mut record = [0; GEOMETRY_BYTES];
            let length = export.read(open, 0, &mut record).unwrap();
            export.close(open);
            let rectangles = record[GEOMETRY_HEADER_BYTES..length].as_chunks::<CLIP_RECTANGLE_BYTES>().0;
            [(26, 37), (31, 37), (35, 46), (42, 53)].map(|(x, y)| rectangles.iter().any(|rect| {
                let edges = rect.as_chunks::<2>().0;
                let [left, bottom, right, top] = core::array::from_fn(|i| u16::from_le_bytes(edges[i]));
                (left..right).contains(&x) && (bottom..top).contains(&y)
            }))
        };

        assert_eq!(visible(&mut export, None), [false, false, true, false]);
        assert_eq!(visible(&mut export, Some(0)), [true, true, true, false]);
        assert_eq!(visible(&mut export, Some(PSF_CLIPCHILDREN | PSF_PARENTCLIP | PSF_CLIPUPWARDS)),
            [false, true, true, false]);
        assert_eq!(visible(&mut export, Some(PSF_CLIPSIBLINGS | PSF_CLIPDOWNWARDS)), [true, false, true, false]);
        assert_eq!(visible(&mut export, Some(PSF_CLIPCHILDREN | PSF_CLIPSIBLINGS | PSF_PARENTCLIP)),
            [false, false, true, false]);
        assert_eq!(visible(&mut export, Some(PSF_PARENTCLIP | PSF_CLIPSIBLINGS)), [true, false, true, false]);
        assert_eq!(visible(&mut export, Some(PSF_CLIPUPWARDS)), [true, false, true, false]);
        assert_eq!(visible(&mut export, Some(PSF_CLIPDOWNWARDS)), [true, true, false, false]);
        assert_eq!(visible(&mut export, Some(PSF_PARENTCLIP | PSF_CLIPUPWARDS)), [true, true, true, true]);

        export.windows.lock_pm_update(10, 20, target, [HGC_WIDTH as i32, HGC_HEIGHT as i32]).unwrap();
        assert_eq!(visible(&mut export, Some(0)), [false; 4]);
        assert_eq!(visible(&mut export, Some(PSF_LOCKWINDOWUPDATE | PSF_CLIPCHILDREN)), [false, true, true, false]);
    }

    #[test]
    fn cached_pm_dc_fids_share_output_but_hold_independent_leases() {
        use super::super::pm_window_dc::{cache_clip, span_header, GEOMETRY_HEADER_BYTES, PSF_CLIPUPWARDS, PSF_CLIPDOWNWARDS, READ_SPAN, WRITE_SPAN};

        const MSIZE: usize = 512;
        let visible = Cell::new((0, 0));
        let enabled = Cell::new(false);
        let mut layers = ChildLayers::new();
        let mut export = GraphicsExport::new(Probe {
            visible: &visible, enabled: &enabled, graphics: true, staging: [0; HGC_FRAME_BYTES],
        }, || Ok(0)).with_child_layers(&mut layers);
        let window = export.windows.reserve_pm(10, 20, 1, 0).unwrap();
        export.windows.position_pm(window, [2, 3, 10, 10], true, false, 0).unwrap();
        let name = std::format!("{window}");
        let mut server = Session::new(export, MSIZE as u32);
        let destroy = Cell::new(false);
        let process = Cell::new(10);
        let mut frame = [0; MSIZE];
        let mut client = Client::new(&mut frame, |output: &mut [u8], length| {
            if destroy.replace(false) {
                server.tree_mut().destroy_pm_window(window).unwrap();
            }
            let mut input = [0; MSIZE];
            input[..length].copy_from_slice(&output[..length]);
            server.handle_for_process(&input[..length], output, process.get()).map_err(|_| EINVAL)
        });
        client.negotiate().unwrap();
        let (root, _) = client.attach(0, b"root", b"").unwrap();
        let walk = |client: &mut Client<'_, _>, dir: &[u8]| {
            let Walk::Complete { fid, .. } = client.walk(root, &[dir, name.as_bytes()]).unwrap() else {
                panic!("missing window raster");
            };
            fid
        };
        let open = |client: &mut Client<'_, _>, dir: &[u8]| {
            let node = walk(client, dir);
            client.open(node, O_RDWR).unwrap()
        };
        let first = open(&mut client, b"pmwindowps");
        let second = open(&mut client, b"pmwindowps");
        let persistent = open(&mut client, b"pmwindowdc");
        let setup = cache_clip(0);
        assert_eq!(client.write(persistent, 0, &setup), Err(EINVAL));
        assert_eq!(client.write(first, 0, &cache_clip(PSF_CLIPUPWARDS | PSF_CLIPDOWNWARDS)), Err(EINVAL));
        assert_eq!(client.write(first, 0, &cache_clip(0x40)), Err(EINVAL));
        assert_eq!(client.write(first, 0, &setup), Ok(setup.len()));
        assert_eq!(client.write(first, 0, &setup), Err(EBUSY));

        let geometry_handle = |client: &mut Client<'_, _>, fid| {
            let mut response = [0; GEOMETRY_HEADER_BYTES + 8];
            assert_eq!(client.read(fid, 0, &mut response), Ok(response.len()));
            u32::from_le_bytes(response[20..24].try_into().unwrap())
        };
        let saved = geometry_handle(&mut client, persistent);
        let hdc = geometry_handle(&mut client, first);
        assert_ne!(saved, hdc);
        assert_ne!(geometry_handle(&mut client, second), hdc);

        let node = walk(&mut client, b"pmwindowps");
        process.set(11);
        assert_eq!(client.open(node, O_RDWR), Err(EPERM));
        process.set(10);
        client.clunk(node).unwrap();

        let header = span_header(WRITE_SPAN, 1, 1, 2);
        let write = [&header[..], &[1, 0]].concat();
        assert_eq!(client.write(persistent, 0, &write), Ok(write.len()));
        let read_first = span_header(READ_SPAN, 1, 1, 1);
        let read_second = span_header(READ_SPAN, 1, 1, 2);
        assert_eq!(client.write(first, 0, &read_first), Ok(read_first.len()));
        assert_eq!(client.write(second, 0, &read_second), Ok(read_second.len()));
        let mut pel = [0];
        assert_eq!(client.read(first, 0, &mut pel), Ok(1));
        assert_eq!(pel, [1]);
        client.clunk(first.fid).unwrap();

        let mut pels = [0xff; 2];
        assert_eq!(client.read(second, 0, &mut pels), Ok(2));
        assert_eq!(pels, [1, 0]);
        let reopened = open(&mut client, b"pmwindowps");
        assert_ne!(geometry_handle(&mut client, reopened), hdc);
        assert_eq!(geometry_handle(&mut client, persistent), saved);

        let Walk::Complete { fid, .. } = client.walk(root, &[b"pmqueue"]).unwrap() else {
            panic!("missing PM queue");
        };
        let queue = client.open(fid, O_RDWR).unwrap();
        let mut reply = [0; 4];
        let query = pm_queue::window_request(0, 0, pm_queue::QUERY_WINDOW_DC, window);
        assert_eq!(client.write(queue, 0, &query), Ok(query.len()));
        assert_eq!(client.read(queue, 0, &mut reply), Ok(4));
        assert_eq!(u32::from_le_bytes(reply), saved);
        let inverse = pm_queue::window_request(0, 0, pm_queue::WINDOW_FROM_DC, geometry_handle(&mut client, reopened));
        assert_eq!(client.write(queue, 0, &inverse), Ok(inverse.len()));
        assert_eq!(client.read(queue, 0, &mut reply), Ok(4));
        assert_eq!(u32::from_le_bytes(reply), 0);

        destroy.set(true);
        assert_eq!(client.read(second, 0, &mut pels), Err(EBADF));
        assert_eq!(client.read(reopened, 0, &mut pels), Err(EBADF));
        assert_eq!(client.read(persistent, 0, &mut pels), Err(EBADF));
    }

    #[test]
    fn window_dc_reports_current_clipping_and_revokes_destroyed_or_closed_leases() {
        use super::super::pm_window_dc::{CLIP_RECTANGLE_BYTES, GEOMETRY_BYTES, GEOMETRY_HEADER_BYTES};

        let visible = Cell::new((0, 0));
        let enabled = Cell::new(false);
        let mut export = GraphicsExport::new(Probe {
            visible: &visible, enabled: &enabled, graphics: true, staging: [0; HGC_FRAME_BYTES],
        }, || Ok(0));
        let root = GraphicsNode::Standard(DeviceNode::Root);
        let directory = export.walk(root, b"pmwindowdc").unwrap();
        let parent = export.windows.reserve_pm(10, 20, 1, 0).unwrap();
        let child = export.windows.reserve_pm(10, 20, parent, 12).unwrap();
        export.windows.position_pm(parent, [-5, 25, 30, 40], true, false, 0).unwrap();
        export.windows.position_pm(child, [10, 5, 6, 8], true, false, 0).unwrap();
        export.windows.set_pm_data(10, parent, -2, 4, 0xa000_0000).unwrap();
        let handle = std::format!("{parent}");
        let node = export.walk(directory, handle.as_bytes()).unwrap();
        assert_eq!(export.open_io(node, O_RDWR, 11).err(), Some(EPERM));
        assert_eq!(export.open_io(node, O_RDONLY, 10).err(), Some(EACCES));
        let open = export.open_io(node, O_RDWR, 10).unwrap();
        assert_eq!(export.open_io(node, O_RDWR, 10).err(), Some(EBUSY));

        let mut record = [0; GEOMETRY_BYTES];
        assert_eq!(export.read(open, 0, &mut record), Ok(GEOMETRY_HEADER_BYTES + 4 * CLIP_RECTANGLE_BYTES));
        let head = record[..GEOMETRY_HEADER_BYTES].as_chunks::<4>().0;
        assert_eq!(core::array::from_fn::<_, 5, _>(|i| i32::from_le_bytes(head[i])), [30, 40, -5, 25, 4]);
        let hdc = u32::from_le_bytes(head[5]);
        assert_eq!(hdc % super::super::pm_window_dc::HANDLE_STEP, 1);
        assert_eq!(export.windows.query_pm_window_dc(10, parent).map(NonZeroU32::get), Some(hdc));
        assert_eq!(export.windows.pm_window_from_dc(10, hdc), Some(parent));
        assert_eq!(export.windows.query_pm_window_dc(11, parent), None);
        assert_eq!(export.windows.pm_window_from_dc(11, hdc), None);
        let rectangles = record[GEOMETRY_HEADER_BYTES..GEOMETRY_HEADER_BYTES + 4 * CLIP_RECTANGLE_BYTES]
            .as_chunks::<CLIP_RECTANGLE_BYTES>().0;
        let drawn = |x, y| rectangles.iter().any(|rect| {
            let edges = rect.as_chunks::<2>().0;
            let [l, b, r, t] = core::array::from_fn(|i| u16::from_le_bytes(edges[i]));
            (l..r).contains(&x) && (b..t).contains(&y)
        });
        assert!(drawn(0, 25));
        assert!(!drawn(5, 30));
        assert!(drawn(5, 38));
        assert!(!drawn(25, 26));

        export.windows.position_pm(parent, [50, 20, 30, 20], true, false, 0).unwrap();
        assert_eq!(export.read(open, 0, &mut record), Ok(GEOMETRY_HEADER_BYTES + 4 * CLIP_RECTANGLE_BYTES));
        let head = record[..GEOMETRY_HEADER_BYTES].as_chunks::<4>().0;
        assert_eq!(core::array::from_fn::<_, 5, _>(|i| i32::from_le_bytes(head[i])), [30, 20, 50, 20, 4]);
        export.windows.lock_pm_update(10, 20, parent, [HGC_WIDTH as i32, HGC_HEIGHT as i32]).unwrap();
        assert_eq!(export.read(open, 0, &mut record), Ok(GEOMETRY_HEADER_BYTES));
        export.windows.lock_pm_update(10, 20, 0, [HGC_WIDTH as i32, HGC_HEIGHT as i32]).unwrap();
        export.close(open);
        let current = export.open_io(node, O_RDWR, 10).unwrap();
        export.close(open);
        assert!(export.read(current, 0, &mut record).is_ok());
        assert_eq!(export.windows.pm_window_from_dc(10, hdc), None);
        let reopened = export.windows.query_pm_window_dc(10, parent).unwrap().get();
        assert_ne!(hdc, reopened);
        assert_eq!(export.windows.pm_window_from_dc(10, reopened), Some(parent));
        export.destroy_pm_window(parent).unwrap();
        assert_eq!(export.windows.pm_window_from_dc(10, reopened), None);
        assert_eq!(export.read(current, 0, &mut record), Err(EBADF));
        assert_eq!(export.open_io(node, O_RDWR, 10).err(), Some(ENOENT));

        let desktop = export.walk(directory, b"1").unwrap();
        let desktop = export.open_io(desktop, O_RDWR, 10).unwrap();
        export.reset_process(10);
        assert_eq!(export.read(desktop, 0, &mut record), Err(EBADF));
    }

    #[test]
    fn visibility_lock_serializes_geometry_and_preserves_paint_and_hidden_creation() {
        let visible = Cell::new((0, 0));
        let enabled = Cell::new(false);
        let mut export = GraphicsExport::new(Probe {
            visible: &visible, enabled: &enabled, graphics: true, staging: [0; HGC_FRAME_BYTES],
        }, || Ok(0));
        let root = GraphicsNode::Standard(DeviceNode::Root);
        let queue_node = export.walk(root, b"pmqueue").unwrap();
        let send_node = export.walk(root, b"pmsend").unwrap();
        let mut open_queue = |process, thread| {
            let fd = export.open_io(queue_node, O_RDWR, process).unwrap();
            export.write(fd, 0, &pm_queue::bind(thread, 1)).unwrap();
            let mut queue = [0; 4];
            export.read(fd, 0, &mut queue).unwrap();
            (fd, u32::from_le_bytes(queue))
        };
        let (holder, hmq) = open_queue(10, 5);
        let (other, other_hmq) = open_queue(20, 6);
        let lock = |export: &mut GraphicsExport<'_, _>, process, source, argument| {
            let fd = export.open_io(send_node, O_RDWR, process).unwrap();
            let request = pm_queue::window_relation(pm_queue::LOCK_VIS_REGIONS, argument, source);
            export.write(fd, 0, &request).unwrap();
            let mut answer = [0; pm_queue::SEND_RESULT_BYTES];
            export.read(fd, 0, &mut answer).unwrap();
            export.close(fd);
            u32::from_le_bytes(answer[..4].try_into().unwrap())
        };
        assert_eq!(lock(&mut export, 10, hmq, 1), 0);
        assert_eq!(lock(&mut export, 10, hmq, 1), 0);
        assert_eq!(lock(&mut export, 20, other_hmq, 0), EPERM);

        let create = pm_queue::window_request(0, 0, pm_queue::CREATE_WINDOW, 1);
        assert_eq!(export.write(other, 0, &create), Ok(12));
        let mut word = [0; 4];
        assert_eq!(export.read(other, 0, &mut word), Ok(4));
        let target = u32::from_le_bytes(word);
        let hidden = pm_queue::position_window(target, [0, 0, 20, 20], false, false, 0);
        assert_eq!(export.write(other, 0, &hidden), Ok(hidden.len()));
        let show = pm_queue::position_window(target, [20, 10, 20, 20], true, true, 0);
        assert_eq!(export.write(other, 0, &show), Err(EAGAIN));
        let prep = pm_queue::window_request(0, 0, pm_queue::PREPARE_WINDOW_DESTROY, target);
        assert_eq!(export.write(other, 0, &prep), Err(EAGAIN));
        let take = pm_queue::window_request(0, 0, pm_queue::TAKE_DAMAGE, target);
        assert_eq!(export.write(other, 0, &take), Ok(12));
        assert_eq!(export.read(other, 0, &mut word), Ok(4));
        assert_eq!(word, [0; 4]);

        let wait = export.open_io(send_node, O_RDWR, 20).unwrap();
        let request = pm_queue::window_relation(pm_queue::WAIT_VIS_REGIONS, 0, other_hmq);
        assert_eq!(export.write(wait, 0, &request), Ok(12));
        assert_eq!(export.stat_open(send_node, wait).unwrap().st_size, 0);
        assert_eq!(lock(&mut export, 10, hmq, 0), 0);
        assert_eq!(export.stat_open(send_node, wait).unwrap().st_size, 0);
        export.close(holder);
        assert_eq!(export.stat_open(send_node, wait).unwrap().st_size, 8);
        let mut answer = [0; pm_queue::SEND_RESULT_BYTES];
        assert_eq!(export.read(wait, 0, &mut answer), Ok(8));
        assert_eq!(answer, [0, 0, 0, 0, 1, 0, 0, 0]);
        assert_eq!(export.write(other, 0, &show), Ok(show.len()));
        assert!(export.windows.pm_visible(target));
    }

    #[test]
    fn pmsend_waits_for_update_lock_and_releases_it_when_the_holder_queue_closes() {
        let visible = Cell::new((0, 0));
        let enabled = Cell::new(false);
        let mut export = GraphicsExport::new(Probe {
            visible: &visible, enabled: &enabled, graphics: true, staging: [0; HGC_FRAME_BYTES],
        }, || Ok(0));
        let root = GraphicsNode::Standard(DeviceNode::Root);
        let queue_node = export.walk(root, b"pmqueue").unwrap();
        let send_node = export.walk(root, b"pmsend").unwrap();
        let mut open_queue = |process, thread| {
            let fd = export.open_io(queue_node, O_RDWR, process).unwrap();
            export.write(fd, 0, &pm_queue::bind(thread, 1)).unwrap();
            let mut queue = [0; 4];
            export.read(fd, 0, &mut queue).unwrap();
            (fd, u32::from_le_bytes(queue))
        };
        let (holder, hmq) = open_queue(10, 5);
        let (waiter, next_hmq) = open_queue(20, 6);
        let target = export.windows.reserve_pm(20, next_hmq, 1, 0).unwrap();
        export.windows.position_pm(target, [20, 30, 50, 60], true, true, 0).unwrap();

        let lock_desktop = pm_queue::window_relation(pm_queue::LOCK_WINDOW_UPDATE, 1, hmq);
        let foreign = export.open_io(send_node, O_RDWR, 20).unwrap();
        assert_eq!(export.write(foreign, 0, &lock_desktop), Err(EPERM));
        let first = export.open_io(send_node, O_RDWR, 10).unwrap();
        let mut result = [0; pm_queue::SEND_RESULT_BYTES];
        assert_eq!(export.write(first, 0, &lock_desktop), Ok(12));
        assert_eq!(export.read(first, 0, &mut result), Ok(8));
        assert_eq!(result, [0, 0, 0, 0, 1, 0, 0, 0]);
        export.close(first);

        let lock_target = pm_queue::window_relation(pm_queue::LOCK_WINDOW_UPDATE, target, next_hmq);
        assert_eq!(export.write(foreign, 0, &lock_target), Ok(12));
        assert_eq!(export.stat_open(send_node, foreign).unwrap().st_size, 0);
        assert_eq!(export.read(foreign, 0, &mut result), Err(EAGAIN));
        let take = pm_queue::window_request(0, 0, pm_queue::TAKE_DAMAGE, target);
        assert_eq!(export.write(waiter, 0, &take), Ok(12));
        let mut paint = [0; 12];
        assert_eq!(export.read(waiter, 0, &mut paint), Ok(12));
        assert_eq!(&paint[..4], &pm_queue::PAINT_LOCKED.to_le_bytes());
        assert_eq!(&paint[4..8], &(-20i32).to_le_bytes());
        assert_eq!(&paint[8..], &(-30i32).to_le_bytes());
        assert_eq!(export.windows.pm_damage(target), Ok(None));

        export.close(holder);
        assert_eq!(export.stat_open(send_node, foreign).unwrap().st_size, 8);
        assert_eq!(export.read(foreign, 0, &mut [0; 4]), Err(EINVAL));
        assert!(!export.windows.pm_output_locked(target));
        assert_eq!(export.read(foreign, 0, &mut result), Ok(8));
        assert_eq!(result, [0, 0, 0, 0, 1, 0, 0, 0]);
        assert!(export.windows.pm_output_locked(target));
    }

    #[test]
    fn pmqueue_sent_calls_are_thread_scoped_and_cancel_with_the_target() {
        let visible = Cell::new((0, 0));
        let enabled = Cell::new(false);
        let mut export = GraphicsExport::new(Probe {
            visible: &visible,
            enabled: &enabled,
            graphics: true,
            staging: [0; HGC_FRAME_BYTES],
        }, || Ok(42_000));
        let root = GraphicsNode::Standard(DeviceNode::Root);
        let queue_node = export.walk(root, b"pmqueue").unwrap();
        let send_node = export.walk(root, b"pmsend").unwrap();
        assert_eq!(export.stat(send_node).st_rdev, PM_QUEUE_RDEV);
        let mut open_queue = |process, thread| {
            let fd = export.open_io(queue_node, O_RDWR, process).unwrap();
            assert_eq!(export.write(fd, 0, &pm_queue::bind(thread, 1)), Ok(8));
            let mut queue = [0; 4];
            assert_eq!(export.read(fd, 0, &mut queue), Ok(4));
            (fd, u32::from_le_bytes(queue))
        };
        let (source, hmq) = open_queue(10, 5);
        let (target, target_hmq) = open_queue(10, 6);
        let (other, _) = open_queue(20, 7);
        let create = pm_queue::window_request(0, 0, pm_queue::CREATE_WINDOW, pm_queue::HWND_OBJECT);
        assert_eq!(export.write(target, 0, &create), Ok(12));
        let mut hwnd = [0; 4];
        assert_eq!(export.read(target, 0, &mut hwnd), Ok(4));
        let hwnd = u32::from_le_bytes(hwnd);
        let sent_only = pm_queue::select(0, 0, pm_queue::SENT_ONLY);
        for fd in [source, target, other] {
            assert_eq!(export.write(fd, 0, &sent_only), Ok(8));
        }

        let foreign = export.open_io(send_node, O_RDWR, 20).unwrap();
        let call = export.open_io(send_node, O_RDWR, 10).unwrap();
        let request = pm_queue::send_message(hmq, hwnd, USER_QUERY_WINDOW_RECT as u16, 5, 6);
        assert_eq!(export.write(foreign, 0, &request), Err(EPERM));
        assert_eq!(export.write(call, 0, &request), Ok(request.len()));
        assert_eq!(export.calls.pending_bytes(10), 0);
        assert_eq!(export.stat_open(queue_node, source).unwrap().st_size, 0);
        assert_eq!(export.stat_open(queue_node, target).unwrap().st_size, pm_queue::SEND_BYTES as i64);
        assert_eq!(export.stat_open(send_node, call).unwrap().st_size, 0);
        let mut record = [0; pm_queue::SEND_BYTES];
        assert_eq!(export.read(target, 0, &mut record), Ok(record.len()));
        let message = SessionMessage::from_bytes(record);
        assert_eq!((message.window, message.id, message.wparam, message.lparam), (hwnd, USER_QUERY_WINDOW_RECT, 5, 6));
        let reply = pm_queue::sent_reply(message.process, 0x8000_0001);
        assert_eq!(export.write(other, 0, &reply), Err(EPERM));
        assert_eq!(export.write(target, 0, &reply), Ok(reply.len()));
        let mut result = [0; pm_queue::SEND_RESULT_BYTES];
        assert_eq!(export.read(call, 0, &mut result), Ok(result.len()));
        assert_eq!(result, [0, 0, 0, 0, 1, 0, 0, 128]);
        export.close(call);

        let call = export.open_io(send_node, O_RDWR, 10).unwrap();
        let queue_request = pm_queue::send_queue_message(hmq, target_hmq, 0x1200, 5, 6, false);
        assert_eq!(export.write(foreign, 0, &queue_request), Err(EPERM));
        assert_eq!(export.write(call, 0, &queue_request), Ok(queue_request.len()));
        assert_eq!(export.read(target, 0, &mut record), Ok(record.len()));
        let message = SessionMessage::from_bytes(record);
        assert_eq!((message.window, message.id, message.wparam, message.lparam),
            (0, pm_queue::SEND_QUEUE_PROC | 0x1200, 5, 6));
        let reply = pm_queue::sent_reply(message.process, 31);
        assert_eq!(export.write(other, 0, &reply), Err(EPERM));
        assert_eq!(export.write(target, 0, &reply), Ok(reply.len()));
        assert_eq!(export.read(call, 0, &mut result), Ok(result.len()));
        assert_eq!(result, [0, 0, 0, 0, 31, 0, 0, 0]);
        export.close(call);

        let call = export.open_io(send_node, O_RDWR, 10).unwrap();
        assert_eq!(export.write(call, 0, &request), Ok(request.len()));
        let destroy = pm_queue::window_request(0, 0, pm_queue::DESTROY_WINDOW, hwnd);
        assert_eq!(export.write(target, 0, &destroy), Ok(12));
        assert_eq!(export.stat_open(queue_node, target).unwrap().st_size, 0);
        assert_eq!(export.stat_open(send_node, call).unwrap().st_size, result.len() as i64);
        assert_eq!(export.read(call, 0, &mut result), Ok(result.len()));
        assert_eq!(&result[..4], &ENOENT.to_le_bytes());
    }

    #[test]
    fn posted_messages_preserve_records_and_revoke_read_leases() {
        use crate::EAGAIN;
        use crate::ninep::{PostedSessionMessage, POSTED_USER_MESSAGE_BYTES, USER_MESSAGE_BYTES};
        use core::sync::atomic::{AtomicU32, Ordering::Relaxed};

        static NOW: AtomicU32 = AtomicU32::new(u32::MAX);

        let visible = Cell::new((0, 0));
        let enabled = Cell::new(false);
        let mut export = GraphicsExport::new(Probe {
            visible: &visible,
            enabled: &enabled,
            graphics: true,
            staging: [0; HGC_FRAME_BYTES],
        }, || Ok(u64::from(NOW.load(Relaxed))));
        let register = |export: &mut GraphicsExport<'_, _>, process| {
            let handle = export.open_io(GraphicsNode::WindowIdentity, O_RDONLY, process).unwrap();
            let mut id = [0; 4];
            assert_eq!(export.read(handle, 0, &mut id), Ok(4));
            u32::from_le_bytes(id)
        };
        let window = register(&mut export, 10);
        register(&mut export, 20);
        assert_eq!(export.open_io(GraphicsNode::UserEvent, O_RDONLY, 0).err(), Some(EPERM));
        assert_eq!(export.open_io(GraphicsNode::UserEvent, O_RDONLY, 30).err(), Some(ENOENT));
        let post = export.open_io(GraphicsNode::UserEvent, O_WRONLY, 20).unwrap();
        let reader = export.open_io(GraphicsNode::UserEvent, O_RDONLY, 10).unwrap();
        let other = export.open_io(GraphicsNode::UserEvent, O_RDONLY, 20).unwrap();
        let message = SessionMessage { process: 10, window, id: WM_USER, wparam: 0, lparam: -1 };
        assert_eq!(export.write(post, 0, &message.to_bytes()[..19]), Err(EINVAL));
        export.enqueue_hardware_pointer(14, 22, 0, 0).unwrap();
        for wparam in 0..64 {
            let pending = SessionMessage { wparam, ..message };
            assert_eq!(export.write(post, 0, &pending.to_bytes()), Ok(USER_MESSAGE_BYTES));
        }
        assert_eq!(export.write(post, 0, &message.to_bytes()), Err(EAGAIN));
        assert_eq!(export.open_io(GraphicsNode::UserPointer, O_WRONLY, 30).err(), Some(ENOENT));
        let pointer = export.open_io(GraphicsNode::UserPointer, O_WRONLY, 20).unwrap();
        assert_eq!(export.write(pointer, 0, &[33, 0, 0, 0, 55, 0, 0, 0]), Ok(8));
        NOW.store(0, Relaxed);
        let mut record = [0; POSTED_USER_MESSAGE_BYTES];
        assert_eq!(export.read(other, 0, &mut record), Err(EAGAIN));
        assert_eq!(export.read(reader, 0, &mut record[..USER_MESSAGE_BYTES]), Err(EINVAL));
        assert_eq!(export.read(reader, 0, &mut record), Ok(POSTED_USER_MESSAGE_BYTES));
        assert_eq!(PostedSessionMessage::from_bytes(record), PostedSessionMessage {
            message, stamp: SessionMessageStamp { time_us: u64::from(u32::MAX), position: [14, 22] },
        });

        let another = register(&mut export, 10);
        let app = SessionMessage { window: 0, ..message };
        assert_eq!(export.write(post, 0, &app.to_bytes()), Ok(USER_MESSAGE_BYTES));
        let release = export.open_io(GraphicsNode::WindowIdentity, O_WRONLY, 10).unwrap();
        assert_eq!(export.write(release, 0, &window.to_le_bytes()), Ok(4));
        assert_eq!(export.read(reader, 0, &mut record), Err(EBADF));
        let reader = export.open_io(GraphicsNode::UserEvent, O_RDONLY, 10).unwrap();
        assert_eq!(export.read(reader, 0, &mut record), Ok(POSTED_USER_MESSAGE_BYTES));
        assert_eq!(PostedSessionMessage::from_bytes(record), PostedSessionMessage {
            message: app, stamp: SessionMessageStamp { time_us: 0, position: [33, 55] },
        });
        assert_eq!(export.read(reader, 0, &mut record), Err(EAGAIN));

        assert_eq!(export.write(post, 0, &SessionMessage { window: another, ..message }.to_bytes()), Ok(USER_MESSAGE_BYTES));
        export.reset_process(10);
        register(&mut export, 10);
        assert_eq!(export.read(reader, 0, &mut record), Err(EBADF));
        let reader = export.open_io(GraphicsNode::UserEvent, O_RDONLY, 10).unwrap();
        assert_eq!(export.read(reader, 0, &mut record), Err(EAGAIN));
    }

    #[test]
    fn control_posts_require_the_child_owner_and_preserve_the_extended_record_on_short_read() {
        use crate::ninep::{PostedSessionMessage, POSTED_USER_MESSAGE_BYTES};
        let visible = Cell::new((0, 0));
        let enabled = Cell::new(false);
        let mut export = GraphicsExport::new(Probe {
            visible: &visible, enabled: &enabled, graphics: true, staging: [0; HGC_FRAME_BYTES],
        }, || Ok(77));
        let parent = export.windows.reserve(10).unwrap();
        let other_parent = export.windows.reserve(10).unwrap();
        let child = export.windows.reserve(20).unwrap();
        let foreign_writer = export.windows.reserve(30).unwrap();
        for window in [parent, other_parent, child, foreign_writer] {
            export.windows.publish(window).unwrap();
        }
        export.windows.set_structural_parent(20, child, (10, parent)).unwrap();
        let post = export.open_io(GraphicsNode::UserEvent, O_WRONLY, 20).unwrap();
        let forged = export.open_io(GraphicsNode::UserEvent, O_WRONLY, 30).unwrap();
        let reader = export.open_io(GraphicsNode::UserEvent, O_RDONLY, 10).unwrap();
        let message = SessionMessage { process: 10, window: parent, id: crate::session_messages::USER_CONTROL_COMMAND, wparam: u32::MAX, lparam: -19 };
        let source = SessionControlSource { process: 20, window: child };
        let mut request = [0; USER_MESSAGE_BYTES + USER_POST_CONTROL_SOURCE_BYTES];
        request[..USER_MESSAGE_BYTES].copy_from_slice(&message.to_bytes());
        request[USER_MESSAGE_BYTES..].copy_from_slice(&source.to_bytes());
        assert_eq!(export.write(forged, 0, &request), Err(EPERM));
        request[..USER_MESSAGE_BYTES].copy_from_slice(&SessionMessage { window: other_parent, ..message }.to_bytes());
        assert_eq!(export.write(post, 0, &request), Err(EPERM));
        request[..USER_MESSAGE_BYTES].copy_from_slice(&message.to_bytes());
        assert_eq!(export.write(post, 0, &request), Ok(request.len()));
        let mut record = [0; POSTED_USER_MESSAGE_BYTES + USER_POST_CONTROL_SOURCE_BYTES];
        assert_eq!(export.read(reader, 0, &mut record[..POSTED_USER_MESSAGE_BYTES]), Err(EINVAL));
        assert_eq!(export.read(reader, 0, &mut record), Ok(record.len()));
        let (header, extension) = record.split_at(POSTED_USER_MESSAGE_BYTES);
        assert_eq!(PostedSessionMessage::from_bytes(header.try_into().unwrap()).message, message);
        assert_eq!(SessionControlSource::from_bytes(extension.try_into().unwrap()), source);
        assert_eq!(export.read(reader, 0, &mut record), Err(EAGAIN));
    }

    #[test]
    fn focus_updates_verify_ownership_and_follow_window_lifetime() {
        let visible = Cell::new((0, 0));
        let enabled = Cell::new(false);
        let mut export = GraphicsExport::new(Probe {
            visible: &visible,
            enabled: &enabled,
            graphics: true,
            staging: [0; HGC_FRAME_BYTES],
        }, || Ok(0));
        let first = export.windows.reserve(10).unwrap();
        let second = export.windows.reserve(20).unwrap();
        for id in [first, second] {
            export.windows.publish(id).unwrap();
        }
        let reader = export.walk(GraphicsNode::Standard(DeviceNode::Root), b"userfocus").unwrap();
        let writer = export.open_io(reader, O_WRONLY, 10).unwrap();
        let other = export.open_io(reader, O_WRONLY, 20).unwrap();
        let request = |id: u32, command| {
            let [a, b, c, d] = id.to_le_bytes();
            [a, b, c, d, command]
        };
        assert_eq!(export.write(writer, 0, &request(second, 1)), Err(EPERM));
        assert_eq!(export.write(writer, 1, &request(first, 1)), Err(EINVAL));
        assert_eq!(export.write(writer, 0, &request(first, 2)), Err(EINVAL));
        assert_eq!(export.write(writer, 0, &request(first, 1)), Ok(5));
        assert_eq!(export.write(other, 0, &request(second, 1)), Ok(5));
        assert_eq!(export.write(writer, 0, &request(first, 0)), Ok(5));
        let mut focus = [0; 8];
        assert_eq!(export.read(reader, 0, &mut focus), Ok(8));
        assert_eq!(&focus[..4], &20u32.to_le_bytes());
        assert_eq!(&focus[4..], &second.to_le_bytes());
        export.release_window(20, second, None).unwrap();
        assert_eq!(export.write(other, 0, &request(second, 1)), Err(EBADF));
        assert_eq!(export.read(reader, 0, &mut focus), Ok(8));
        assert_eq!(focus, [0; 8]);
        assert_eq!(export.write(writer, 0, &request(first, 1)), Ok(5));
        export.reset_process(10);
        assert_eq!(export.read(reader, 0, &mut focus), Ok(8));
        assert_eq!(focus, [0; 8]);
    }

    #[test]
    fn graphics_resume_commits_on_read_and_latches_the_keyboard_at_transition() {
        let visible = Cell::new((0, 0));
        let enabled = Cell::new(false);
        let mut export = GraphicsExport::new(Probe {
            visible: &visible,
            enabled: &enabled,
            graphics: true,
            staging: [0; HGC_FRAME_BYTES],
        }, || Ok(42));
        let screen = export.open_io(GraphicsNode::Hgc, O_WRONLY, 10).unwrap();
        let exchange = export.open_io(GraphicsNode::Control, O_RDWR, 10).unwrap();
        assert!(matches!(export.open_io(GraphicsNode::Control, O_RDWR, 20), Err(EBUSY)));
        let graphics = [HgcControl::Graphics as u8];
        let text = [HgcControl::Text as u8];
        let mut flags = [0xff];
        assert_eq!(export.read(exchange, 1, &mut flags), Err(EINVAL));
        assert_eq!(export.write(exchange, 0, &text), Err(EINVAL));
        assert_eq!(export.write(exchange, 0, &graphics), Ok(1));
        assert_eq!(export.read(exchange, 1, &mut flags), Err(EBUSY));
        assert_eq!(flags, [0xff]);
        export.close(screen);
        assert_eq!(export.write(GraphicsNode::Control, 0, &text), Ok(1));
        assert_eq!(export.read(exchange, 1, &mut []), Ok(0));
        assert!(!export.display.graphics_mode());
        export.enqueue_hardware_key(0x14, 0x3a, 0).unwrap();
        export.enqueue_hardware_key(0x14, 0xba, 0).unwrap();
        assert_eq!(export.read(exchange, 1, &mut flags), Ok(1));
        assert!(export.display.graphics_mode());
        assert_eq!(flags, [0x40]);
        export.enqueue_hardware_key(0x14, 0x3a, 0).unwrap();
        assert_eq!(export.read(GraphicsNode::UserKeyboardState, 0, &mut flags), Ok(1));
        assert_eq!(flags, [0]);
        assert_eq!(export.read(exchange, 1, &mut flags), Ok(1));
        assert_eq!(flags, [0x40]);
        assert_eq!(export.read(exchange, 2, &mut flags), Ok(0));
        export.close(exchange);
        let next = export.open_io(GraphicsNode::Control, O_RDWR, 20).unwrap();
        assert_eq!(export.read(next, 1, &mut flags), Err(EINVAL));
        assert_eq!(export.write(next, 0, &graphics), Ok(1));
        export.close(next);
        assert!(matches!(export.open_io(GraphicsNode::Control, O_RDWR, 10), Ok(GraphicsNode::ControlResume)));
    }

    #[test]
    fn keyboard_state_tracks_hardware_during_text_mode_without_queuing_input() {
        let visible = Cell::new((0, 0));
        let enabled = Cell::new(false);
        let mut export = GraphicsExport::new(Probe {
            visible: &visible,
            enabled: &enabled,
            graphics: true,
            staging: [0; HGC_FRAME_BYTES],
        }, || Ok(42));
        export.enqueue_hardware_key(0x11, 0x9d, 0).unwrap();
        let window = export.windows.reserve(10).unwrap();
        export.windows.publish(window).unwrap();
        export.windows.update_focus(10, window, true).unwrap();
        let screen = export.open_io(GraphicsNode::Hgc, O_WRONLY, 10).unwrap();
        let producer = export.open_io(GraphicsNode::UserKeyboard, O_WRONLY, 10).unwrap();
        let state = GraphicsNode::UserKeyboardState;
        assert!(matches!(export.open_io(state, O_WRONLY, 10), Err(EACCES)));
        assert!(matches!(export.open_io(state, O_RDONLY, 10), Ok(GraphicsNode::UserKeyboardState)));
        let mut injected = [0; 12];
        injected[0] = 0x90;
        injected[4] = 0x45;
        assert_eq!(export.write(producer, 0, &injected), Ok(12));
        let mut snapshot = [0xff];
        assert_eq!(export.read(state, 0, &mut snapshot), Ok(1));
        assert_eq!(snapshot, [0]);
        let mut scans = [0xff; 3];
        assert_eq!(export.read(state, 0, &mut scans), Ok(3));
        assert_eq!(scans, [0, 0x9d, 0x80]);

        export.close(screen);
        assert_eq!(export.write(GraphicsNode::Control, 0, &[HgcControl::Text as u8]), Ok(1));
        for (key, scan) in [(0x10, 0x2a), (0x10, 0x36), (0x10, 0xaa),
                            (0x12, 0x38), (0x14, 0x3a), (0x14, 0x3a), (0x14, 0xba)] {
            export.enqueue_hardware_key(key, scan, 0).unwrap();
        }
        assert_eq!(export.read(state, 0, &mut snapshot), Ok(1));
        assert_eq!(snapshot, [0x49]);
        assert_eq!(export.read(state, 0, &mut scans), Ok(3));
        assert_eq!(scans, [0x49, 0x9d, 0x80]);
        assert_eq!(export.read(state, 1, &mut snapshot), Ok(0));
        assert_eq!(export.input.take(10, false), Err(EAGAIN));
        export.enqueue_hardware_key(0x14, 0x3a, 0).unwrap();
        assert_eq!(export.read(state, 0, &mut snapshot), Ok(1));
        assert_eq!(snapshot, [0x09]);
    }

    #[test]
    fn hardware_keys_keep_the_modifier_context_from_before_focus_changes() {
        let visible = Cell::new((0, 0));
        let enabled = Cell::new(false);
        let mut export = GraphicsExport::new(Probe {
            visible: &visible,
            enabled: &enabled,
            graphics: true,
            staging: [0; HGC_FRAME_BYTES],
        }, || Ok(42));
        let first = export.windows.reserve(10).unwrap();
        let second = export.windows.reserve(20).unwrap();
        export.windows.publish(first).unwrap();
        export.windows.publish(second).unwrap();
        export.windows.update_focus(10, first, true).unwrap();
        export.enqueue_hardware_key(0x12, 0x38, 0).unwrap();
        export.enqueue_hardware_key(0x11, 0x1d, 0).unwrap();
        export.enqueue_hardware_key(0x78, 0x43, 0).unwrap();
        export.windows.update_focus(20, second, true).unwrap();
        export.enqueue_hardware_key(0x78, 0x43, 0).unwrap();
        export.enqueue_hardware_key(0x11, 0x9d, 0).unwrap();
        export.enqueue_hardware_key(0x79, 0x44, 0).unwrap();

        for (vk, control, alt, previous_down) in [
            (0x78, true, true, true), (0x11, true, true, true), (0x79, false, true, false),
        ] {
            let record = export.input.take(20, true).unwrap();
            let key = SessionKey::from_bytes(record.to_bytes());
            assert_eq!((key.window, key.virtual_key), (second, vk));
            assert_eq!(key.hardware_context(), Some((control, alt)));
            assert_eq!(key.previous_key_down(), Some(previous_down));
        }
    }

    #[test]
    fn session_keyboard_routes_to_focus_and_limits_total_pending_records() {
        let visible = Cell::new((0, 0));
        let enabled = Cell::new(false);
        let mut export = GraphicsExport::new(Probe {
            visible: &visible,
            enabled: &enabled,
            graphics: true,
            staging: [0; HGC_FRAME_BYTES],
        }, || Ok(42));
        let first = export.windows.reserve(10).unwrap();
        let second = export.windows.reserve(20).unwrap();
        export.windows.publish(first).unwrap();
        export.windows.publish(second).unwrap();
        let screen = export.open_io(GraphicsNode::Hgc, O_WRONLY, 10).unwrap();
        let node = GraphicsNode::UserKeyboard;
        assert!(matches!(export.open_io(node, O_WRONLY, 20), Err(EPERM)));
        let writer = export.open_io(node, O_WRONLY, 10).unwrap();
        let first_reader = export.open_io(node, O_RDONLY, 10).unwrap();
        let second_reader = export.open_io(node, O_RDONLY, 20).unwrap();
        let mut down = [0; 12];
        down[0] = 0x41;
        down[4] = 0x1e;
        down[8] = 1;
        let mut up = down;
        up[4] |= 0x80;
        assert_eq!(export.write(writer, 0, &[0; 12]), Err(EINVAL));
        assert_eq!(export.write(writer, 0, &down), Ok(12));
        assert_eq!(export.stat_open(node, first_reader).unwrap().st_size, 0);
        export.windows.update_focus(10, first, true).unwrap();
        for index in 0..29 {
            down[4] = 0x1e + index;
            assert_eq!(export.write(writer, 0, &down), Ok(12));
        }
        export.windows.update_focus(20, second, true).unwrap();
        assert_eq!(export.write(writer, 0, &up), Ok(12));
        assert_eq!(export.write(writer, 0, &up), Err(crate::EAGAIN));
        let mut bytes = [0; SESSION_KEY_BYTES];
        assert_eq!(export.read(second_reader, 0, &mut bytes), Ok(SESSION_KEY_BYTES));
        assert_eq!(SessionKey::from_bytes(bytes), SessionKey {
            process: 20, window: second, virtual_key: 0x41, scan: 0x9e, modifiers: 1, time_us: 42,
        });
        assert_eq!(export.read(second_reader, 0, &mut bytes), Err(crate::EAGAIN));
        assert_eq!(export.write(writer, 0, &up), Ok(12));
        export.reset_process(20);
        assert_eq!(export.stat_open(node, first_reader).unwrap().st_size, (29 * SESSION_KEY_BYTES) as i64);
        export.close(screen);
        assert_eq!(export.write(writer, 0, &down), Err(EPERM));
        export.write(GraphicsNode::Control, 0, &[HgcControl::Text as u8]).unwrap();
        assert_eq!(export.stat_open(node, first_reader).unwrap().st_size, 0);
    }

    #[test]
    fn hardware_overrun_reports_each_failed_insertion_and_does_not_replay_stale_motion() {
        std::thread_local! {
            static BEEPS: Cell<u32> = const { Cell::new(0) };
        }
        let visible = Cell::new((0, 0));
        let enabled = Cell::new(false);
        let mut export = GraphicsExport::new(Probe {
            visible: &visible,
            enabled: &enabled,
            graphics: true,
            staging: [0; HGC_FRAME_BYTES],
        }, || Ok(42)).with_speaker(|first, second| {
            assert_eq!((first, second), ((33 << 16) | 0x0533, (47 << 16) | 0x0633));
            BEEPS.set(BEEPS.get() + 1);
            Err(EAGAIN)
        });
        let window = export.windows.reserve(20).unwrap();
        export.windows.publish(window).unwrap();
        export.windows.update_focus(20, window, true).unwrap();
        export.windows.update_capture(20, window, true).unwrap();

        for _ in 0..29 {
            export.enqueue_hardware_key(65, 0x9e, 0).unwrap();
        }
        export.enqueue_hardware_pointer(20, 30, 0, 0).unwrap();
        export.enqueue_hardware_pointer(25, 30, 0, 0).unwrap();
        assert_eq!(export.enqueue_hardware_pointer(25, 30, 1, 1), Err(EAGAIN));
        assert_eq!(BEEPS.get(), 1);
        for _ in 0..29 {
            assert!(matches!(export.input.take(20, false), Ok(SessionInput::Key(_))));
        }
        let Ok(SessionInput::Pointer(motion)) = export.input.take(20, false) else { panic!() };
        assert_eq!((motion.x, motion.action), (25, 0));
        assert_eq!(export.input.take(20, false), Err(EAGAIN));

        for _ in 0..29 {
            export.enqueue_hardware_key(65, 0x9e, 0).unwrap();
        }
        export.enqueue_hardware_key(65, 0x1e, 0).unwrap();
        export.enqueue_hardware_pointer(40, 30, 0, 0).unwrap();
        export.enqueue_hardware_key(65, 0x1e, 0).unwrap();
        assert_eq!(BEEPS.get(), 1);
        assert_eq!(export.enqueue_hardware_key(65, 0x9e, 0), Err(EAGAIN));
        assert_eq!(BEEPS.get(), 3);
        for _ in 0..29 {
            assert!(matches!(export.input.take(20, false), Ok(SessionInput::Key(_))));
        }
        let Ok(SessionInput::Key(key)) = export.input.take(20, true) else { panic!() };
        assert_eq!(key.repeat_count(), 2);
        assert_eq!(export.input.take(20, false), Err(EAGAIN));
    }

    #[test]
    fn input_readers_follow_the_process_registration_across_window_replacement() {
        let visible = Cell::new((0, 0));
        let enabled = Cell::new(false);
        let mut export = GraphicsExport::new(Probe {
            visible: &visible,
            enabled: &enabled,
            graphics: true,
            staging: [0; HGC_FRAME_BYTES],
        }, || Ok(42));
        let [first, second] = [(); 2].map(|()| {
            let id = export.windows.reserve(20).unwrap();
            export.windows.publish(id).unwrap();
            id
        });
        let input = export.open_io(GraphicsNode::UserInput, O_RDONLY, 20).unwrap();
        let keyboard = export.open_io(GraphicsNode::UserKeyboard, O_RDONLY, 20).unwrap();
        export.windows.update_focus(20, second, true).unwrap();
        export.release_window(20, first, None).unwrap();
        let mut bytes = [0; SESSION_KEY_BYTES];
        for (reader, node) in [(input, GraphicsNode::UserInput), (keyboard, GraphicsNode::UserKeyboard)] {
            export.enqueue_hardware_key(65, 30, 0).unwrap();
            assert_eq!(export.stat_open(node, reader).unwrap().st_size, SESSION_KEY_BYTES as i64);
            assert_eq!(export.read(reader, 0, &mut bytes), Ok(SESSION_KEY_BYTES));
            let key = SessionKey::from_bytes(bytes);
            assert_eq!((key.process, key.window), (20, second));
        }

        let replacement = export.windows.reserve(20).unwrap();
        export.release_window(20, second, None).unwrap();
        export.windows.publish(replacement).unwrap();
        export.windows.update_focus(20, replacement, true).unwrap();
        export.enqueue_hardware_key(65, 30, 0).unwrap();
        assert_eq!(export.stat_open(GraphicsNode::UserInput, input).map(|stat| stat.st_size), Err(EBADF));
        assert_eq!(export.read(keyboard, 0, &mut bytes), Err(EBADF));
        let fresh = export.open_io(GraphicsNode::UserInput, O_RDONLY, 20).unwrap();
        assert_eq!(export.read(fresh, 0, &mut bytes), Ok(SESSION_KEY_BYTES));
        assert_eq!(SessionKey::from_bytes(bytes).window, replacement);
        export.reset_process(20);
        assert_eq!(export.read(fresh, 0, &mut bytes), Err(EBADF));
    }

    #[test]
    fn ending_the_session_revokes_peer_registrations_and_keeps_the_writer_barrier() {
        let visible = Cell::new((0, 0));
        let enabled = Cell::new(false);
        let mut export = GraphicsExport::new(Probe {
            visible: &visible,
            enabled: &enabled,
            graphics: true,
            staging: [0; HGC_FRAME_BYTES],
        }, || Ok(19_000));
        let owner = export.open_io(GraphicsNode::Hgc, O_WRONLY, 10).unwrap();
        let control = export.open_io(GraphicsNode::Control, O_WRONLY, 10).unwrap();
        let foreign = export.open_io(GraphicsNode::Control, O_WRONLY, 20).unwrap();
        let config = export.open_io(GraphicsNode::DoubleClickTime, O_WRONLY, 20).unwrap();
        let read_config = export.open_io(GraphicsNode::DoubleClickTime, O_RDONLY, 10).unwrap();
        let blink = export.open_io(GraphicsNode::CaretBlinkTime, O_RDONLY, 10).unwrap();
        let blink_writer = export.open_io(GraphicsNode::CaretBlinkTime, O_WRONLY, 20).unwrap();
        assert_eq!(export.stat_open(GraphicsNode::CaretBlinkTime, blink).unwrap().st_size, 0);
        assert_eq!(export.write(blink_writer, 0, &u32::MAX.to_le_bytes()), Err(EINVAL));
        assert_eq!(export.stat_open(GraphicsNode::CaretBlinkTime, blink).unwrap().st_size, 0);
        assert_eq!(export.write(blink_writer, 0, &0u32.to_le_bytes()), Ok(4));
        assert_eq!(export.stat_open(GraphicsNode::CaretBlinkTime, blink).unwrap().st_size, USER_CARET_BLINK_BYTES as i64);
        let mut blink_snapshot = [0; USER_CARET_BLINK_BYTES];
        assert_eq!(export.read(blink, 0, &mut blink_snapshot), Ok(USER_CARET_BLINK_BYTES));
        assert_eq!(blink_snapshot, [1, 0, 0, 0, 0, 0, 0, 0, 19, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        assert_eq!(export.write(config, 0, &[1, 2, 3]), Err(EINVAL));
        assert_eq!(export.write(config, 0, &u32::MAX.to_le_bytes()), Ok(4));
        let mut interval = [0; 4];
        assert_eq!(export.read(read_config, 0, &mut interval), Ok(4));
        assert_eq!(u32::from_le_bytes(interval), u32::MAX);
        let peer = export.windows.reserve(20).unwrap();
        export.windows.publish(peer).unwrap();
        let menu_writer = export.open_io(GraphicsNode::SystemMenuFlags, O_WRONLY, 20).unwrap();
        let mut menu_update = [0; 12];
        menu_update[8] = 8;
        assert_eq!(export.write(menu_writer, 0, &menu_update), Ok(12));
        export.windows.update_focus(20, peer, true).unwrap();
        export.windows.update_capture(20, peer, true).unwrap();
        let input = export.open_io(GraphicsNode::UserInput, O_RDONLY, 20).unwrap();
        export.enqueue_hardware_key(65, 30, 0).unwrap();

        assert_eq!(export.write(foreign, 0, &[HgcControl::EndSession as u8]), Err(EPERM));
        assert!(export.windows.owns(20, peer));
        assert_eq!(export.write(control, 0, &[HgcControl::EndSession as u8]), Ok(1));
        assert_eq!(export.write(menu_writer, 0, &menu_update), Err(EBADF));
        let mut menu_flags = [0xff; SYSTEM_MENU_FLAG_COUNT * 4];
        assert_eq!(export.read(GraphicsNode::SystemMenuFlags, 0, &mut menu_flags), Ok(menu_flags.len()));
        assert_eq!(menu_flags, [0; SYSTEM_MENU_FLAG_COUNT * 4]);
        assert_eq!(export.read(read_config, 0, &mut interval), Ok(4));
        assert_eq!(u32::from_le_bytes(interval), DEFAULT_DOUBLE_CLICK_TIME);
        assert_eq!(export.read(blink, 0, &mut blink_snapshot), Ok(USER_CARET_BLINK_BYTES));
        assert_eq!(u32::from_le_bytes(blink_snapshot[4..8].try_into().unwrap()), 500);
        assert_eq!(export.write(config, 0, &700u32.to_le_bytes()), Err(EBADF));
        assert!(!export.display.graphics_mode());
        assert!(!export.windows.owns(20, peer));
        assert_eq!(export.windows.focus(), None);
        assert_eq!(export.windows.capture(), None);
        assert_eq!(export.read(input, 0, &mut [0; SESSION_KEY_BYTES]), Err(EBADF));
        assert_eq!(export.write(owner, 0, &[0]), Err(EBADF));
        assert_eq!(export.open_io(GraphicsNode::WindowIdentity, O_RDONLY, 20).err(), Some(EBADF));
        assert_eq!(export.write(foreign, 0, &[HgcControl::Graphics as u8]), Err(EBUSY));

        export.close(owner);
        assert_eq!(export.write(foreign, 0, &[HgcControl::Graphics as u8]), Ok(1));
        let window = export.open_io(GraphicsNode::WindowIdentity, O_RDONLY, 20).unwrap();
        let mut identity = [0; 4];
        assert_eq!(export.read(window, 0, &mut identity), Ok(4));
        assert_ne!(u32::from_le_bytes(identity), peer);
        assert_eq!(export.read(input, 0, &mut [0; SESSION_KEY_BYTES]), Err(EBADF));
    }

    #[test]
    fn timer_cancellation_reply_keeps_its_boundary_across_peer_allocations() {
        let visible = Cell::new((0, 0));
        let enabled = Cell::new(false);
        let mut export = GraphicsExport::new(Probe {
            visible: &visible,
            enabled: &enabled,
            graphics: true,
            staging: [0; HGC_FRAME_BYTES],
        }, || Ok(19)).with_timer_clock(|| Ok(1_000));
        for process in [10, 20] {
            let window = export.windows.reserve(process).unwrap();
            export.windows.publish(window).unwrap();
        }
        let request = |active, slot, kind| {
            let mut record = [0; USER_TIMER_UPDATE_BYTES];
            record[..3].copy_from_slice(&[active, slot, kind]);
            record[7..].copy_from_slice(&(u32::from(slot) + 1).to_le_bytes());
            record
        };
        let writer = export.open_io(GraphicsNode::TimerControl, O_WRONLY, 10).unwrap();
        let cancel = export.open_io(GraphicsNode::TimerControl, O_RDWR, 10).unwrap();
        let peer = export.open_io(GraphicsNode::TimerControl, O_WRONLY, 20).unwrap();
        let mut reply = [0; 4];
        assert_eq!(export.read(cancel, 0, &mut reply), Err(EAGAIN));
        assert_eq!(export.write(writer, 0, &request(1, 0, 0)), Ok(USER_TIMER_UPDATE_BYTES));
        assert_eq!(export.write(cancel, 0, &request(0, 0, 0)), Ok(USER_TIMER_UPDATE_BYTES));
        assert_eq!(export.write(peer, 0, &request(1, 16, 1)), Ok(USER_TIMER_UPDATE_BYTES));
        assert_eq!(export.timers.occupied(), 1 << 16);
        assert_eq!(export.read(cancel, USER_TIMER_UPDATE_BYTES as u64, &mut reply), Ok(4));
        assert_eq!(u32::from_le_bytes(reply), 0);
        assert_eq!(export.write(cancel, 0, &request(0, 0, 0)), Err(EBUSY));
        export.close(cancel);

        let retry = export.open_io(GraphicsNode::TimerControl, O_RDWR, 10).unwrap();
        assert_eq!(export.read(retry, 0, &mut reply), Err(EAGAIN));
        assert_eq!(export.write(retry, 0, &request(0, 16, 1)), Ok(USER_TIMER_UPDATE_BYTES));
        assert_eq!(export.read(retry, USER_TIMER_UPDATE_BYTES as u64, &mut reply), Ok(4));
        assert_eq!(u32::from_le_bytes(reply), USER_TIMER_MISSING);
        assert_eq!(export.timers.occupied(), 1 << 16);
    }

    #[test]
    fn timer_slots_qualify_owners_and_release_on_window_and_process_teardown() {
        let visible = Cell::new((0, 0));
        let enabled = Cell::new(false);
        let mut export = GraphicsExport::new(Probe {
            visible: &visible,
            enabled: &enabled,
            graphics: true,
            staging: [0; HGC_FRAME_BYTES],
        }, || Ok(19)).with_timer_clock(|| Ok(1_000));
        let first = export.windows.reserve(10).unwrap();
        let peer = export.windows.reserve(20).unwrap();
        export.windows.publish(first).unwrap();
        export.windows.publish(peer).unwrap();
        let first_fd = export.open_io(GraphicsNode::TimerControl, O_WRONLY, 10).unwrap();
        let peer_fd = export.open_io(GraphicsNode::TimerControl, O_WRONLY, 20).unwrap();
        let request = |active, slot, kind, window: u32, id: u32| {
            let mut record = [0; USER_TIMER_UPDATE_BYTES];
            record[..3].copy_from_slice(&[active, slot, kind]);
            record[3..7].copy_from_slice(&window.to_le_bytes());
            record[7..].copy_from_slice(&id.to_le_bytes());
            record
        };
        assert_eq!(export.write(first_fd, 0, &request(1, 0, 0, first, 12)), Ok(USER_TIMER_UPDATE_BYTES));
        assert_eq!(export.write(peer_fd, 0, &request(1, 0, 0, peer, 12)), Err(crate::EAGAIN));
        assert_eq!(export.write(peer_fd, 0, &request(1, 1, 0, first, 12)), Err(EPERM));
        assert_eq!(export.write(peer_fd, 0, &request(1, 16, 0, peer, 12)), Err(EINVAL));
        assert_eq!(export.write(peer_fd, 0, &request(0, 0, 0, first, 12)), Ok(USER_TIMER_UPDATE_BYTES));
        assert_eq!(export.write(peer_fd, 0, &request(1, 16, 1, 0, 17)), Ok(USER_TIMER_UPDATE_BYTES));
        assert_eq!(export.timers.occupied(), 1 | (1 << 16));
        export.release_window(10, first, None).unwrap();
        assert_eq!(export.timers.occupied(), 1 << 16);
        export.reset_process(20);
        assert_eq!(export.timers.occupied(), 0);
        assert_eq!(export.write(peer_fd, 0, &request(1, 16, 1, 0, 17)), Err(EBADF));
    }

    #[test]
    fn timer_epoch_starts_at_first_publication_and_resets_at_session_end() {
        use core::sync::atomic::{AtomicU32, Ordering::Relaxed};
        static NOW: AtomicU32 = AtomicU32::new(0);

        let visible = Cell::new((0, 0));
        let enabled = Cell::new(false);
        let mut export = GraphicsExport::new(Probe {
            visible: &visible,
            enabled: &enabled,
            graphics: true,
            staging: [0; HGC_FRAME_BYTES],
        }, || Ok(19)).with_timer_clock(|| Ok(u64::from(NOW.load(Relaxed))));
        let mut record = [0; USER_TIMER_CLOCK_BYTES];
        assert_eq!(export.open_io(GraphicsNode::UserTimer, O_WRONLY, 30).err(), Some(EACCES));
        let timer = export.open_io(GraphicsNode::UserTimer, O_RDONLY, 30).unwrap();
        assert_eq!(export.read(timer, 0, &mut record), Err(ENOENT));
        let writer = export.open_io(GraphicsNode::Hgc, O_WRONLY, 10).unwrap();
        let control = export.open_io(GraphicsNode::Control, O_WRONLY, 10).unwrap();
        let first = export.open_io(GraphicsNode::WindowIdentity, O_RDONLY, 10).unwrap();
        NOW.store(30_001, Relaxed);
        assert_eq!(export.read(first, 0, &mut [0; 4]), Ok(4));
        NOW.store(90_005, Relaxed);
        let peer = export.open_io(GraphicsNode::WindowIdentity, O_RDONLY, 20).unwrap();
        assert_eq!(export.read(peer, 0, &mut [0; 4]), Ok(4));
        assert_eq!(export.read(timer, 0, &mut record), Ok(USER_TIMER_CLOCK_BYTES));
        assert_eq!(&record[..8], &30_001u64.to_le_bytes());
        assert_eq!(&record[8..], &90_005u64.to_le_bytes());
        export.reset_process(20);
        assert_eq!(export.read(timer, 0, &mut record), Ok(USER_TIMER_CLOCK_BYTES));
        assert_eq!(&record[..8], &30_001u64.to_le_bytes());

        assert_eq!(export.write(control, 0, &[HgcControl::EndSession as u8]), Ok(1));
        assert_eq!(export.read(timer, 0, &mut record), Err(ENOENT));
        export.close(writer);
        assert_eq!(export.write(control, 0, &[HgcControl::Graphics as u8]), Ok(1));
        NOW.store(150_009, Relaxed);
        let next = export.open_io(GraphicsNode::WindowIdentity, O_RDONLY, 30).unwrap();
        assert_eq!(export.read(next, 0, &mut [0; 4]), Ok(4));
        assert_eq!(export.read(timer, 0, &mut record), Ok(USER_TIMER_CLOCK_BYTES));
        assert_eq!(&record[..8], &150_009u64.to_le_bytes());
        assert_eq!(&record[8..], &150_009u64.to_le_bytes());
    }

    #[test]
    fn caret_transfer_wakes_watchers_and_a_stale_release_keeps_the_new_owner() {
        let visible = Cell::new((0, 0));
        let enabled = Cell::new(false);
        let mut export = GraphicsExport::new(Probe {
            visible: &visible,
            enabled: &enabled,
            graphics: true,
            staging: [0; HGC_FRAME_BYTES],
        }, || Ok(19));
        let first = export.windows.reserve(10).unwrap();
        let next = export.windows.reserve(20).unwrap();
        export.windows.publish(first).unwrap();
        export.windows.publish(next).unwrap();
        let first_fd = export.open_io(GraphicsNode::WindowCaret, O_WRONLY, 10).unwrap();
        let next_fd = export.open_io(GraphicsNode::WindowCaret, O_WRONLY, 20).unwrap();
        let reader = export.open_io(GraphicsNode::WindowCaret, O_RDONLY, 30).unwrap();
        let command = |id: u32, operation, (x, y): (i32, i32)| {
            let mut record = [0; 13];
            record[..4].copy_from_slice(&id.to_le_bytes());
            record[4] = operation;
            record[5..9].copy_from_slice(&x.to_le_bytes());
            record[9..].copy_from_slice(&y.to_le_bytes());
            record
        };
        assert_eq!(export.write(first_fd, 0, &command(first, 1, (0, 0))), Ok(13));
        let watch = export.open_io(GraphicsNode::CaretBlinkTime, O_RDONLY, 10).unwrap();
        assert_eq!(export.write(first_fd, 0, &command(next, 1, (0, 0))), Err(EPERM));
        assert_eq!(export.write(first_fd, 0, &command(first, 2, (-2, 8))), Ok(13));
        assert_eq!(export.write(next_fd, 0, &command(next, 1, (0, 0))), Err(crate::EAGAIN));
        assert_eq!(export.stat_open(GraphicsNode::CaretBlinkTime, watch).unwrap().st_size, 0);
        assert_eq!(export.write(next_fd, 0, &command(next, 1, (-2, 8))), Ok(13));
        assert_eq!(export.stat_open(GraphicsNode::CaretBlinkTime, watch).unwrap().st_size, USER_CARET_BLINK_BYTES as i64);
        assert_eq!(export.write(first_fd, 0, &command(first, 2, (0, 0))), Err(EPERM));
        assert_eq!(export.write(first_fd, 0, &command(first, 0, (0, 0))[..5]), Ok(5));
        assert_eq!(export.windows.caret(), Some((20, next)));
        let watch = export.open_io(GraphicsNode::CaretBlinkTime, O_RDONLY, 10).unwrap();
        assert!(export.release_window(20, next, None).is_ok());
        assert_eq!(export.stat_open(GraphicsNode::CaretBlinkTime, watch).unwrap().st_size, USER_CARET_BLINK_BYTES as i64);
        assert_eq!(export.windows.caret(), None);
        let mut saved = [0; 8];
        assert_eq!(export.read(reader, 0, &mut saved), Ok(8));
        assert_eq!(saved, [254, 255, 255, 255, 8, 0, 0, 0]);
        assert_eq!(export.write(first_fd, 0, &command(first, 1, (-2, 8))), Ok(13));
        export.reset_process(10);
        assert_eq!(export.windows.caret(), None);
    }

    #[test]
    fn clearing_class_snapshot_keeps_other_processes_registered() {
        use crate::session_windows::USER_CLASS_RECORD_BYTES;

        let visible = Cell::new((0, 0));
        let enabled = Cell::new(false);
        let mut export = GraphicsExport::new(Probe {
            visible: &visible,
            enabled: &enabled,
            graphics: true,
            staging: [0; HGC_FRAME_BYTES],
        }, || Ok(42));
        let mut data = [0; USER_CLASS_RECORD_BYTES];
        data[0] = 1;
        let writer_a = export.open_io(GraphicsNode::FindWindow, O_WRONLY, 10).unwrap();
        let writer_b = export.open_io(GraphicsNode::FindWindow, O_WRONLY, 20).unwrap();
        data[1] = b'a';
        export.write(writer_a, 0, &data).unwrap();
        data[1] = b'b';
        export.write(writer_b, 0, &data).unwrap();
        assert!(export.windows.known_class(b"a"));
        assert!(export.windows.known_class(b"b"));
        assert_eq!(export.write(writer_a, 0, &[USER_CLASS_SNAPSHOT_CLEAR]), Ok(1));
        assert!(!export.windows.known_class(b"a"));
        assert!(export.windows.known_class(b"b"));
    }

    #[test]
    fn exhausted_first_registration_posts_system_error_only_to_top_level_windows() {
        let visible = Cell::new((0, 0));
        let enabled = Cell::new(false);
        let mut export = GraphicsExport::new(Probe {
            visible: &visible,
            enabled: &enabled,
            graphics: true,
            staging: [0; HGC_FRAME_BYTES],
        }, || Ok(42));
        for process in [10, 20] {
            let top = export.windows.reserve(process).unwrap();
            let child = export.windows.reserve(process).unwrap();
            export.windows.publish(top).unwrap();
            export.windows.publish(child).unwrap();
            export.windows.replace_top_level(process, core::iter::once(Ok(TopLevelUpdate {
                id: top, group: 0, raise: false, labels: None, tile_origin: None, pointer_bounds: None,
            }))).unwrap();
        }
        for _ in 4..MAX_WINDOWS {
            export.windows.reserve(20).unwrap();
        }
        let identity = GraphicsNode::WindowIdentity;
        assert_eq!(export.open_io(identity, O_RDONLY, 10).err(), Some(ENOSPC));
        assert_eq!(export.events.pending_bytes(10), 0);
        assert_eq!(export.open_io(identity, O_RDONLY, 30).err(), Some(ENOSPC));
        for (process, window, _) in export.windows.top_level() {
            let posted = export.events.take(process).unwrap();
            assert_eq!(posted.message, SessionMessage {
                process, window, id: WM_SYSTEMERROR, wparam: 8, lparam: 0,
            });
            assert_eq!(posted.stamp.time_us, 42);
            assert_eq!(export.events.pending_bytes(process), 0);
        }
    }

    #[test]
    fn focus_exchange_returns_the_owner_at_commit_and_rejects_stale_clear() {
        let visible = Cell::new((0, 0));
        let enabled = Cell::new(false);
        let mut export = GraphicsExport::new(Probe {
            visible: &visible,
            enabled: &enabled,
            graphics: true,
            staging: [0; HGC_FRAME_BYTES],
        }, || Ok(42));
        let first = export.windows.reserve(10).unwrap();
        let second = export.windows.reserve(20).unwrap();
        export.windows.publish(first).unwrap();
        export.windows.publish(second).unwrap();
        let update = |id: u32, active| {
            let [a, b, c, d] = id.to_le_bytes();
            [a, b, c, d, active]
        };
        let node = GraphicsNode::WindowFocus;
        let original = export.open_io(node, O_WRONLY, 10).unwrap();
        export.write(original, 0, &update(first, 1)).unwrap();
        let exchange = export.open_io(node, O_RDWR, 20).unwrap();
        assert_eq!(export.write(exchange, 0, &update(first, 1)), Err(EPERM));
        assert_eq!(export.write(exchange, 0, &update(second, 1)), Ok(5));
        let stale_clear = export.open_io(node, O_RDWR, 10).unwrap();
        assert_eq!(export.write(stale_clear, 0, &update(first, 0)), Ok(5));
        let mut reply = [0; 8];
        assert_eq!(export.read(stale_clear, 5, &mut reply), Ok(8));
        assert_eq!(reply, [0; 8]);
        assert_eq!(export.windows.focus(), Some((20, second)));
        let clear = export.open_io(node, O_RDWR, 20).unwrap();
        assert_eq!(export.write(clear, 0, &update(second, 0)), Ok(5));
        assert_eq!(export.windows.focus(), None);
        assert_eq!(export.read(clear, 5, &mut reply), Ok(8));
        assert_eq!(u32::from_le_bytes(reply[..4].try_into().unwrap()), 20);
        assert_eq!(u32::from_le_bytes(reply[4..].try_into().unwrap()), second);
        assert_eq!(export.read(exchange, 5, &mut reply), Ok(8));
        assert_eq!(u32::from_le_bytes(reply[..4].try_into().unwrap()), 10);
        assert_eq!(u32::from_le_bytes(reply[4..].try_into().unwrap()), first);
    }

    #[test]
    fn system_modal_exchange_blocks_peer_hardware_input_until_owner_exits() {
        let visible = Cell::new((0, 0));
        let enabled = Cell::new(false);
        let mut export = GraphicsExport::new(Probe {
            visible: &visible,
            enabled: &enabled,
            graphics: true,
            staging: [0; HGC_FRAME_BYTES],
        }, || Ok(42));
        let peer = export.windows.reserve(10).unwrap();
        let dialog = export.windows.reserve(20).unwrap();
        let nested = export.windows.reserve(20).unwrap();
        for window in [peer, dialog, nested] {
            export.windows.publish(window).unwrap();
        }
        export.windows.replace_top_level(20, core::iter::once(Ok(TopLevelUpdate {
            id: nested, group: 2, raise: false, labels: None, tile_origin: None, pointer_bounds: Some([10, 10, 50, 50]),
        }))).unwrap();
        let peer_input = export.open_io(GraphicsNode::UserInput, O_RDONLY, 10).unwrap();
        let dialog_input = export.open_io(GraphicsNode::UserInput, O_RDONLY, 20).unwrap();
        export.windows.update_focus(10, peer, true).unwrap();
        export.windows.update_capture(10, peer, true).unwrap();
        export.enqueue_hardware_key(0x41, 0x1e, 0).unwrap();
        let modal = export.walk(GraphicsNode::Standard(DeviceNode::Root), b"usersysmodal").unwrap();
        let peer_modal = export.open_io(modal, O_RDWR, 10).unwrap();
        let request = |id: u32, active| {
            let [a, b, c, d] = id.to_le_bytes();
            [a, b, c, d, active]
        };
        assert_eq!(export.write(peer_modal, 0, &request(dialog, 1)), Err(EPERM));
        let activation = export.open_io(modal, O_RDWR, 20).unwrap();
        assert_eq!(export.write(activation, 0, &request(dialog, 2)), Ok(5));
        let mut reply = [0xff; 8];
        assert_eq!(export.read(activation, 5, &mut reply), Ok(8));
        assert_eq!(reply, [0; 8]);
        assert_eq!(export.windows.system_modal(), None);
        export.close(activation);
        let claim = export.open_io(modal, O_RDWR, 20).unwrap();
        assert_eq!(export.write(claim, 0, &request(dialog, 1)), Ok(5));
        assert_eq!(export.write(peer_modal, 0, &request(peer, 1)), Err(EBUSY));
        assert_eq!(export.write(peer_modal, 0, &request(peer, 0)), Ok(5));
        assert_eq!(export.windows.update_focus(10, peer, true), Err(EBUSY));
        assert_eq!(export.windows.update_capture(10, peer, true), Err(EBUSY));
        let mut owner = [0; 8];
        assert_eq!(export.read(modal, 0, &mut owner), Ok(8));
        assert_eq!(&owner[..4], &20u32.to_le_bytes());
        assert_eq!(&owner[4..], &dialog.to_le_bytes());
        let next = export.open_io(modal, O_RDWR, 20).unwrap();
        assert_eq!(export.write(next, 0, &request(nested, 1)), Ok(5));
        let mut previous = [0; 8];
        assert_eq!(export.read(next, 5, &mut previous), Ok(8));
        assert_eq!(previous, owner);

        assert_eq!(export.windows.capture(), Some((10, peer)));
        export.enqueue_hardware_key(0x42, 0x30, 0).unwrap();
        export.enqueue_hardware_pointer(700, 300, 1, 1).unwrap();
        let mut input = [0; SESSION_KEY_BYTES];
        assert_eq!(export.read(peer_input, 0, &mut input), Err(EAGAIN));
        assert_eq!(export.read(dialog_input, 0, &mut input), Ok(SESSION_KEY_BYTES));
        assert_eq!(SessionKey::from_bytes(input).window, nested);
        export.enqueue_hardware_pointer(20, 20, 1, 1).unwrap();
        assert_eq!(export.read(dialog_input, 0, &mut input), Ok(SESSION_KEY_BYTES));
        assert!(matches!(SessionInput::from_bytes(input), Some(SessionInput::Pointer(pointer))
            if pointer.x == 20 && pointer.capture == 0));
        export.windows.update_capture(20, nested, true).unwrap();
        export.enqueue_hardware_pointer(700, 300, 2, 0).unwrap();
        assert_eq!(export.read(dialog_input, 0, &mut input), Ok(SESSION_KEY_BYTES));
        assert!(matches!(SessionInput::from_bytes(input), Some(SessionInput::Pointer(pointer))
            if pointer.capture == nested));
        assert_eq!(export.read(dialog_input, 0, &mut input), Err(EAGAIN));

        let transfer = export.open_io(modal, O_RDWR, 20).unwrap();
        let transfer_request = |source: u32, target_process: u32, target: u32| {
            let mut request = [0; USER_SYSTEM_MODAL_TRANSFER_BYTES];
            for (field, value) in request.chunks_exact_mut(4).zip([source, target_process, target]) {
                field.copy_from_slice(&value.to_le_bytes());
            }
            request
        };
        assert_eq!(export.write(transfer, 0, &transfer_request(dialog, 10, peer)), Err(EAGAIN));
        assert_eq!(export.write(transfer, 0, &transfer_request(nested, 20, peer)), Err(ENOENT));
        assert_eq!(export.write(transfer, 0, &transfer_request(nested, 10, peer)), Ok(12));
        assert_eq!(export.read(transfer, 12, &mut previous), Ok(8));
        assert_eq!(&previous[..4], &20u32.to_le_bytes());
        assert_eq!(&previous[4..], &nested.to_le_bytes());
        export.close(transfer);
        let stale_clear = export.open_io(modal, O_RDWR, 20).unwrap();
        assert_eq!(export.write(stale_clear, 0, &request(nested, 0)), Ok(5));
        assert_eq!(export.windows.system_modal(), Some((10, peer)));
        export.close(stale_clear);
        export.enqueue_hardware_key(0x43, 0x2e, 0).unwrap();
        assert_eq!(export.read(dialog_input, 0, &mut input), Err(EAGAIN));
        assert_eq!(export.read(peer_input, 0, &mut input), Ok(SESSION_KEY_BYTES));
        assert_eq!(SessionKey::from_bytes(input).window, peer);
        let activation = export.open_io(modal, O_RDWR, 20).unwrap();
        assert_eq!(export.write(activation, 0, &request(peer, 2)), Err(EPERM));
        assert_eq!(export.write(activation, 0, &request(nested, 2)), Ok(5));
        assert_eq!(export.read(activation, 5, &mut owner), Ok(8));
        assert_eq!(&owner[..4], &10u32.to_le_bytes());
        assert_eq!(&owner[4..], &peer.to_le_bytes());
        assert_eq!(export.windows.system_modal(), Some((20, nested)));

        let rollback = export.open_io(modal, O_RDWR, 20).unwrap();
        assert_eq!(export.write(rollback, 0, &transfer_request(dialog, 0, 0)), Err(EAGAIN));
        assert_eq!(export.write(rollback, 0, &transfer_request(nested, 0, 0)), Ok(12));
        assert_eq!(export.windows.system_modal(), None);
        export.close(rollback);
        let reclaim = export.open_io(modal, O_RDWR, 20).unwrap();
        assert_eq!(export.write(reclaim, 0, &request(nested, 1)), Ok(5));
        export.close(reclaim);

        export.reset_process(20);
        assert_eq!(export.read(modal, 0, &mut owner), Ok(8));
        assert_eq!(owner, [0; 8]);
        export.enqueue_hardware_key(0x43, 0x2e, 0).unwrap();
        assert_eq!(export.read(peer_input, 0, &mut input), Ok(SESSION_KEY_BYTES));
        assert_eq!(SessionKey::from_bytes(input).window, peer);
    }

    #[test]
    fn unfinished_dialog_suspensions_recover_on_close_or_exit() {
        for finish in [None, Some(false), Some(true)] {
            check_dialog_suspension_recovery(finish);
        }
    }

    fn check_dialog_suspension_recovery(reply_read: Option<bool>) {
        let visible = Cell::new((0, 0));
        let enabled = Cell::new(false);
        let mut export = GraphicsExport::new(Probe {
            visible: &visible,
            enabled: &enabled,
            graphics: true,
            staging: [0; HGC_FRAME_BYTES],
        }, || Ok(42));
        let caller = export.windows.reserve(10).unwrap();
        let owner = export.windows.reserve(20).unwrap();
        let focus = export.windows.reserve(20).unwrap();
        for window in [caller, owner, focus] {
            export.windows.publish(window).unwrap();
        }
        let node = GraphicsNode::UserSend;
        let send = export.open_io(node, O_RDWR, 10).unwrap();
        let receive = export.open_io(node, O_RDONLY, 20).unwrap();
        let reply = export.open_io(node, O_WRONLY, 20).unwrap();
        let request = SessionMessage {
            process: 20, window: owner, id: USER_SUSPEND_DIALOG_OWNER, wparam: 0, lparam: 0,
        };
        assert_eq!(export.write(send, 0, &request.to_bytes()), Ok(USER_MESSAGE_BYTES));
        let mut incoming = [0; USER_CALL_BYTES];
        assert_eq!(export.read(receive, 0, &mut incoming), Ok(USER_CALL_BYTES));
        let mut prepare = [0; USER_REPLY_BYTES + 8];
        prepare[..4].copy_from_slice(&incoming[..4]);
        prepare[4..8].copy_from_slice(&USER_PREPARE_DIALOG_OWNER.to_le_bytes());
        prepare[12..16].copy_from_slice(&1u32.to_le_bytes());
        prepare[16..].copy_from_slice(&focus.to_le_bytes());
        assert_eq!(export.write(reply, 0, &prepare), Ok(prepare.len()));
        assert_eq!(export.stat_open(node, receive).unwrap().st_size, 0);
        if let Some(reply_read) = reply_read {
            let mut answer = [0; USER_REPLY_BYTES + 12];
            answer[..4].copy_from_slice(&incoming[..4]);
            answer[12..16].copy_from_slice(&1u32.to_le_bytes());
            answer[16..20].copy_from_slice(&1u32.to_le_bytes());
            answer[20..].copy_from_slice(&focus.to_le_bytes());
            assert_eq!(export.write(reply, 0, &answer), Ok(answer.len()));
            let mut result = [0; USER_RESULT_BYTES + 12];
            let offset = USER_MESSAGE_BYTES as u64;
            assert_eq!(export.read(send, offset, &mut result[..4]), Err(EINVAL));
            if reply_read {
                assert_eq!(export.read(send, offset, &mut result), Ok(result.len()));
            }
            export.close(send);
            if reply_read {
                assert_eq!(export.stat_open(node, receive).unwrap().st_size, 0);
                assert_eq!(export.read(receive, 0, &mut incoming), Err(EAGAIN));
                return;
            }
        } else {
            export.reset_process(10);
        }
        assert_eq!(export.stat_open(node, receive).unwrap().st_size, USER_CALL_BYTES as i64);
        assert_eq!(export.read(receive, 0, &mut incoming), Ok(USER_CALL_BYTES));
        assert_eq!(&incoming[..4], &[0; 4]);
        assert_eq!(SessionMessage::from_bytes(incoming[4..].try_into().unwrap()), SessionMessage {
            id: crate::session_calls::USER_RECOVER_DIALOG_OWNER, wparam: focus, lparam: 1, ..request
        });
        assert_eq!(export.read(receive, 0, &mut incoming), Err(EAGAIN));
    }

    #[test]
    fn direct_system_modal_exchange_returns_and_replaces_the_session_owner() {
        let visible = Cell::new((0, 0));
        let enabled = Cell::new(false);
        let mut export = GraphicsExport::new(Probe {
            visible: &visible,
            enabled: &enabled,
            graphics: true,
            staging: [0; HGC_FRAME_BYTES],
        }, || Ok(42));
        let first = export.windows.reserve(10).unwrap();
        let second = export.windows.reserve(20).unwrap();
        export.windows.publish(first).unwrap();
        export.windows.publish(second).unwrap();
        let node = GraphicsNode::WindowSystemModal;
        let writer = export.open_io(node, O_RDWR, 10).unwrap();
        let identity = |process: u32, id: u32| {
            let mut wire = [0; USER_SYSTEM_MODAL_REPLACE_BYTES];
            wire[..4].copy_from_slice(&process.to_le_bytes());
            wire[4..].copy_from_slice(&id.to_le_bytes());
            wire
        };

        assert_eq!(export.write(writer, 0, &identity(20, first)), Err(ENOENT));
        assert_eq!(export.write(writer, 0, &identity(0, second)), Err(EINVAL));
        assert_eq!(export.write(writer, 0, &identity(20, second)), Ok(8));
        let mut reply = [0xff; 8];
        assert_eq!(export.read(writer, 8, &mut reply), Ok(8));
        assert_eq!(reply, [0; 8]);

        let replace = export.open_io(node, O_RDWR, 10).unwrap();
        assert_eq!(export.write(replace, 0, &identity(10, first)), Ok(8));
        assert_eq!(export.read(replace, 8, &mut reply), Ok(8));
        assert_eq!(reply, identity(20, second));

        let clear = export.open_io(node, O_RDWR, 20).unwrap();
        assert_eq!(export.write(clear, 0, &[0; USER_SYSTEM_MODAL_REPLACE_BYTES]), Ok(8));
        assert_eq!(export.read(clear, 8, &mut reply), Ok(8));
        assert_eq!(reply, identity(10, first));
        assert_eq!(export.windows.system_modal(), None);
    }

    #[test]
    fn capture_exchange_returns_each_displaced_owner_on_its_own_fid() {
        let visible = Cell::new((0, 0));
        let enabled = Cell::new(false);
        let mut export = GraphicsExport::new(Probe {
            visible: &visible,
            enabled: &enabled,
            graphics: true,
            staging: [0; HGC_FRAME_BYTES],
        }, || Ok(42));
        let first = export.windows.reserve(10).unwrap();
        let second = export.windows.reserve(20).unwrap();
        export.windows.publish(first).unwrap();
        export.windows.publish(second).unwrap();
        assert_eq!(export.open_io(GraphicsNode::WindowCapture, O_RDWR, 30).err(), Some(ENOENT));
        let first_fd = export.open_io(GraphicsNode::WindowCapture, O_RDWR, 10).unwrap();
        let second_fd = export.open_io(GraphicsNode::WindowCapture, O_RDWR, 20).unwrap();
        let mut reply = [0; 8];
        assert_eq!(export.read(first_fd, 4, &mut reply), Err(EAGAIN));
        assert_eq!(export.write(first_fd, 0, &second.to_le_bytes()), Err(EPERM));
        assert_eq!(export.write(first_fd, 0, &first.to_le_bytes()), Ok(4));
        let watch = export.open_io(GraphicsNode::WindowCapture, O_RDONLY, 10).unwrap();
        assert_eq!(export.stat_open(GraphicsNode::WindowCapture, watch).unwrap().st_size, 0);
        assert_eq!(export.write(second_fd, 0, &second.to_le_bytes()), Ok(4));
        assert_eq!(export.stat_open(GraphicsNode::WindowCapture, watch).unwrap().st_size, 8);
        let fresh = export.open_io(GraphicsNode::WindowCapture, O_RDONLY, 20).unwrap();
        assert_eq!(export.stat_open(GraphicsNode::WindowCapture, fresh).unwrap().st_size, 0);
        assert_eq!(export.read(watch, 0, &mut reply), Ok(8));
        assert_eq!(u32::from_le_bytes(reply[..4].try_into().unwrap()), 20);
        assert_eq!(u32::from_le_bytes(reply[4..].try_into().unwrap()), second);
        assert_eq!(export.write(first_fd, 0, &first.to_le_bytes()), Err(EINVAL));
        assert_eq!(export.read(first_fd, 4, &mut reply), Ok(8));
        assert_eq!(reply, [0; 8]);
        assert_eq!(export.read(second_fd, 4, &mut reply[..3]), Ok(3));
        assert_eq!(export.read(second_fd, 7, &mut reply[3..]), Ok(5));
        assert_eq!(u32::from_le_bytes(reply[..4].try_into().unwrap()), 10);
        assert_eq!(u32::from_le_bytes(reply[4..].try_into().unwrap()), first);
        assert_eq!(export.read(second_fd, 12, &mut reply), Ok(0));
        let [a, b, c, d] = first.to_le_bytes();
        let stale_release = export.open_io(GraphicsNode::WindowCapture, O_WRONLY, 10).unwrap();
        assert_eq!(export.write(stale_release, 0, &[a, b, c, d, 2]), Ok(0));
        assert_eq!(export.windows.capture(), Some((20, second)));
        let [a, b, c, d] = second.to_le_bytes();
        let release = export.open_io(GraphicsNode::WindowCapture, O_WRONLY, 20).unwrap();
        assert_eq!(export.write(release, 0, &[a, b, c, d, 2]), Ok(5));
        assert_eq!(export.windows.capture(), None);
        export.reset_process(20);
        assert_eq!(export.stat_open(GraphicsNode::WindowCapture, fresh).unwrap().st_size, 8);
        assert_eq!(export.read(watch, 0, &mut reply), Ok(8));
        assert_eq!(reply, [0; 8]);
        assert_eq!(export.read(second_fd, 4, &mut reply), Err(EBADF));
        export.close(first_fd);
        assert!(export.open_io(GraphicsNode::WindowCapture, O_RDWR, 10) == Ok(first_fd));
    }

    #[test]
    fn capture_routes_pointer_to_an_owned_window_in_another_process() {
        use core::sync::atomic::{AtomicU32, Ordering::Relaxed};

        static WARP: AtomicU32 = AtomicU32::new(0);
        let visible = Cell::new((0, 0));
        let enabled = Cell::new(false);
        let mut export = GraphicsExport::new(Probe {
            visible: &visible,
            enabled: &enabled,
            graphics: true,
            staging: [0; HGC_FRAME_BYTES],
        }, || Ok(42)).with_pointer_output(|x, y| {
            WARP.store(u32::from(x) | (u32::from(y) << 16), Relaxed);
        });
        let renderer = export.windows.reserve(10).unwrap();
        let target = export.windows.reserve(20).unwrap();
        export.windows.publish(renderer).unwrap();
        export.windows.publish(target).unwrap();
        export.open_io(GraphicsNode::Hgc, O_WRONLY, 10).unwrap();
        let capture = GraphicsNode::WindowCapture;
        let client = export.open_io(capture, O_WRONLY, 20).unwrap();
        let former = export.open_io(capture, O_WRONLY, 10).unwrap();
        let request = |id: u32, active| {
            let [a, b, c, d] = id.to_le_bytes();
            [a, b, c, d, active]
        };
        assert_eq!(export.write(former, 0, &request(target, 1)), Err(EPERM));
        export.write(former, 0, &request(renderer, 1)).unwrap();
        export.write(client, 0, &request(target, 1)).unwrap();
        export.write(former, 0, &request(renderer, 0)).unwrap();
        let display_input = export.open_io(GraphicsNode::UserInput, O_RDONLY, 10).unwrap();
        let target_input = export.open_io(GraphicsNode::UserInput, O_RDONLY, 20).unwrap();
        export.enqueue_hardware_pointer(700, 300, 1, 1).unwrap();
        let swap = export.open_io(GraphicsNode::MouseSwap, O_WRONLY, 10).unwrap();
        let change = |expected: i32, desired: i32| {
            let mut request = [0; 8];
            request[..4].copy_from_slice(&expected.to_le_bytes());
            request[4..].copy_from_slice(&desired.to_le_bytes());
            request
        };
        assert_eq!(export.write(swap, 0, &[0, 2]), Err(EINVAL));
        assert_eq!(export.write(swap, 0, &change(0, -7)), Ok(8));
        assert_eq!(export.write(swap, 0, &change(0, 0)), Ok(0));
        let read_swap = export.open_io(GraphicsNode::MouseSwap, O_RDONLY, 20).unwrap();
        let mut previous = [0; 4];
        assert_eq!(export.read(read_swap, 0, &mut previous), Ok(4));
        assert_eq!(i32::from_le_bytes(previous), -7);
        let mut bytes = [0; SESSION_KEY_BYTES];
        assert_eq!(export.read(display_input, 0, &mut bytes), Err(crate::EAGAIN));
        assert_eq!(export.read(target_input, 0, &mut bytes), Ok(SESSION_KEY_BYTES));
        assert_eq!(SessionInput::from_bytes(bytes), Some(SessionInput::Pointer(SessionPointer {
            process: 20, capture: target, target: 0, target_subtree: false, x: 700, y: 300, action: 1, buttons: 1, swapped: false, time_us: 42,
        })));
        let writer = export.open_io(GraphicsNode::UserPointer, O_WRONLY, 10).unwrap();
        let mut move_request = [0; 9];
        move_request[..4].copy_from_slice(&700i32.to_le_bytes());
        move_request[4..8].copy_from_slice(&300i32.to_le_bytes());
        move_request[8] = USER_POINTER_MOVE;
        assert_eq!(export.write(writer, 0, &move_request), Ok(move_request.len()));
        assert_eq!(WARP.load(Relaxed), 700 | (300 << 16));
        assert_eq!(export.read(display_input, 0, &mut bytes), Err(crate::EAGAIN));
        assert_eq!(export.read(target_input, 0, &mut bytes), Ok(SESSION_KEY_BYTES));
        assert_eq!(SessionInput::from_bytes(bytes), Some(SessionInput::Pointer(SessionPointer {
            process: 20, capture: target, target: 0, target_subtree: false, x: 700, y: 300, action: 0, buttons: 1, swapped: true, time_us: 42,
        })));
        assert_eq!(export.write(swap, 0, &change(-7, 0)), Ok(8));
        let mut clip = [0; 16];
        for (field, value) in clip.chunks_exact_mut(4).zip([600i32, 200, 650, 250]) {
            field.copy_from_slice(&value.to_le_bytes());
        }
        assert_eq!(export.write(writer, 0, &clip), Ok(clip.len()));
        assert_eq!(export.pointer, [649, 249]);
        assert_eq!(export.message_stamp().unwrap().position, [700, 300]);
        assert_eq!(export.read(target_input, 0, &mut bytes), Err(crate::EAGAIN));
        export.write(client, 0, &request(target, 0)).unwrap();
        assert_eq!(export.read(target_input, 0, &mut bytes), Err(crate::EAGAIN));
        assert_eq!(export.read(display_input, 0, &mut bytes), Ok(SESSION_KEY_BYTES));
        assert_eq!(SessionInput::from_bytes(bytes), Some(SessionInput::Pointer(SessionPointer {
            process: 10, capture: 0, target: 0, target_subtree: false, x: 649, y: 249, action: 0, buttons: 1, swapped: false, time_us: 42,
        })));
        assert_eq!(export.message_stamp().unwrap().position, [700, 300]);
        export.write(client, 0, &request(target, 0)).unwrap();
        assert_eq!(export.read(display_input, 0, &mut bytes), Err(crate::EAGAIN));
        export.release_window(20, target, None).unwrap();
        export.enqueue_hardware_pointer(701, 301, 2, 0).unwrap();
        assert_eq!(export.read(display_input, 0, &mut bytes), Ok(SESSION_KEY_BYTES));
        assert_eq!(SessionInput::from_bytes(bytes), Some(SessionInput::Pointer(SessionPointer {
            process: 10, capture: 0, target: 0, target_subtree: false, x: 649, y: 249, action: 2, buttons: 0, swapped: false, time_us: 42,
        })));
        assert_eq!(export.message_stamp().unwrap().position, [649, 249]);
        assert_eq!(WARP.load(Relaxed), 700 | (300 << 16));
        assert_eq!(export.write(writer, 0, &move_request), Ok(move_request.len()));
        assert_eq!(WARP.load(Relaxed), 649 | (249 << 16));
    }

    #[test]
    fn published_bounds_route_pointer_before_display_owner_fallback() {
        let visible = Cell::new((0, 0));
        let enabled = Cell::new(false);
        let mut export = GraphicsExport::new(Probe {
            visible: &visible,
            enabled: &enabled,
            graphics: true,
            staging: [0; HGC_FRAME_BYTES],
        }, || Ok(42));
        let front = export.windows.reserve(20).unwrap();
        let back = export.windows.reserve(30).unwrap();
        let renderer = export.windows.reserve(10).unwrap();
        for id in [front, back, renderer] {
            export.windows.publish(id).unwrap();
        }
        export.open_io(GraphicsNode::Hgc, O_WRONLY, 10).unwrap();
        let record = |id, order, rect: [i32; 4]| {
            let mut bytes = [0; 28];
            for (field, value) in bytes.chunks_exact_mut(4).zip(
                [USER_TOP_LEVEL_BOUNDS | 1, id, order].into_iter().chain(rect.map(|edge| edge as u32)),
            ) {
                field.copy_from_slice(&value.to_le_bytes());
            }
            bytes
        };
        export.write_top_level(30, 0, &record(back, 0, [0, 0, 80, 90])).unwrap();
        export.write_top_level(20, 0, &record(front, 2, [-5, -6, 40, 50])).unwrap();
        assert_eq!(export.write_top_level(20, 0, &record(front, 2, [10, 0, 0, 10])), Err(EINVAL));
        let query = export.open_io(GraphicsNode::FindWindow, O_RDWR, 10).unwrap();
        let mut request = [0; 9];
        request[0] = super::super::USER_WINDOW_FIND_POINT;
        request[1..5].copy_from_slice(&(-2i32).to_le_bytes());
        request[5..].copy_from_slice(&25i32.to_le_bytes());
        assert_eq!(export.write(query, 0, &request[..8]), Err(EINVAL));
        assert_eq!(export.write(query, 0, &request), Ok(9));
        let mut identity = [0; 8];
        assert_eq!(export.read(query, 9, &mut identity), Ok(8));
        assert_eq!(&identity[..4], &20u32.to_le_bytes());
        assert_eq!(&identity[4..], &front.to_le_bytes());
        assert_eq!(export.read(query, 17, &mut identity), Ok(0));
        export.close(query);
        let query = export.open_io(GraphicsNode::FindWindow, O_RDWR, 10).unwrap();
        request[1..5].copy_from_slice(&20i32.to_le_bytes());
        assert_eq!(export.write(query, 0, &request), Ok(9));
        assert_eq!(export.read(query, 9, &mut identity), Ok(8));
        assert_eq!(&identity[..4], &20u32.to_le_bytes());
        assert_eq!(&identity[4..], &front.to_le_bytes());
        assert_eq!(export.read(query, 17, &mut identity), Ok(8));
        assert_eq!(&identity[..4], &30u32.to_le_bytes());
        assert_eq!(&identity[4..], &back.to_le_bytes());
        assert_eq!(export.read(query, 25, &mut identity), Ok(0));
        let display = export.open_io(GraphicsNode::UserInput, O_RDONLY, 10).unwrap();
        let remote_front = export.open_io(GraphicsNode::UserInput, O_RDONLY, 20).unwrap();
        let remote_back = export.open_io(GraphicsNode::UserInput, O_RDONLY, 30).unwrap();
        let mut bytes = [0; SESSION_KEY_BYTES];
        export.enqueue_hardware_pointer(20, 25, 1, 1).unwrap();
        assert_eq!(export.read(remote_front, 0, &mut bytes), Ok(SESSION_KEY_BYTES));
        assert_eq!(export.read(remote_back, 0, &mut bytes), Err(crate::EAGAIN));
        export.enqueue_hardware_pointer(40, 25, 2, 0).unwrap();
        assert_eq!(export.read(remote_back, 0, &mut bytes), Ok(SESSION_KEY_BYTES));
        export.write_top_level(20, 0, &record(front, 3, [0; 4])).unwrap();
        export.enqueue_hardware_pointer(20, 25, 1, 1).unwrap();
        assert_eq!(export.read(remote_front, 0, &mut bytes), Err(crate::EAGAIN));
        assert_eq!(export.read(remote_back, 0, &mut bytes), Ok(SESSION_KEY_BYTES));
        export.enqueue_hardware_pointer(80, 25, 2, 0).unwrap();
        assert_eq!(export.read(display, 0, &mut bytes), Ok(SESSION_KEY_BYTES));
    }

    #[test]
    fn top_level_snapshot_uses_only_validated_owned_windows_and_clears_on_release() {
        const MSIZE: usize = dcpu32_os_abi::IO_BUFFER_MAX;
        let visible = Cell::new((0, 0));
        let enabled = Cell::new(false);
        let mut atom_storage = [0; 512];
        let export = GraphicsExport::new(Probe {
            visible: &visible,
            enabled: &enabled,
            graphics: true,
            staging: [0; HGC_FRAME_BYTES],
        }, || Ok(0)).with_registered_messages(&mut atom_storage).with_system_menu_trees(crate::SharedRam::allocate);
        let mut server = Session::new(export, MSIZE as u32);
        let process = Cell::new(0);
        let reset = Cell::new(None);
        let mut buffer = [0; MSIZE];
        let mut client = Client::new(&mut buffer, |output: &mut [u8], length| {
            if let Some(pid) = reset.take() {
                server.export_mut().reset_process(pid);
            }
            let mut input = [0; MSIZE];
            input[..length].copy_from_slice(&output[..length]);
            server.handle_for_process(&input[..length], output, process.get()).map_err(|_| EINVAL)
        });
        client.negotiate().unwrap();
        let (root, _) = client.attach(0, b"root", b"").unwrap();
        let open = |client: &mut Client<'_, _>, name: &[u8], flags| {
            let Walk::Complete { fid, .. } = client.walk(root, &[name]).unwrap() else { panic!("missing device") };
            let result = client.open(fid, flags);
            if result.is_err() {
                client.clunk(fid).unwrap();
            }
            result
        };
        assert_eq!(open(&mut client, b"usertoplevel", O_WRONLY), Err(EPERM));
        assert_eq!(open(&mut client, b"usertoplevel", O_RDWR), Err(EACCES));
        assert_eq!(open(&mut client, b"usermenuflags", O_WRONLY), Err(ENOENT));
        let register = |client: &mut Client<'_, _>| {
            let file = open(client, b"userwindow", O_RDONLY).unwrap();
            let mut id = [0; 4];
            assert_eq!(client.read(file, 0, &mut id), Ok(4));
            client.clunk(file.fid).unwrap();
            u32::from_le_bytes(id)
        };
        let encode = |entries: &[(u32, u32)]| {
            let mut bytes = Vec::from((entries.len() as u32).to_le_bytes());
            for &(id, group) in entries {
                bytes.extend_from_slice(&id.to_le_bytes());
                bytes.extend_from_slice(&group.to_le_bytes());
            }
            bytes
        };
        let reader = open(&mut client, b"usertoplevel", O_RDONLY).unwrap();
        let layout = open(&mut client, b"userlayout", O_RDONLY).unwrap();
        assert_eq!(open(&mut client, b"userlayout", O_WRONLY), Err(EACCES));
        let counts = |client: &mut Client<'_, _>| {
            let mut bytes = [0; 8];
            assert_eq!(client.read(layout, 0, &mut bytes), Ok(bytes.len()));
            let (tiles, ordinary) = bytes.split_at(4);
            (u32::from_le_bytes(tiles.try_into().unwrap()), u32::from_le_bytes(ordinary.try_into().unwrap()))
        };
        let snapshot = |client: &mut Client<'_, _>| {
            let mut bytes = [0; USER_TOP_LEVEL_SNAPSHOT_BYTES];
            let length = client.read(reader, 0, &mut bytes).unwrap();
            let count = u32::from_le_bytes(bytes[..4].try_into().unwrap()) as usize;
            assert_eq!(length, 4 + 16 * count);
            let records: Vec<[u32; 4]> = bytes[4..length].chunks_exact(16).map(|record| {
                core::array::from_fn(|field| u32::from_le_bytes(record[field * 4..][..4].try_into().unwrap()))
            }).collect();
            records
        };

        process.set(10);
        assert_eq!(open(&mut client, b"usertoplevel", O_WRONLY), Err(ENOENT));
        let desktop = register(&mut client);
        let first = register(&mut client);
        let second = register(&mut client);
        let own = open(&mut client, b"usertoplevel", O_WRONLY).unwrap();
        let menu_writer = open(&mut client, b"usermenuflags", O_WRONLY).unwrap();
        let mut flags_update = [0; 12];
        flags_update[8] = 8;
        assert_eq!(client.write(menu_writer, 0, &flags_update), Ok(12));
        assert_eq!(client.write(menu_writer, 0, &flags_update), Err(crate::EAGAIN));
        flags_update[8] = 0xff;
        assert_eq!(client.write(menu_writer, 0, &flags_update), Err(EINVAL));
        client.clunk(menu_writer.fid).unwrap();
        process.set(20);
        let flags_reader = open(&mut client, b"usermenuflags", O_RDONLY).unwrap();
        let mut flags = [0; SYSTEM_MENU_FLAG_COUNT * 4];
        assert_eq!(client.read(flags_reader, 0, &mut flags), Ok(flags.len()));
        assert_eq!(&flags[..4], &[8, 0, 0, 0]);
        assert_eq!(client.write(flags_reader, 0, &flags_update), Err(EBADF));
        client.clunk(flags_reader.fid).unwrap();
        assert_eq!(open(&mut client, b"usermenuitems", O_WRONLY), Err(ENOENT));
        assert_eq!(open(&mut client, b"usermenutoporder", O_WRONLY), Err(ENOENT));
        let ordered = open(&mut client, b"usermenutoporder", O_RDONLY).unwrap();
        let children = open(&mut client, b"usermenuchildorder", O_RDONLY).unwrap();
        process.set(10);
        let order_writer = open(&mut client, b"usermenutoporder", O_WRONLY).unwrap();
        let mut insertion = [0; 17];
        insertion[5] = 8;
        insertion[9] = 1;
        insertion[10..14].copy_from_slice(&0x1_0156_u32.to_le_bytes());
        insertion[14..].copy_from_slice(b"New");
        assert_eq!(client.write(order_writer, 1, &insertion), Err(EINVAL));
        assert_eq!(client.write(order_writer, 0, &insertion), Ok(insertion.len()));
        process.set(20);
        let mut ordered_items = [0; SYSTEM_MENU_MAX_ITEMS * SYSTEM_MENU_ORDER_RECORD_BYTES];
        assert_eq!(client.read(ordered, 0, &mut ordered_items), Ok(6 * SYSTEM_MENU_ORDER_RECORD_BYTES));
        let inserted = &ordered_items[..SYSTEM_MENU_ORDER_RECORD_BYTES];
        assert_eq!(&inserted[..12], b"\x06\0\0\0\x08\0\0\0\x03New");
        assert_eq!(&inserted[105..], &[1, 0x56, 1, 1, 0]);
        process.set(10);
        let mut inserted_flags = [2, 6, 0, 0, 0, 8, 0, 0, 0, 0, 0, 0, 0];
        let mut inserted_kind = [0; 23];
        inserted_kind[0] = 3;
        inserted_kind[1] = 6;
        inserted_kind[9..14].copy_from_slice(&[1, 0x56, 1, 1, 0]);
        inserted_kind[14] = 2;
        inserted_kind[18] = 2;
        assert_eq!(client.write(order_writer, 0, &inserted_flags), Ok(13));
        assert_eq!(client.write(order_writer, 0, &inserted_flags), Err(crate::EAGAIN));
        assert_eq!(client.write(order_writer, 0, &inserted_kind), Ok(23));
        inserted_kind[5] = 2;
        assert_eq!(client.write(order_writer, 0, &inserted_kind), Err(crate::EAGAIN));
        inserted_flags[5] = 2;
        assert_eq!(client.write(order_writer, 0, &inserted_flags), Ok(13));
        assert_eq!(client.read(ordered, 0, &mut ordered_items), Ok(6 * SYSTEM_MENU_ORDER_RECORD_BYTES));
        assert_eq!(&ordered_items[105..110], &[2, 0, 0, 0, 0]);
        process.set(20);
        assert_eq!(&ordered_items[SYSTEM_MENU_ORDER_RECORD_BYTES..][..4], &[0; 4]);
        assert_eq!(client.read(children, 0, &mut ordered_items), Ok(SYSTEM_MENU_ORDER_RECORD_BYTES));
        assert_eq!(&ordered_items[..4], &[5, 0, 0, 0]);
        client.clunk(children.fid).unwrap();
        process.set(10);
        let items_writer = open(&mut client, b"usermenuitems", O_WRONLY).unwrap();
        let mut item_update = [0; 17];
        item_update[4] = 8;
        item_update[8] = 0x88;
        item_update[12..].copy_from_slice(b"Label");
        assert_eq!(client.write(items_writer, 0, &item_update), Ok(item_update.len()));
        assert_eq!(client.write(items_writer, 0, &item_update), Err(crate::EAGAIN));
        item_update[4] = 0x88;
        item_update[12] = 0;
        assert_eq!(client.write(items_writer, 0, &item_update), Err(EINVAL));
        process.set(20);
        let items_reader = open(&mut client, b"usermenuitems", O_RDONLY).unwrap();
        let mut records = [0; SYSTEM_MENU_FLAG_COUNT * (5 + SYSTEM_MENU_LABEL_BYTES)];
        assert_eq!(client.read(items_reader, 0, &mut records), Ok(records.len()));
        assert_eq!(&records[..10], b"\x88\0\0\0\x05Label");
        process.set(10);
        let command_writer = open(&mut client, b"usermenucommands", O_WRONLY).unwrap();
        let mut replacement = [0; 22];
        replacement[4] = 0x88;
        replacement[8] = 2;
        replacement[17] = 3;
        replacement[18..].copy_from_slice(&0x1_0156_u32.to_le_bytes());
        assert_eq!(client.write(command_writer, 0, &replacement), Ok(22));
        replacement[4] = 2;
        assert_eq!(client.write(command_writer, 0, &replacement), Err(crate::EAGAIN));
        client.clunk(command_writer.fid).unwrap();
        process.set(20);
        let command_reader = open(&mut client, b"usermenucommands", O_RDONLY).unwrap();
        let mut commands = [0; SYSTEM_MENU_FLAG_COUNT * (10 + SYSTEM_MENU_LABEL_BYTES)];
        assert_eq!(client.read(command_reader, 0, &mut commands), Ok(commands.len()));
        assert_eq!(&commands[..5], &[2, 0, 0, 0, 0]);
        assert_eq!(&commands[101..106], &[3, 0x56, 1, 1, 0]);
        client.clunk(command_reader.fid).unwrap();
        process.set(10);
        let mut removal = [0; 12];
        removal[..4].copy_from_slice(&USER_SYSTEM_MENU_REMOVE.to_le_bytes());
        assert_eq!(client.write(items_writer, 0, &removal), Ok(12));
        assert_eq!(client.write(items_writer, 0, &removal), Ok(12));
        assert_eq!(client.write(order_writer, 0, &insertion), Err(ENOENT));
        assert_eq!(client.write(order_writer, 0, &[1, 6, 0, 0, 0]), Ok(5));
        assert_eq!(client.write(order_writer, 0, &[1, 6, 0, 0, 0]), Err(ENOENT));
        insertion[1..5].copy_from_slice(&SYSTEM_MENU_ORDER_END.to_le_bytes());
        assert_eq!(client.write(order_writer, 0, &insertion), Ok(insertion.len()));
        assert_eq!(client.read(ordered, 0, &mut ordered_items), Ok(5 * SYSTEM_MENU_ORDER_RECORD_BYTES));
        assert_eq!(&ordered_items[4 * SYSTEM_MENU_ORDER_RECORD_BYTES..][..4], &[7, 0, 0, 0]);
        let mut popup = [0; 20];
        popup[1..5].copy_from_slice(&SYSTEM_MENU_ORDER_END.to_le_bytes());
        popup[9] = 4;
        popup[14..].copy_from_slice(b"\x04More\0");
        let insert_exchange = open(&mut client, b"usermenutoporder", O_RDWR).unwrap();
        let mut reply = [0; 8];
        assert_eq!(client.read(insert_exchange, 0, &mut reply), Err(EAGAIN));
        assert_eq!(client.write(insert_exchange, 0, &popup[..19]), Err(EINVAL));
        assert_eq!(client.write(insert_exchange, 0, &popup), Ok(20));
        assert_eq!(client.write(insert_exchange, 0, &popup), Err(EINVAL));
        client.clunk(order_writer.fid).unwrap();
        process.set(20);
        assert_eq!(client.read(ordered, 0, &mut ordered_items), Ok(6 * SYSTEM_MENU_ORDER_RECORD_BYTES));
        let popup_row = &ordered_items[5 * SYSTEM_MENU_ORDER_RECORD_BYTES..][..SYSTEM_MENU_ORDER_RECORD_BYTES];
        assert_eq!(&popup_row[..4], &[8, 0, 0, 0]);
        assert_eq!(&popup_row[105..], &[4, 9, 0, 0, 0]);
        let Walk::Complete { fid, .. } = client.walk(root, &[b"usermenutrees", b"9"]).unwrap() else { panic!("missing tree") };
        assert_eq!(client.open(fid, O_WRONLY), Err(EACCES));
        let tree = client.open(fid, O_RDONLY).unwrap();
        let mut packet = [0xff; 16];
        assert_eq!(client.read(tree, 0, &mut packet), Ok(1));
        assert_eq!(packet[0], 0);
        assert_eq!(client.read(tree, 1, &mut packet), Ok(0));
        process.set(10);
        let order_writer = open(&mut client, b"usermenutoporder", O_WRONLY).unwrap();
        let mut replace_popup = [0; 30];
        replace_popup[0] = 3;
        replace_popup[1] = 8;
        replace_popup[9..14].copy_from_slice(&[4, 9, 0, 0, 0]);
        replace_popup[18] = 4;
        replace_popup[23..29].copy_from_slice(b"\x05Other");
        let replace_exchange = open(&mut client, b"usermenutoporder", O_RDWR).unwrap();
        assert_eq!(client.write(replace_exchange, 0, &replace_popup), Ok(30));
        assert_eq!(client.write(order_writer, 0, &replace_popup), Err(crate::EAGAIN));
        assert_eq!(client.read(replace_exchange, 30, &mut reply), Ok(8));
        assert_eq!(reply, [8, 0, 0, 0, 10, 0, 0, 0]);
        assert_eq!(client.read(insert_exchange, 20, &mut reply[..4]), Ok(4));
        assert_eq!(client.read(insert_exchange, 24, &mut reply[4..]), Ok(4));
        assert_eq!(reply, [8, 0, 0, 0, 9, 0, 0, 0]);
        assert_eq!(client.read(insert_exchange, 28, &mut reply), Ok(0));
        client.clunk(replace_exchange.fid).unwrap();
        client.clunk(insert_exchange.fid).unwrap();
        process.set(20);
        assert_eq!(client.read(tree, 0, &mut packet), Err(ENOENT));
        client.clunk(tree.fid).unwrap();
        let Walk::Complete { fid, .. } = client.walk(root, &[b"usermenutrees", b"10"]).unwrap() else { panic!("missing replacement") };
        let tree = client.open(fid, O_RDONLY).unwrap();
        assert_eq!(client.read(tree, 0, &mut packet), Ok(1));
        process.set(10);
        assert_eq!(client.write(order_writer, 0, &[1, 8, 0, 0, 0]), Ok(5));
        assert_eq!(client.read(tree, 0, &mut packet), Err(ENOENT));
        client.clunk(tree.fid).unwrap();
        let exchange = open(&mut client, b"usermenutoporder", O_RDWR).unwrap();
        replace_popup[1] = 1;
        replace_popup[9..14].fill(0);
        assert_eq!(client.write(exchange, 0, &replace_popup), Ok(30));
        assert_eq!(client.read(exchange, 30, &mut reply), Ok(8));
        assert_eq!(reply, [1, 0, 0, 0, 11, 0, 0, 0]);
        client.clunk(exchange.fid).unwrap();
        let Walk::Complete { fid, .. } = client.walk(root, &[b"usermenutrees", b"11"]).unwrap() else { panic!("missing tree") };
        let builtin_tree = client.open(fid, O_RDONLY).unwrap();
        let legacy = open(&mut client, b"usermenuflags", O_WRONLY).unwrap();
        let mut check = [0; 12];
        check[0] = 1;
        check[8] = 8;
        assert_eq!(client.write(legacy, 0, &check), Ok(12));
        client.clunk(legacy.fid).unwrap();
        let commands = open(&mut client, b"usermenucommands", O_RDONLY).unwrap();
        let mut legacy_records = [0; 6 * 106];
        assert_eq!(client.read(commands, 0, &mut legacy_records), Ok(legacy_records.len()));
        assert_eq!(&legacy_records[106..110], &[8, 0, 0, 0]);
        assert_eq!(&legacy_records[207..212], &[4, 11, 0, 0, 0]);
        client.clunk(commands.fid).unwrap();
        let mut restore = [0; 23];
        restore[0] = 3;
        restore[1] = 1;
        restore[9..14].copy_from_slice(&[4, 11, 0, 0, 0]);
        restore[18..23].copy_from_slice(&[1, 0x10, 0xf0, 0, 0]);
        assert_eq!(client.write(order_writer, 0, &restore), Err(crate::EAGAIN));
        restore[5] = 8;
        assert_eq!(client.write(order_writer, 0, &restore), Ok(23));
        assert_eq!(client.read(builtin_tree, 0, &mut packet), Err(ENOENT));
        client.clunk(builtin_tree.fid).unwrap();
        let mut bitmap = [0; 30];
        bitmap[..4].copy_from_slice(b"D32B");
        bitmap[8] = 2;
        bitmap[12] = 1;
        bitmap[16] = 2;
        bitmap[20] = 1;
        bitmap[24] = 1;
        bitmap[28] = 0x80;
        let mut bitmap_command = [0; 58];
        bitmap_command[0] = 3;
        bitmap_command[1] = 1;
        bitmap_command[9..14].copy_from_slice(&[1, 0x10, 0xf0, 0, 0]);
        bitmap_command[18] = 5;
        bitmap_command[24..28].copy_from_slice(&0x1_0156_u32.to_le_bytes());
        bitmap_command[28..].copy_from_slice(&bitmap);
        let bitmap_exchange = open(&mut client, b"usermenutoporder", O_RDWR).unwrap();
        assert_eq!(client.write(bitmap_exchange, 0, &bitmap_command[..57]), Err(EINVAL));
        assert_eq!(client.write(bitmap_exchange, 0, &bitmap_command), Ok(58));
        assert_eq!(client.read(bitmap_exchange, 58, &mut reply), Ok(8));
        assert_eq!(reply, [1, 0, 0, 0, 12, 0, 0, 0]);
        client.clunk(bitmap_exchange.fid).unwrap();
        process.set(20);
        let Walk::Complete { fid, .. } = client.walk(root, &[b"usermenutrees", b"12"]).unwrap() else { panic!("missing bitmap") };
        let raster = client.open(fid, O_RDONLY).unwrap();
        let mut bitmap_bytes = [0; 34];
        assert_eq!(client.read(raster, 0, &mut bitmap_bytes), Ok(34));
        assert_eq!(&bitmap_bytes[..4], &0x1_0156_u32.to_le_bytes());
        assert_eq!(&bitmap_bytes[4..], &bitmap);
        process.set(10);
        let mut bitmap_submenu = [0; 59];
        bitmap_submenu[..24].copy_from_slice(&bitmap_command[..24]);
        bitmap_submenu[9..14].copy_from_slice(&[5, 12, 0, 0, 0]);
        bitmap_submenu[18] = 6;
        bitmap_submenu[24..28].copy_from_slice(&(bitmap.len() as u32).to_le_bytes());
        bitmap_submenu[28..58].copy_from_slice(&bitmap);
        assert_eq!(client.write(order_writer, 0, &bitmap_submenu[..58]), Err(EINVAL));
        assert_eq!(client.read(raster, 0, &mut bitmap_bytes), Ok(34));
        assert_eq!(client.write(order_writer, 0, &bitmap_submenu), Ok(59));
        assert_eq!(client.read(raster, 0, &mut bitmap_bytes), Err(ENOENT));
        client.clunk(raster.fid).unwrap();
        let Walk::Complete { fid, .. } = client.walk(root, &[b"usermenutrees", b"13"]).unwrap() else { panic!("missing bitmap subtree") };
        let raster = client.open(fid, O_RDONLY).unwrap();
        assert_eq!(client.read(raster, 34, &mut bitmap_bytes), Ok(1));
        assert_eq!(bitmap_bytes[0], 0);
        restore[5] = 0;
        restore[9..14].copy_from_slice(&[6, 13, 0, 0, 0]);
        assert_eq!(client.write(order_writer, 0, &restore), Ok(23));
        assert_eq!(client.read(raster, 0, &mut bitmap_bytes), Err(ENOENT));
        client.clunk(raster.fid).unwrap();
        let mut large_request = [0; 5056];
        large_request[..24].copy_from_slice(&bitmap_command[..24]);
        large_request[28..56].copy_from_slice(&bitmap[..28]);
        large_request[24..28].copy_from_slice(&0x1_0156_u32.to_le_bytes());
        large_request[36..40].copy_from_slice(&8_u32.to_le_bytes());
        large_request[40..44].copy_from_slice(&2500_u32.to_le_bytes());
        large_request[5055] = 0x7e;
        let [a, b, c, d] = (large_request.len() as u32).to_le_bytes();
        let start = [USER_SYSTEM_MENU_UPLOAD, a, b, c, d];
        let abandoned = open(&mut client, b"usermenutoporder", O_RDWR).unwrap();
        assert_eq!(client.write(abandoned, 0, &start), Ok(5));
        assert_eq!(client.write(abandoned, 5, &large_request[..800]), Ok(800));
        assert_eq!(client.read(abandoned, 805, &mut reply), Err(EAGAIN));
        client.clunk(abandoned.fid).unwrap();

        let original = open(&mut client, b"usermenucommands", O_RDONLY).unwrap();
        assert_eq!(client.read(original, 0, &mut legacy_records), Ok(legacy_records.len()));
        assert_eq!(&legacy_records[207..212], &[1, 0x10, 0xf0, 0, 0]);
        let complete = open(&mut client, b"usermenutoporder", O_RDWR).unwrap();
        let stale = open(&mut client, b"usermenutoporder", O_RDWR).unwrap();
        for writer in [complete, stale] {
            assert_eq!(client.write(writer, 0, &start), Ok(5));
            assert_eq!(client.write(writer, 6, &large_request[..3000]), Err(EINVAL));
            assert_eq!(client.write(writer, 5, &large_request[..3000]), Ok(3000));
        }
        assert_eq!(client.read(original, 0, &mut legacy_records), Ok(legacy_records.len()));
        assert_eq!(&legacy_records[207..212], &[1, 0x10, 0xf0, 0, 0]);
        assert_eq!(client.write(complete, 3005, &large_request[3000..]), Ok(2056));
        assert_eq!(client.read(complete, 5061, &mut reply), Ok(8));
        assert_eq!(reply, [1, 0, 0, 0, 14, 0, 0, 0]);
        assert_eq!(client.write(stale, 3005, &large_request[3000..]), Err(EAGAIN));
        assert_eq!(client.read(stale, 5061, &mut reply), Err(EAGAIN));
        client.clunk(stale.fid).unwrap();
        client.clunk(complete.fid).unwrap();
        client.clunk(original.fid).unwrap();
        process.set(20);
        let Walk::Complete { fid, .. } = client.walk(root, &[b"usermenutrees", b"14"]).unwrap() else { panic!("missing large image") };
        let large_image = client.open(fid, O_RDONLY).unwrap();
        let mut last = [0; 2];
        assert_eq!(client.read(large_image, 5030, &mut last), Ok(2));
        assert_eq!(last, [0, 0x7e]);
        client.clunk(large_image.fid).unwrap();
        process.set(10);
        restore[9..14].copy_from_slice(&[5, 14, 0, 0, 0]);
        assert_eq!(client.write(order_writer, 0, &restore), Ok(23));
        client.clunk(ordered.fid).unwrap();
        client.clunk(order_writer.fid).unwrap();
        item_update[12] = b'L';
        assert_eq!(client.write(items_writer, 0, &item_update), Err(ENOENT));
        client.clunk(items_writer.fid).unwrap();
        process.set(20);
        assert_eq!(client.read(items_reader, 0, &mut records), Ok(records.len()));
        assert_eq!(&records[..10], b"\x02\0\0\0\xfe\0\0\0\0\0");
        client.clunk(items_reader.fid).unwrap();
        process.set(10);
        assert!(snapshot(&mut client).is_empty());
        assert_eq!(counts(&mut client), (0, 0));
        let order = encode(&[(second, 1), (first, 3)]);
        assert_eq!(client.write(own, 0, &order), Ok(order.len()));

        process.set(20);
        let foreign = register(&mut client);
        let other = open(&mut client, b"usertoplevel", O_WRONLY).unwrap();
        let invalid = encode(&[(foreign, 0), (desktop, 2)]);
        assert_eq!(client.write(other, 0, &invalid), Err(EPERM));
        let order = encode(&[(foreign, 0)]);
        assert_eq!(client.write(other, 0, &order), Ok(order.len()));
        assert_eq!(client.read(reader, 0, &mut [0; 4]), Err(EINVAL));

        process.set(10);
        assert_eq!(client.write(own, 0, &encode(&[(first, 0), (first, 1)])), Err(EINVAL));
        assert_eq!(client.write(own, 0, &encode(&[(first, 4)])), Err(EINVAL));
        assert_eq!(client.write(own, 0, &[1, 0, 0, 0]), Err(EINVAL));
        assert_eq!(client.write(own, 4, &encode(&[])), Err(EINVAL));
        assert_eq!(snapshot(&mut client), [[20, foreign, 0, 0], [10, second, 1, 0], [10, first, 3, 1]]);

        let order = encode(&[(first, 2)]);
        assert_eq!(client.write(own, 0, &order), Ok(order.len()));
        assert_eq!(snapshot(&mut client), [[20, foreign, 0, 0], [10, first, 2, 0]]);
        let release = open(&mut client, b"userwindow", O_WRONLY).unwrap();
        assert_eq!(client.write(release, 0, &first.to_le_bytes()), Ok(4));
        assert_eq!(snapshot(&mut client), [[20, foreign, 0, 0]]);
        reset.set(Some(20));
        assert!(snapshot(&mut client).is_empty());
        process.set(20);
        let replacement = register(&mut client);
        let order = encode(&[(replacement, 0)]);
        assert_eq!(client.write(other, 0, &order), Err(EBADF));
        let other = open(&mut client, b"usertoplevel", O_WRONLY).unwrap();
        assert_eq!(client.write(other, 0, &order), Ok(order.len()));
        assert_eq!(snapshot(&mut client), [[20, replacement, 0, 0]]);

        process.set(10);
        let updated = encode(&[(second, 0)]);
        assert_eq!(client.write(own, 0, &updated), Ok(updated.len()));
        assert_eq!(snapshot(&mut client), [[10, second, 0, 0], [20, replacement, 0, 0]]);
        process.set(20);
        assert_eq!(client.write(other, 0, &order), Ok(order.len()));
        assert_eq!(snapshot(&mut client), [[10, second, 0, 0], [20, replacement, 0, 0]]);
        let raised = encode(&[(replacement, USER_TOP_LEVEL_RAISE)]);
        assert_eq!(client.write(other, 0, &raised), Ok(raised.len()));
        assert_eq!(snapshot(&mut client), [[20, replacement, 0, 0], [10, second, 0, 0]]);

        // A tile's normal origin determines enumeration even when a foreign tile is raised.
        let tile = |id: u32, x: i32| {
            let mut packet = Vec::from((USER_TOP_LEVEL_TILE_ORIGINS | 1).to_le_bytes());
            for field in [id, USER_TOP_LEVEL_TILE, x as u32, 0] {
                packet.extend_from_slice(&field.to_le_bytes());
            }
            packet
        };
        let right = tile(replacement, 40);
        assert_eq!(client.write(other, 0, &right), Ok(right.len()));
        process.set(10);
        let left = tile(second, -12);
        assert_eq!(client.write(own, 0, &left), Ok(left.len()));
        assert_eq!(snapshot(&mut client), [[10, second, 0, 0], [20, replacement, 0, 0]]);
        assert_eq!(counts(&mut client), (2, 2));
        assert_eq!(client.write(own, 0, &left[..16]), Err(EINVAL));
        assert_eq!(client.write(own, 0, &encode(&[(second, USER_TOP_LEVEL_TILE)])), Err(EINVAL));
        process.set(20);
        assert_eq!(client.write(other, 0, &order), Ok(order.len()));

        let named = |id, caption: &[u8]| {
            let mut packet = [0; 4 + USER_TOP_LEVEL_NAMED_RECORD_BYTES];
            packet[..4].copy_from_slice(&(USER_TOP_LEVEL_NAMED | 1).to_le_bytes());
            packet[4..8].copy_from_slice(&u32::to_le_bytes(id));
            packet[12] = 5;
            packet[13] = caption.len() as u8;
            packet[14..19].copy_from_slice(b"panel");
            let start = 14 + USER_WINDOW_CLASS_BYTES;
            packet[start..start + caption.len()].copy_from_slice(caption);
            packet
        };
        let lookup = |client: &mut Client<'_, _>, query: &[u8]| {
            let file = open(client, b"userfind", O_RDWR).unwrap();
            assert_eq!(client.write(file, 0, query), Ok(query.len()));
            let offset = query.len() as u64;
            let mut reply = [0; 8];
            assert_eq!(client.read(file, offset, &mut reply[..3]), Ok(3));
            assert_eq!(client.read(file, offset + 3, &mut reply[3..]), Ok(5));
            assert_eq!(client.read(file, offset + 8, &mut reply), Ok(0));
            client.clunk(file.fid).unwrap();
            (u32::from_le_bytes(reply[..4].try_into().unwrap()), u32::from_le_bytes(reply[4..].try_into().unwrap()))
        };
        let packet = named(second, b"sample");
        assert_eq!(client.write(own, 0, &packet), Ok(packet.len()));
        let packet = named(replacement, b"sample");
        assert_eq!(client.write(other, 0, &packet), Ok(packet.len()));
        assert_eq!(lookup(&mut client, b"\x05\x06panelsample"), (20, replacement));
        assert_eq!(lookup(&mut client, b"\xff\x05sampl"), (0, 0));
        assert_eq!(lookup(&mut client, b"\x04\x06idlesample"), (0, 0));
        assert_eq!(lookup(&mut client, b"\x84\x06idlesample"), (20, replacement));
        let mut long_query = Vec::from([crate::ninep::USER_WINDOW_FIND_LONG_CLASS, 0xff, 255]);
        long_query.extend_from_slice(&[b'z'; 255]);
        assert_eq!(lookup(&mut client, &long_query), (20, replacement));
        process.set(30);
        for name in [b"EVENT".as_slice(), &[b'Z'; 255]] {
            let message = open(&mut client, b"usermsg", O_RDWR).unwrap();
            assert_eq!(client.write(message, 0, name), Ok(name.len()));
            client.clunk(message.fid).unwrap();
        }
        process.set(20);
        assert_eq!(lookup(&mut client, b"\x85\xffevent"), (0, 0));
        assert_eq!(lookup(&mut client, &long_query), (0, 0));
        let malformed = open(&mut client, b"userfind", O_RDWR).unwrap();
        for query in [&long_query[..2], &long_query[..long_query.len() - 1], &[0xfc, 0xff, 1, b'a']] {
            assert_eq!(client.write(malformed, 0, query), Err(EINVAL));
        }
        client.clunk(malformed.fid).unwrap();
        let classes = open(&mut client, b"userfind", O_WRONLY).unwrap();
        let property_packet = |window: u32, add: bool, name: &[u8]| {
            let mut packet = Vec::from([crate::ninep::USER_PROPERTY_ATOM_UPDATE, u8::from(add)]);
            packet.extend_from_slice(&window.to_le_bytes());
            packet.extend_from_slice(name);
            packet
        };
        let property_query = b"\x84\xffprop";
        assert_eq!(lookup(&mut client, property_query), (20, replacement));
        assert_eq!(client.write(classes, 0, &property_packet(second, true, b"PROP")), Err(EPERM));
        let add = property_packet(replacement, true, b"Prop");
        assert_eq!(client.write(classes, 0, &add), Ok(add.len()));
        // Retries on the same window hold a single reference.
        assert_eq!(client.write(classes, 0, &add), Ok(add.len()));
        process.set(10);
        let owner = open(&mut client, b"userfind", O_WRONLY).unwrap();
        let other_add = property_packet(second, true, b"PROP");
        assert_eq!(client.write(owner, 0, &other_add), Ok(other_add.len()));
        assert_eq!(lookup(&mut client, property_query), (0, 0));
        let find_atom = |client: &mut Client<'_, _>| {
            let file = open(client, b"usermsg", O_RDWR).unwrap();
            let query = b"\0\0\0\0\0Prop";
            assert_eq!(client.write(file, 0, query), Ok(query.len()));
            let mut id = [0; 4];
            assert_eq!(client.read(file, query.len() as u64, &mut id), Ok(4));
            client.clunk(file.fid).unwrap();
            u32::from_le_bytes(id)
        };
        let remove_first = property_packet(replacement, false, b"prop");
        process.set(20);
        assert_eq!(client.write(classes, 0, &remove_first), Ok(remove_first.len()));
        process.set(10);
        let shared = find_atom(&mut client);
        assert!(shared >= 0xc000);
        let file = open(&mut client, b"usermsg", O_RDWR).unwrap();
        let request = crate::ninep::clipboard_name_request(shared);
        assert_eq!(client.write(file, 0, &request), Ok(request.len()));
        let mut atom_name = [0; 4];
        assert_eq!(client.read(file, request.len() as u64, &mut atom_name), Ok(4));
        assert_eq!(&atom_name, b"Prop");
        client.clunk(file.fid).unwrap();
        process.set(20);
        assert_eq!(client.write(classes, 0, &add), Ok(add.len()));
        process.set(10);
        let remove = property_packet(second, false, b"PROP");
        assert_eq!(client.write(owner, 0, &remove), Ok(remove.len()));
        assert_eq!(lookup(&mut client, property_query), (0, 0));
        process.set(20);
        let remove = property_packet(replacement, false, b"prop");
        assert_eq!(client.write(classes, 0, &remove), Ok(remove.len()));
        assert_eq!(lookup(&mut client, property_query), (20, replacement));
        assert_eq!(client.write(classes, 0, &add), Ok(add.len()));
        client.clunk(owner.fid).unwrap();
        let mut idle = [0; crate::ninep::USER_CLASS_RECORD_BYTES];
        idle[..5].copy_from_slice(b"\x04idle");
        assert_eq!(client.write(classes, 0, &idle), Ok(idle.len()));
        assert_eq!(client.write(classes, 0, &[33; crate::ninep::USER_CLASS_RECORD_BYTES]), Err(EINVAL));
        assert_eq!(lookup(&mut client, b"\x84\x06idlesample"), (0, 0));
        assert_eq!(lookup(&mut client, b"\x85\x06panelsample"), (20, replacement));

        let mut invalid = named(replacement, b"rename");
        invalid[14] = 0;
        assert_eq!(client.write(other, 0, &invalid), Err(EINVAL));
        assert_eq!(lookup(&mut client, b"\xff\x06sample"), (20, replacement));
        let packet = named(replacement, b"rename");
        assert_eq!(client.write(other, 0, &packet), Ok(packet.len()));
        assert_eq!(lookup(&mut client, b"\x05\x06panelsample"), (10, second));
        assert_eq!(lookup(&mut client, b"\xff\x06rename"), (20, replacement));
        assert_eq!(snapshot(&mut client), [[20, replacement, 0, 0], [10, second, 0, 0]]);
        assert_eq!(client.write(other, 0, &order), Ok(order.len()));
        assert_eq!(lookup(&mut client, b"\xff\x06rename"), (0, 0));
        assert_eq!(lookup(&mut client, b"\xff\xff"), (20, replacement));

        use crate::ninep::{USER_WINDOW_CANDIDATE_BYTES, USER_WINDOW_FIND_CANDIDATES, USER_WINDOW_NAME_WILDCARD};
        let mut live = [0; 4 + USER_TOP_LEVEL_TEXT_RECORD_BYTES];
        live[..4 + USER_TOP_LEVEL_NAMED_RECORD_BYTES].copy_from_slice(&named(replacement, b"store"));
        live[..4].copy_from_slice(&(USER_TOP_LEVEL_NAMED | USER_TOP_LEVEL_TEXT | 1).to_le_bytes());
        live[13] |= USER_TOP_LEVEL_CUSTOM_TEXT;
        live[4 + USER_TOP_LEVEL_NAMED_RECORD_BYTES..][..5].copy_from_slice(b"STORE");
        assert_eq!(client.write(other, 0, &live), Ok(live.len()));
        assert_eq!(lookup(&mut client, b"\x05\x05panelstore"), (0, 0));
        assert_eq!(lookup(&mut client, b"\x05\xffpanel"), (20, replacement));
        let find = open(&mut client, b"userfind", O_RDWR).unwrap();
        let query = [USER_WINDOW_FIND_CANDIDATES, 5, b'p', b'a', b'n', b'e', b'l'];
        assert_eq!(client.write(find, 0, &query), Ok(query.len()));
        let offset = query.len() as u64;
        let mut record = [0; USER_WINDOW_CANDIDATE_BYTES];
        assert_eq!(client.read(find, offset, &mut record), Ok(record.len()));
        assert_eq!(u32::from_le_bytes(record[4..8].try_into().unwrap()), replacement);
        assert_eq!(record[8], USER_WINDOW_NAME_WILDCARD);

        let receiver = open(&mut client, b"usersend", O_RDONLY).unwrap();
        let reply = open(&mut client, b"usersend", O_WRONLY).unwrap();
        process.set(10);
        let sender = open(&mut client, b"usersend", O_RDWR).unwrap();
        let request = SessionMessage { process: 20, window: replacement, id: USER_GET_WINDOW_TEXT, wparam: 5, lparam: 0 };
        assert_eq!(client.write(sender, 0, &SessionMessage { lparam: 1, ..request }.to_bytes()), Err(EINVAL));
        assert_eq!(client.write(sender, 0, &SessionMessage { process: 10, ..request }.to_bytes()), Err(ENOENT));
        assert_eq!(client.write(sender, 0, &request.to_bytes()), Ok(USER_MESSAGE_BYTES));
        process.set(20);
        let mut incoming = [0; USER_CALL_BYTES];
        assert_eq!(client.read(receiver, 0, &mut incoming), Ok(incoming.len()));
        assert_eq!(&incoming[4..], &request.to_bytes());
        let mut response = [0; USER_REPLY_BYTES + 5];
        response[..4].copy_from_slice(&incoming[..4]);
        response[USER_REPLY_BYTES..].copy_from_slice(b"live\0");
        assert_eq!(client.write(reply, 0, &response), Ok(response.len()));
        assert_eq!(client.write(reply, 0, &response[..USER_REPLY_BYTES]), Ok(USER_REPLY_BYTES));
        let mut text = [0; USER_RESULT_BYTES + 5];
        assert_eq!(client.read(sender, USER_MESSAGE_BYTES as u64, &mut text), Ok(text.len()));
        assert_eq!(&text[USER_RESULT_BYTES..], b"live\0");

        assert_eq!(client.write(other, 0, &order), Ok(order.len()));
        assert_eq!(client.read(find, offset, &mut record), Ok(record.len()));
        assert_eq!(record, [0; USER_WINDOW_CANDIDATE_BYTES]);
        assert_eq!(client.read(find, offset + record.len() as u64, &mut record), Ok(record.len()));
        assert_eq!(u32::from_le_bytes(record[4..8].try_into().unwrap()), second);
        assert_eq!(&record[8..15], b"\x06sample");
        process.set(10);
        assert_eq!(lookup(&mut client, property_query), (0, 0));
        let atom = find_atom(&mut client);
        assert!(atom >= 0xc000);
        reset.set(Some(20));
        assert_eq!(lookup(&mut client, property_query), (10, second));
        assert_eq!(find_atom(&mut client), 0);
        let owner = open(&mut client, b"userfind", O_WRONLY).unwrap();
        assert_eq!(client.write(owner, 0, &other_add), Ok(other_add.len()));
        let readded = find_atom(&mut client);
        assert!(readded >= 0xc000);
        assert_ne!(readded, atom);
        for (group, ordinary) in [(1, 1), (2, 0), (0, 1)] {
            let placement = encode(&[(second, group)]);
            assert_eq!(client.write(own, 0, &placement), Ok(placement.len()));
            assert_eq!(counts(&mut client), (0, ordinary));
        }
        let release = open(&mut client, b"userwindow", O_WRONLY).unwrap();
        assert_eq!(client.write(release, 0, &second.to_le_bytes()), Ok(4));
        assert_eq!(counts(&mut client), (0, 0));
        assert_eq!(find_atom(&mut client), 0);
        assert_eq!(client.write(owner, 0, &other_add), Err(EPERM));
    }

    #[test]
    fn registered_messages_share_names_and_keep_replies_on_the_open_fid() {
        const MSIZE: usize = 512;
        let mut names = [0; 1024];
        let visible = Cell::new((0, 0));
        let enabled = Cell::new(false);
        let export = GraphicsExport::new(Probe {
            visible: &visible,
            enabled: &enabled,
            graphics: true,
            staging: [0; HGC_FRAME_BYTES],
        }, || Ok(0)).with_registered_messages(&mut names);
        let mut server = Session::new(export, MSIZE as u32);
        let mut buffer = [0; MSIZE];
        let mut client = Client::new(&mut buffer, |output: &mut [u8], length| {
            let mut input = [0; MSIZE];
            input[..length].copy_from_slice(&output[..length]);
            server.handle(&input[..length], output).map_err(|_| EINVAL)
        });
        client.negotiate().unwrap();
        let (root, _) = client.attach(0, b"root", b"").unwrap();
        let mut walk = || {
            let Walk::Complete { fid, .. } = client.walk(root, &[b"usermsg"]).unwrap() else {
                panic!("missing message registration device");
            };
            fid
        };
        let a = walk();
        let b = walk();
        let lookup = walk();
        let missing = walk();
        assert_eq!(client.open(a, O_RDONLY), Err(EACCES));
        let first = client.open(a, O_RDWR).unwrap();
        let second = client.open(b, O_RDWR).unwrap();
        let lookup_file = client.open(lookup, O_RDWR).unwrap();
        let missing_file = client.open(missing, O_RDWR).unwrap();
        let mut reply = [0; 4];
        assert_eq!(client.read(first, 0, &mut reply), Err(EINVAL));
        assert_eq!(client.write(first, 0, b"bad\0name"), Err(EINVAL));
        assert_eq!(client.write(first, 0, b"Name/\xe4"), Ok(6));
        assert_eq!(client.write(missing_file, 0, &crate::ninep::clipboard_name_request(0xc001)), Ok(5));
        assert_eq!(client.write(second, 0, b"other"), Ok(5));
        assert_eq!(client.write(lookup_file, 0, &[0, 1]), Err(EINVAL));
        let command = crate::ninep::clipboard_name_request(0xc000);
        assert_eq!(client.write(lookup_file, 0, &command), Ok(command.len()));
        assert_eq!(client.write(first, 0, b"again"), Err(EINVAL));
        assert_eq!(client.read(second, 5, &mut reply), Ok(4));
        assert_eq!(u32::from_le_bytes(reply), 0xc001);
        assert_eq!(client.read(missing_file, 5, &mut reply), Ok(0));
        assert_eq!(client.read(first, 6, &mut reply[..1]), Ok(1));
        assert_eq!(client.read(first, 7, &mut reply[1..]), Ok(3));
        assert_eq!(u32::from_le_bytes(reply), 0xc000);
        assert_eq!(client.read(first, 10, &mut reply), Ok(0));
        let mut name = [0; 8];
        assert_eq!(client.read(lookup_file, 5, &mut name[..2]), Ok(2));
        assert_eq!(client.read(lookup_file, 7, &mut name[2..]), Ok(4));
        assert_eq!(&name[..6], b"Name/\xe4");
        assert_eq!(client.read(lookup_file, 11, &mut name), Ok(0));
        client.clunk(a).unwrap();

        let Walk::Complete { fid, .. } = client.walk(root, &[b"usermsg"]).unwrap() else {
            panic!("missing message registration device");
        };
        let again = client.open(fid, O_RDWR).unwrap();
        assert_eq!(client.read(again, 6, &mut reply), Err(EINVAL));
        assert_eq!(client.write(again, 0, b"NAME/\xc4"), Ok(6));
        assert_eq!(client.read(again, 6, &mut reply), Ok(4));
        assert_eq!(u32::from_le_bytes(reply), 0xc000);
    }

    #[test]
    fn clipboard_uses_the_open_fids_authenticated_process() {
        const MSIZE: usize = 512;
        let mut state = [0; 8];
        let mut staging = [0; 8];
        let visible = Cell::new((0, 0));
        let enabled = Cell::new(false);
        let mut server = Session::new(GraphicsExport::new(Probe {
            visible: &visible,
            enabled: &enabled,
            graphics: true,
            staging: [0; HGC_FRAME_BYTES],
        }, || Ok(0)).with_clipboard(&mut state, &mut staging), MSIZE as u32);
        let process = Cell::new(0);
        let mut frame = [0; MSIZE];
        let mut client = Client::new(&mut frame, |buffer: &mut [u8], size| {
            let mut input = [0; MSIZE];
            input[..size].copy_from_slice(&buffer[..size]);
            server.handle_for_process(&input[..size], buffer, process.get()).map_err(|_| EINVAL)
        });
        client.negotiate().unwrap();
        let (root, _) = client.attach(0, b"root", b"").unwrap();
        let Walk::Complete { fid, .. } = client.walk(root, &[b"userclipboard"]).unwrap() else {
            panic!("missing clipboard");
        };
        assert_eq!(client.open(fid, O_RDWR), Err(EPERM));
        process.set(77);
        let clipboard = client.open(fid, O_RDWR).unwrap();
        let Walk::Complete { fid, .. } = client.walk(root, &[b"userwindow"]).unwrap() else {
            panic!("missing window registry");
        };
        let reserved = client.open(fid, O_RDONLY).unwrap();
        let mut id = [0; 4];
        assert_eq!(client.read(reserved, 0, &mut id), Ok(4));
        client.clunk(fid).unwrap();
        process.set(88);
        assert_eq!(client.write(clipboard, 0, &[1, 66, 0, 0, 0, 42, 0, 0, 0]), Err(EINVAL));
        assert_eq!(client.write(clipboard, 0, &[1, 42, 0, 0, 0]), Err(ENOENT));
        let [a, b, c, d] = id;
        assert_eq!(client.write(clipboard, 0, &[1, a, b, c, d]), Ok(5));
        assert_eq!(client.write(clipboard, 5, &[2]), Ok(1));

        let Walk::Complete { fid, .. } = client.walk(root, &[b"userclipinfo"]).unwrap() else {
            panic!("missing clipboard metadata");
        };
        let info = client.open(fid, O_RDONLY).unwrap();
        let mut record = [0; 12];
        assert_eq!(client.read(info, 0, &mut record), Ok(12));
        assert_eq!(record, [77, 0, 0, 0, a, b, c, d, 0, 0, 0, 0]);

        let Walk::Complete { fid, .. } = client.walk(root, &[b"userwindow"]).unwrap() else {
            panic!("missing window registry");
        };
        let writer = client.open(fid, O_WRONLY).unwrap();
        assert_eq!(client.write(writer, 0, &id), Err(EPERM));
        client.clunk(fid).unwrap();
        process.set(77);
        let Walk::Complete { fid, .. } = client.walk(root, &[b"userwindow"]).unwrap() else {
            panic!("missing window registry");
        };
        let writer = client.open(fid, O_WRONLY).unwrap();
        assert_eq!(client.write(writer, 0, &id), Ok(4));
        assert_eq!(client.write(clipboard, 6, &[2]), Ok(1));
        assert_eq!(client.read(info, 0, &mut record), Ok(12));
        assert_eq!(record, [0; 12]);
    }

    #[test]
    fn sysmem_wire_presents_only_on_command_and_clunk_releases_scanout() {
        use crate::sysmem;
        const MSIZE: usize = 512;
        let visible = Cell::new((0, 0));
        let enabled = Cell::new(true);
        let invalid_count = Cell::new(false);
        let export = GraphicsExport::new(Probe {
            visible: &visible,
            enabled: &enabled,
            graphics: true,
            staging: [0; HGC_FRAME_BYTES],
        }, || Ok(0)).with_sysmem(crate::SharedRam::allocate);
        let mut server = Session::new(export, MSIZE as u32);
        let mut storage = [0; MSIZE];
        let mut client = Client::new(&mut storage, |buffer: &mut [u8], input_len| {
            let mut input = [0; MSIZE];
            input[..input_len].copy_from_slice(&buffer[..input_len]);
            if invalid_count.replace(false) {
                assert_eq!(input[4], super::super::wire::TWRITE);
                input[19..23].copy_from_slice(&u32::MAX.to_le_bytes());
            }
            server
                .handle_for_process(&input[..input_len], buffer, 10)
                .map_err(|_| EINVAL)
        });
        client.negotiate().unwrap();
        assert_eq!(client.attach(1, b"root", b""), Err(EPERM));
        let (root, _) = client.attach(0, b"root", b"").unwrap();
        let Walk::Complete { fid: null, .. } = client.walk(root, &[b"null"]).unwrap() else {
            panic!("missing null device")
        };
        let null_open = client.open(null, crate::O_RDWR | crate::O_APPEND).unwrap();
        assert_eq!(client.write(null_open, 100, b"discard"), Ok(7));
        assert_eq!(client.read(null_open, 100, &mut [0]), Ok(0));
        client.clunk(null).unwrap();
        let Walk::Complete { fid: control, .. } = client.walk(root, &[b"hgcctl"]).unwrap() else {
            panic!("missing display control")
        };
        assert_eq!(client.open(control, O_RDONLY), Err(EACCES));
        let control_open = client.open(control, O_WRONLY).unwrap();
        assert_eq!(client.write(control_open, 0, &[0, 1]), Err(EINVAL));
        assert!(enabled.get());
        assert_eq!(client.write(control_open, 0, &[0]), Ok(1));
        assert!(!enabled.get());
        assert_eq!(client.write(control_open, 1, &[1]), Ok(1));
        assert!(enabled.get());
        let Walk::Complete { fid, .. } = client.walk(root, &[b"sysmem-hgc"]).unwrap() else {
            panic!("missing Sysmem scanout");
        };
        assert_eq!(client.open(fid, O_RDONLY), Err(EACCES));
        assert_eq!(client.write(control_open, 2, &[HgcControl::Text as u8]), Ok(1));
        assert_eq!(client.open(fid, O_RDWR), Err(EBUSY));
        assert_eq!(client.write(control_open, 3, &[HgcControl::Graphics as u8]), Ok(1));
        let scanout = client.open(fid, O_RDWR).unwrap();
        assert_eq!(client.write(control_open, 4, &[HgcControl::Text as u8]), Err(EBUSY));
        assert_eq!(client.write(control_open, 4, &[HgcControl::Graphics as u8]), Err(EBUSY));

        let mut request = [0; sysmem::CREATE_BYTES];
        request[0] = sysmem::CREATE;
        sysmem::encode(&mut request[1..], &[sysmem::HGC_SCANOUT, 720, 720, 348, 348, 1, 1, sysmem::MONO1, 1]);
        invalid_count.set(true);
        assert_eq!(client.write(scanout, 0, &request), Err(EINVAL));
        assert_eq!(client.write(scanout, 0, &request), Ok(request.len()));
        let mut info = [0; sysmem::INFO_BYTES];
        assert_eq!(client.read(scanout, request.len() as u64, &mut info), Ok(info.len()));
        let [id, _, _, _, _, _, _, _, _] = sysmem::words(&info).unwrap();
        let name = std::format!("{id}");
        let Walk::Complete { fid: pixels, .. } = client.walk(root, &[b"sysmem-buffers", name.as_bytes()]).unwrap() else {
            panic!("missing Sysmem buffer");
        };
        let buffer = client.open(pixels, O_RDWR).unwrap();
        assert_eq!(client.write(buffer, 0, &[0x81]), Ok(1));
        assert_eq!(client.write(buffer, HGC_FRAME_BYTES as u64 - 1, &[0x25]), Ok(1));
        assert_eq!(visible.get(), (0, 0));
        let offset = (request.len() + info.len()) as u64;
        assert_eq!(client.write(scanout, offset, &[sysmem::PRESENT, 0, 0, 0, 0]), Ok(5));
        assert_eq!(visible.get(), (0x81, 0x25));
        assert_eq!(client.write(buffer, 0, &[0x42]), Ok(1));
        client.negotiate().unwrap();
        assert_eq!(visible.get(), (0x81, 0x25));
        let (root, _) = client.attach(0, b"root", b"").unwrap();
        let Walk::Complete { fid, .. } = client.walk(root, &[b"sysmem-hgc"]).unwrap() else {
            panic!("missing Sysmem scanout");
        };
        client.open(fid, O_RDWR).unwrap();
    }
}

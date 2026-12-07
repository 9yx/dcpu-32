//! Presentation Manager queue records carried by the graphics 9P export.

pub mod pointer;

pub const PATH: &[u8] = b"/dev/pmqueue";
pub const SEND_PATH: &[u8] = b"/dev/pmsend";
pub const CLIPBOARD_PATH: &[u8] = b"/dev/pmclipboard";
pub const PEEK: u32 = 0;
pub const GET: u32 = 1;
/// Opt in to the hardware-key tag on the returned message ID.
pub const PEEK_WITH_SOURCE: u32 = 1 << 31;
pub const GET_WITH_SOURCE: u32 = PEEK_WITH_SOURCE | GET;
pub const HARDWARE_KEY: u32 = 1 << 31;
pub const WAIT: u32 = 2;
pub const DESTROY: u32 = 3;
pub const CREATE_WINDOW: u32 = 4;
pub const DESTROY_WINDOW: u32 = 5;
pub const SENT_ONLY: u32 = 6;
pub const REPLY_SENT: u32 = 7;
pub const START_TIMER: u32 = 8;
pub const STOP_TIMER: u32 = 9;
pub const TIMER_WAIT: u32 = 10;
pub const POSITION_WINDOW: u32 = 11;
pub const QUERY_VISIBLE: u32 = 12;
pub const INVALIDATE_WINDOW: u32 = 13;
pub const VALIDATE_WINDOW: u32 = 14;
pub const QUERY_DAMAGE: u32 = 15;
pub const TAKE_DAMAGE: u32 = 16;
pub const IS_WINDOW: u32 = 17;
pub const IS_CHILD: u32 = 18;
pub const MAP_OFFSET: u32 = 19;
pub const WINDOW_FROM_POINT: u32 = 20;
pub const LOCK_WINDOW: u32 = 21;
pub const QUERY_LOCK_COUNT: u32 = 22;
pub const CANCEL_DESTROY_WINDOW: u32 = 23;
pub const QUERY_WINDOW: u32 = 24;
pub const WINDOW_FROM_ID: u32 = 25;
pub const BEGIN_WINDOW_ENUM: u32 = 26;
pub const NEXT_WINDOW_ENUM: u32 = 27;
pub const END_WINDOW_ENUM: u32 = 28;
pub const WINDOWS_FROM_IDS: u32 = 29;
pub const QUERY_WINDOW_DATA: u32 = 30;
pub const SET_WINDOW_DATA: u32 = 31;
pub const SET_WINDOW_BITS: u32 = 32;
pub const QUERY_CLASS_NAME: u32 = 33;
pub const QUERY_WINDOW_PROCESS: u32 = 34;
pub const CREATE_NAMED_WINDOW: u32 = 35;
pub const SET_WINDOW_OWNER: u32 = 36;
pub const QUERY_ENABLED: u32 = 37;
pub const ENABLE_WINDOW: u32 = 38;
pub const ENABLE_WINDOW_UPDATE: u32 = 39;
pub const QUERY_FOCUS: u32 = 40;
pub const BEGIN_FOCUS: u32 = 41;
pub const COMMIT_FOCUS: u32 = 42;
pub const END_FOCUS: u32 = 43;
pub const SET_POINTER_POS: u32 = 44;
pub const QUERY_POINTER_POS: u32 = 45;
pub const QUERY_QUEUE_STATUS: u32 = 46;
pub const ATOM_REQUEST: u32 = 47;
pub const QUERY_CLIPBOARD_OWNER: u32 = 48;
pub const SET_CLIPBOARD_OWNER: u32 = 49;
pub const QUERY_CLIPBOARD_VIEWER: u32 = 50;
pub const SET_CLIPBOARD_VIEWER: u32 = 51;
pub const QUERY_SYS_VALUE: u32 = 52;
pub const SET_SYS_VALUE: u32 = 53;
pub const SV_INSERTMODE: i16 = 59;
pub const DESKTOP_ALARM: u32 = 54;
pub const QUERY_SYS_COLOR: u32 = 55;
pub const SET_SYS_COLORS: u32 = 56;
pub const SYS_COLORS_SNAPSHOT: u32 = 57;
pub const QUERY_SYS_MODAL: u32 = 58;
pub const SET_SYS_MODAL: u32 = 59;
pub const SET_CAPTURE: u32 = 60;
pub const QUERY_CAPTURE: u32 = 61;
pub const GET_PHYS_KEY_STATE: u32 = 62;
pub const GET_KEY_STATE: u32 = 63;
pub const QUERY_KEY_STATE_TABLE: u32 = 64;
pub const SET_KEY_STATE_TABLE: u32 = 65;
pub const REGISTER_WINDOW_DESTROY: u32 = 66;
pub const SEND_WINDOW_DESTROYING: u32 = 67;
pub const BROADCAST: u32 = 68;
pub const QUERY_WINDOW_TEXT_LENGTH: u32 = 69;
pub const SET_WINDOW_TEXT: u32 = 70;
pub const TEXT_REQUEST_BYTES: usize = 16;
pub const READ_WINDOW_TEXT_CHUNK: u32 = 71;
pub const QUERY_WINDOW_TEXT: u32 = 72;
pub const WRITE_WINDOW_TEXT_CHUNK: u32 = 73;
pub const TAKE_WINDOW_TEXT_CHUNK: u32 = 74;
pub const ENUM_DIALOG_ITEM: u32 = 75;
pub const QUERY_QUEUE_INFO: u32 = 76;
pub const HMQ_CURRENT: u32 = 1;
pub const QUEUE_INFO_BYTES: usize = 20;
pub const POSITION_WINDOW_BATCH: u32 = 77;
pub const BEGIN_POSITION_BATCH: u32 = 78;
pub const POSITION_BATCH_CHUNK: [u8; 8] = select(0, 0, 79);
pub const CANCEL_POSITION_BATCH: [u8; 8] = select(0, 0, 80);
pub use crate::session_windows::{PmFramePlacement, PmResizeCopy};
pub const LEGACY_POSITION_FIELDS_BYTES: usize = 28;
pub const POSITION_FIELDS_BYTES: usize = 36;
pub const RESIZE_POSITION_FIELDS_BYTES: usize = POSITION_FIELDS_BYTES + 24;
pub const RESIZE_POSITION_BATCH: u16 = 0x8000;
pub const POSITION_RECORDS_PER_WRITE: usize = (dcpu32_os_abi::IO_BUFFER_MAX - 24 - 8) / POSITION_FIELDS_BYTES;
pub const POSITION_BATCH_HEADER: [u8; 8] = select(0, 0, POSITION_WINDOW_BATCH);
pub const SET_WINDOW_PARENT: u32 = 81;
pub const PREPARE_WINDOW_DESTROY: u32 = 82;
pub const NOTIFY_WINDOW_DESTROY: u32 = 83;
pub const PREPARE_QUEUE_DESTROY: u32 = 84;
pub const WINDOW_UPDATE_SCOPE: u32 = 85;
pub const WINDOW_UPDATE_TARGET: u32 = 86;
pub const QUERY_UPDATE_REGION: u32 = 87;
pub const BEGIN_VALIDATE_REGION: u32 = 88;
pub const REGION_CHUNK: [u8; 8] = select(0, 0, 89);
pub const BEGIN_INVALIDATE_REGION: u32 = 90;
pub const SYNC_PAINT_READY: u32 = 91;
pub const QUERY_EXCLUDED_DAMAGE: u32 = 92;
pub const LOCK_WINDOW_UPDATE: u32 = 93;
pub const LOCK_VIS_REGIONS: u32 = 94;
pub const WAIT_VIS_REGIONS: u32 = 95;
pub const QUERY_WINDOW_DC: u32 = 96;
pub const WINDOW_FROM_DC: u32 = 97;
pub const CREATE_CURSOR: u32 = 98;
pub const DESTROY_CURSOR: u32 = 99;
pub const SHOW_CURSOR: u32 = 100;
pub const QUERY_CURSOR: u32 = 101;
pub const SUPPRESS_PAINT_CURSOR: u32 = 102;
pub const CALC_FRAME_RECT: u32 = 103;
pub const READ_FRAME_RECT: u32 = 104;
pub const REPLY_FRAME_RECT: u32 = 105;
pub const QUERY_ACTIVE_WINDOW: u32 = 106;
pub const BEGIN_ACTIVATION: u32 = 107;
pub const APPLY_FRAME_FOCUS: u32 = 108;
pub const SCROLL_WINDOW: u32 = 109;
pub const SCROLL_PAINT_SCOPE: u32 = 110;
pub const QUERY_PARENT_SIZE: u32 = 111;
pub const RESERVE_ICON_POSITION: u32 = 112;
pub const FRAME_POSITION_BATCH_HEADER: [u8; 8] = select(0, 0, 113);
pub const QUERY_APPLIED_PLACEMENT: u32 = 114;
pub const APPLIED_PLACEMENT_BYTES: usize = 20;
pub const WINDOW_PLACEMENT_BYTES: usize = APPLIED_PLACEMENT_BYTES + 4;
pub const PREVIEW_ICON_POSITION: u32 = 115;
pub const SHOW_POINTER: u32 = 116;
pub const SET_POINTER: u32 = 117;
pub const QUERY_POINTER: u32 = 118;
pub const QUERY_POINTER_SHAPE: u32 = 119;
pub const SUBSTITUTE_WINDOW_TEXT: u32 = 120;
pub const BEGIN_TRACK_RECT: u32 = 121;
pub const UPDATE_TRACK_RECT: u32 = 122;
pub const END_TRACK_RECT: u32 = 123;
pub const SHOW_TRACK_RECT: u32 = 124;
pub const CREATE_HIT_TEST_WINDOW: u32 = 125;
pub const QUERY_QUEUE_CODE_PAGE: u32 = 126;
pub const SET_QUEUE_CODE_PAGE: u32 = 127;
pub const PHYSICAL_INPUT: u32 = 128;
pub const PHYS_INPUT_QUERY: u32 = 0;
pub const PHYS_INPUT_DISABLE: u32 = 1;
pub const PHYS_INPUT_ENABLE: u32 = 2;
pub const BEGIN_SHUTDOWN: u32 = 129;
pub const CANCEL_SHUTDOWN: u32 = 130;
pub const QUERY_HUNG_PROCESS: u32 = 132;
pub const POINT_HIT_CANDIDATE: u32 = 133;
pub const SEND_WINDOW_POSITIONS: u32 = 134;
pub const READ_WINDOW_POSITIONS: u32 = 135;
pub const REPLY_WINDOW_POSITION: u32 = 136;
/// Apply one position using the window’s own queue.
pub const APPLY_WINDOW_POSITION: u32 = 137;
pub const QUERY_FRAME_ACTIVATION_BEHIND: u32 = 138;
pub const PREPARE_WINDOW_POSITION: u32 = 139;
pub const COLLECT_WINDOW_POSITIONS: u32 = 140;
pub const REPLY_WINDOW_POSITION_PAIR: u32 = 141;
pub const PAINT_PLACED_WINDOW: u32 = 142;
pub const REPLY_PREPARED_POSITION: u32 = 143;
pub const BEGIN_SAVED_POSITIONS: u32 = 144;
pub const WRITE_SAVED_POSITIONS: u32 = 145;
pub const TAKE_SAVED_POSITIONS: u32 = 146;
pub const REPLY_SAVED_POSITIONS: u32 = 147;
pub const SYNC_COMMITTED_POSITION: u32 = 148;
pub const INVALIDATE_RECT_PAINT_SCOPE: u32 = 4;
pub const ACTIVATION_NO_RAISE: u16 = 0x0040;
pub const ACTIVATION_REPLACE: u16 = 1;
pub const POINT_HIT_HEADER: usize = 20;
pub const POINT_HIT_LIMIT: usize = crate::session_windows::MAX_WINDOWS + 1;
pub const WM_SHUTDOWN_COMPLETE: u16 = 0x0054;
const WM_QUIT: u16 = 0x002a;
pub const CANCEL_TRACK_RECT_MESSAGE: u16 = 0x7ffe;
pub const TRACK_RECT_HEADER_BYTES: usize = 20;
pub const TRACK_RECT_UPDATE_BYTES: usize = 24;
pub const SCROLL_WINDOW_BYTES: usize = 56;
pub const SW_SCROLLCHILDREN: u32 = 1;
pub const SW_INVALIDATERGN: u32 = 2;
pub const FRAME_FOCUS_ACTIVATE: u32 = 1;
pub const FRAME_FOCUS_RAISE: u32 = 2;
/// Build 4.99 skips default focus processing for these two flag bits.
pub const FRAME_FOCUS_SKIP_DEFAULT: u16 = 0x0600;
pub const FRAME_RECT_BYTES: usize = 16;
pub const FRAME_RECT_REQUEST_BYTES: usize = 16 + FRAME_RECT_BYTES;
pub const FRAME_RECT_REPLY_BYTES: usize = 12 + FRAME_RECT_BYTES;
pub const WINDOW_POS_BYTES: usize = 9 * 4;
pub const WINDOW_POS_PAIR_BYTES: usize = 2 * WINDOW_POS_BYTES;
pub const PREPARED_POSITION_BYTES: usize = WINDOW_POS_PAIR_BYTES + 20 + 24;
pub const SAVED_POSITION_CHUNK_BYTES: usize = TEXT_CHUNK_BYTES / WINDOW_POS_BYTES * WINDOW_POS_BYTES;
pub const WINDOW_POS_REQUEST_BYTES: usize = 20 + WINDOW_POS_PAIR_BYTES;
pub const WINDOW_POS_REPLY_BYTES: usize = 12 + WINDOW_POS_BYTES;
pub const WINDOW_POS_PAIR_REPLY_BYTES: usize = 12 + WINDOW_POS_PAIR_BYTES;
pub const OWNED_POSITION_BATCH_VERSION: u16 = 2;
pub const PROCESS_POSITION_BATCH_VERSION: u16 = 3;
pub const SESSION_POSITION_BATCH_VERSION: u16 = 4;
pub const CREATE_CURSOR_BYTES: usize = 48;
pub const CURSOR_INFO_BYTES: usize = 40;
pub const ENTIRE_WINDOW_DAMAGE: u32 = 1 << 31;
pub const WHOLE_UPDATE_REGION: u16 = u16::MAX;
pub const WHOLE_QUEUE_SCOPE: u32 = 1;
pub const WINDOW_SCOPE_BYTES: usize = 4 + 4 * crate::session_windows::USER_SESSION_WINDOW_LIMIT;
pub const PAINT_RECTANGLE_BYTES: usize = 8;
pub const PAINT_LOCKED: u32 = u32::MAX;
pub const PAINT_DAMAGE_BYTES: usize = 4 + PAINT_RECTANGLE_BYTES * dcpu32_gdi::Region::RECTANGLE_LIMIT;
const _: () = assert!(PAINT_DAMAGE_BYTES <= dcpu32_os_abi::IO_BUFFER_MAX - 24);
pub const UPDATE_REGION_HEADER: usize = 8;
pub const UPDATE_REGION_RECTANGLE: usize = 16;
pub const UPDATE_REGION_PAGE: usize = dcpu32_os_abi::IO_BUFFER_MAX - 24;
pub const PM_NOTIFY_WINDOW_DESTROY: u32 = 0x0001_0004;
pub const PM_CALC_FRAME_RECT: u32 = 0x0001_0005;
pub const PM_WINDOW_POSITIONS: u32 = 0x0001_0006;
pub const SEND_QUEUE_PROC: u32 = 0x0002_0000;
pub const SEND_DEFAULT_QUEUE_PROC: u32 = 0x0003_0000;
pub const TEXT_CHUNK_BYTES: usize = 2048;
pub const NULL_WINDOW_TEXT: u32 = u32::MAX;
pub const WINDOW_TEXT_TRANSFER_FAILED: u32 = u32::MAX;
// Only the graphics service can send an internal notification with this identifier.
pub const PM_QUERY_TEXT_LENGTH: u32 = 0x0001_0001;
pub const PM_SET_WINDOW_TEXT: u32 = 0x0001_0002;
pub const PM_QUERY_WINDOW_TEXT: u32 = 0x0001_0003;
pub const BMSG_SEND: u32 = 1;
pub const BMSG_POSTQUEUE: u32 = 2;
pub const BMSG_DESCENDANTS: u32 = 4;
pub const BMSG_FRAMEONLY: u32 = 8;
pub const BROADCAST_BYTES: usize = 28;
pub const KEY_STATE_BYTES: usize = 256;
pub const WM_SYSCOLORCHANGE: u16 = 0x002b;
pub const WM_MOUSEMOVE: u16 = 0x0070;
pub const CS_HITTEST: u32 = 0x0008;
pub const WM_HITTEST: u32 = 0x000c;
pub const HT_TRANSPARENT: i32 = -1;
pub const HT_ERROR: i32 = -3;
pub const WM_CHAR: u16 = 0x007a;
pub const WM_OTHERWINDOWDESTROYED: u16 = 0x0003;
pub const QS_KEY: u32 = 1;
pub const QS_MOUSEBUTTON: u32 = 2;
pub const QS_MOUSEMOVE: u32 = 4;
pub use crate::session_windows::settings::{SystemColorChange, SYSTEM_COLOR_BYTES, SYSTEM_COLOR_COUNT};
pub const SET_SYS_COLORS_BYTES: usize = 16 + SYSTEM_COLOR_BYTES;
pub const CLIPBOARD_CLOSE_ARM: u8 = 3;
pub const WM_DRAWCLIPBOARD: u16 = 0x0067;
pub const WM_RENDERFMT: u16 = 0x0060;
pub const WM_RENDERALLFMTS: u16 = 0x0061;
pub const WM_DESTROYCLIPBOARD: u16 = 0x0062;
pub const ATOM_CREATE_TABLE: u16 = 0;
pub const ATOM_DESTROY_TABLE: u16 = 1;
pub const ATOM_SYSTEM_TABLE: u16 = 2;
pub const ATOM_ADD_NAME: u16 = 3;
pub const ATOM_FIND_NAME: u16 = 4;
pub const ATOM_ADD_ID: u16 = 5;
pub const ATOM_FIND_ID: u16 = 6;
pub const ATOM_DELETE: u16 = 7;
pub const ATOM_USAGE: u16 = 8;
pub const ATOM_LENGTH: u16 = 9;
pub const ATOM_NAME: u16 = 10;
pub const ATOM_NAME_BYTES: usize = crate::session_windows::atoms::NAME_BYTES + 1;
pub const CLASS_NAME_BYTES: usize = crate::session_windows::PM_CLASS_BYTES;
pub const CHILD_IDS_BYTES: usize = 4 + 8 * crate::session_windows::USER_SESSION_WINDOW_LIMIT;
pub const MESSAGE_BYTES: usize = 28;
pub const SEND_BYTES: usize = 20;
pub const SEND_RESULT_BYTES: usize = 8;
pub const HWND_OBJECT: u32 = 2;

pub fn scroll_window(
    window: u32, delta: [i32; 2], area: Option<[i32; 4]>, clip: Option<[i32; 4]>, flags: u32,
) -> [u8; SCROLL_WINDOW_BYTES] {
    let mut record = [0; SCROLL_WINDOW_BYTES];
    let present = u32::from(area.is_some()) | (u32::from(clip.is_some()) << 1);
    let words = [flags, SCROLL_WINDOW, window, present, delta[0] as u32, delta[1] as u32];
    for (field, word) in record.as_chunks_mut::<4>().0.iter_mut().zip(
        words.into_iter().chain(area.unwrap_or_default().map(|edge| edge as u32))
            .chain(clip.unwrap_or_default().map(|edge| edge as u32)),
    ) {
        *field = word.to_le_bytes();
    }
    record
}
pub const WM_TIMER: u16 = 0x0024;
pub const WM_PAINT: u16 = 0x0023;
const QS_TIMER: u32 = 0x0008;
const QS_PAINT: u32 = 0x0010;
const QS_POSTMSG: u32 = 0x0020;
const QS_SHUTDOWN: u32 = 0x8000_0000;
const QS_SENDMSG: u32 = 0x0400;

pub const fn bind(thread: u32, capacity: u32) -> [u8; 8] {
    let a = thread.to_le_bytes();
    let b = capacity.to_le_bytes();
    [a[0], a[1], a[2], a[3], b[0], b[1], b[2], b[3]]
}

pub const fn select(first: u16, last: u16, operation: u32) -> [u8; 8] {
    bind(first as u32 | ((last as u32) << 16), operation)
}

pub fn window_request(first: u16, last: u16, operation: u32, window: u32) -> [u8; 12] {
    let mut out = [0; 12];
    out[..8].copy_from_slice(&select(first, last, operation));
    out[8..].copy_from_slice(&window.to_le_bytes());
    out
}

pub fn window_request_with_value(first: u16, last: u16, operation: u32, window: u32, value: u32) -> [u8; 16] {
    let mut out = [0; 16];
    out[..12].copy_from_slice(&window_request(first, last, operation, window));
    out[12..].copy_from_slice(&value.to_le_bytes());
    out
}

pub fn reserve_icon_position(window: u32, preferred: Option<[i32; 2]>) -> [u8; 20] {
    let mut record = [0; 20];
    record[..12].copy_from_slice(&window_request(u16::from(preferred.is_some()), 0, RESERVE_ICON_POSITION, window));
    let [x, y] = preferred.unwrap_or_default();
    record[12..16].copy_from_slice(&x.to_le_bytes());
    record[16..].copy_from_slice(&y.to_le_bytes());
    record
}

pub fn window_text_request(operation: u32, window: u32, source: u32, length: u32) -> [u8; TEXT_REQUEST_BYTES] {
    let mut request = [0; TEXT_REQUEST_BYTES];
    request[..12].copy_from_slice(&window_relation(operation, window, source));
    request[12..].copy_from_slice(&length.to_le_bytes());
    request
}

pub fn window_relation(operation: u32, window: u32, related: u32) -> [u8; 12] {
    window_request(related as u16, (related >> 16) as u16, operation, window)
}

pub fn window_from_point(window: u32, point: [i32; 2], descendants: bool, lock: bool) -> [u8; 20] {
    let mut out = [0; 20];
    let flags = u16::from(descendants) | (u16::from(lock) << 1);
    out[..12].copy_from_slice(&window_request(flags, 0, WINDOW_FROM_POINT, window));
    for (field, value) in out[12..].as_chunks_mut::<4>().0.iter_mut().zip(point) {
        *field = value.to_le_bytes();
    }
    out
}

/// The rejected HWNDs have already returned HT_TRANSPARENT to this query.
pub fn point_hit_candidate<'a>(
    window: u32, point: [i32; 2], lock: bool, rejected: &[u32],
    out: &'a mut [u8; POINT_HIT_HEADER + 4 * POINT_HIT_LIMIT],
) -> &'a [u8] {
    out[..POINT_HIT_HEADER].copy_from_slice(&window_from_point(window, point, true, lock));
    out[4..8].copy_from_slice(&POINT_HIT_CANDIDATE.to_le_bytes());
    for (field, hwnd) in out[POINT_HIT_HEADER..].as_chunks_mut::<4>().0.iter_mut().zip(rejected) {
        *field = hwnd.to_le_bytes();
    }
    &out[..POINT_HIT_HEADER + rejected.len() * 4]
}

pub fn post(queue: u32, id: u16, first: u32, second: u32) -> [u8; 16] {
    let mut out = [0; 16];
    for (field, value) in out.chunks_exact_mut(4).zip([queue, u32::from(id), first, second]) {
        field.copy_from_slice(&value.to_le_bytes());
    }
    out
}

pub fn post_window(window: u32, id: u16, first: u32, second: u32) -> [u8; 20] {
    let mut out = [0; 20];
    out[..16].copy_from_slice(&post(0, id, first, second));
    out[16..].copy_from_slice(&window.to_le_bytes());
    out
}

pub fn broadcast(source: u32, parent: u32, id: u16, first: u32, second: u32, flags: u16) -> [u8; BROADCAST_BYTES] {
    let words = [source, BROADCAST, parent, u32::from(id), first, second, u32::from(flags)];
    let mut record = [0; BROADCAST_BYTES];
    for (field, word) in record.as_chunks_mut::<4>().0.iter_mut().zip(words) {
        field.copy_from_slice(&word.to_le_bytes());
    }
    record
}

pub fn send_message(queue: u32, window: u32, id: u16, first: u32, second: u32) -> [u8; SEND_BYTES] {
    let mut out = post_window(window, id, first, second);
    out[..4].copy_from_slice(&queue.to_le_bytes());
    out
}

pub fn send_queue_message(
    source: u32, target: u32, id: u16, first: u32, second: u32, default: bool,
) -> [u8; SEND_BYTES] {
    let route = if default { SEND_DEFAULT_QUEUE_PROC } else { SEND_QUEUE_PROC };
    let mut record = send_message(source, target, id, first, second);
    record[4..8].copy_from_slice(&(route | u32::from(id)).to_le_bytes());
    record
}

pub fn sent_reply(token: u32, result: u32) -> [u8; 12] {
    let mut out = window_request(0, 0, REPLY_SENT, result);
    out[..4].copy_from_slice(&token.to_le_bytes());
    out
}

pub fn start_timer(window: u32, id: u16, milliseconds: u32) -> [u8; 16] {
    let mut out = [0; 16];
    out[..12].copy_from_slice(&window_request(id, 0, START_TIMER, window));
    out[12..].copy_from_slice(&milliseconds.to_le_bytes());
    out
}

impl PmResizeCopy {
    pub fn fields(self) -> [u8; 24] {
        let [sx, sy] = self.source;
        let [tx, ty] = self.target;
        let [width, height] = self.size;
        [sx, sy, tx, ty, width, height].map(i32::to_le_bytes).as_flattened().try_into().unwrap()
    }

    pub fn decode(bytes: &[u8; 24]) -> Result<Option<Self>, u32> {
        let [sx, sy, tx, ty, width, height] = bytes.as_chunks::<4>().0 else { unreachable!() };
        let [sx, sy, tx, ty, width, height] = [*sx, *sy, *tx, *ty, *width, *height].map(i32::from_le_bytes);
        if width == 0 && height == 0 { return Ok(None); }
        if width <= 0 || height <= 0 { return Err(EINVAL); }
        Ok(Some(Self { source: [sx, sy], target: [tx, ty], size: [width, height] }))
    }
}

pub fn position_fields(
    window: u32, bounds: [i32; 4], visible: bool, redraw: bool, behind: u32, frame: PmFramePlacement,
) -> [u8; POSITION_FIELDS_BYTES] {
    let mut out = [0; POSITION_FIELDS_BYTES];
    let mode = match frame {
        PmFramePlacement::Unchanged => 0,
        PmFramePlacement::Maximize(restore) | PmFramePlacement::Minimize(restore) => {
            for (field, value) in out[28..].chunks_exact_mut(2).zip(restore) {
                field.copy_from_slice(&value.to_le_bytes());
            }
            if matches!(frame, PmFramePlacement::Minimize(_)) { 12 } else { 4 }
        }
        PmFramePlacement::Restore => 8,
    };
    let flags = u32::from(visible) | (u32::from(redraw) << 1) | mode;
    let words = [flags, window, bounds[0] as u32, bounds[1] as u32, bounds[2] as u32, bounds[3] as u32, behind];
    for (field, value) in out.as_chunks_mut::<4>().0.iter_mut().zip(words) {
        *field = value.to_le_bytes();
    }
    out
}

pub fn position_window(window: u32, bounds: [i32; 4], visible: bool, redraw: bool, behind: u32) -> [u8; 32] {
    let fields = position_fields(window, bounds, visible, redraw, behind, PmFramePlacement::Unchanged);
    let mut out = [0; 32];
    out[..4].copy_from_slice(&fields[..4]);
    out[4..8].copy_from_slice(&POSITION_WINDOW.to_le_bytes());
    out[8..].copy_from_slice(&fields[4..28]);
    out
}

pub fn invalidate(window: u32, bounds: Option<[i32; 4]>, children: bool) -> [u8; 28] {
    damage_rectangle(INVALIDATE_WINDOW, window, bounds, children)
}

pub fn validate_rectangle(window: u32, bounds: [i32; 4], children: bool) -> [u8; 28] {
    damage_rectangle(VALIDATE_WINDOW, window, Some(bounds), children)
}

fn damage_rectangle(operation: u32, window: u32, bounds: Option<[i32; 4]>, children: bool) -> [u8; 28] {
    let mut out = [0; 28];
    let flags = u16::from(bounds.is_some()) | (u16::from(children) << 1);
    out[..12].copy_from_slice(&window_request(flags, 0, operation, window));
    for (field, value) in out[12..].as_chunks_mut::<4>().0.iter_mut().zip(bounds.unwrap_or_default()) {
        *field = value.to_le_bytes();
    }
    out
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Message {
    pub window: u32,
    pub id: u32,
    pub first: u32,
    pub second: u32,
    pub time: u32,
    pub x: i32,
    pub y: i32,
}

impl Message {
    pub fn from_bytes(bytes: [u8; MESSAGE_BYTES]) -> Self {
        let fields = bytes.as_chunks::<4>().0;
        let word = |i: usize| u32::from_le_bytes(fields[i]);
        Self { window: word(0), id: word(1), first: word(2), second: word(3),
            time: word(4), x: word(5) as i32, y: word(6) as i32 }
    }

    pub(super) fn write(self, bytes: &mut [u8; MESSAGE_BYTES]) {
        for (field, value) in bytes.as_chunks_mut::<4>().0.iter_mut().zip([
            self.window, self.id, self.first, self.second, self.time, self.x as u32, self.y as u32,
        ]) {
            *field = value.to_le_bytes();
        }
    }
}

use crate::{EAGAIN, EBADF, EBUSY, EINVAL, ENOENT, ENOSPC, EPERM};

const QUEUES: usize = 24;
const MESSAGES: usize = 256;
pub(crate) const TIMERS: usize = 64;
const FIRST_THREAD_TIMER: u16 = 320;
const MIN_TIMER_US: u64 = 55_000;

#[derive(Clone, Copy)]
struct Selection {
    first: u16,
    last: u16,
    op: u32,
    window: u32,
    include_source: bool,
}

impl Selection {
    fn matches(self, id: u16) -> bool {
        match (self.first, self.last) {
            (0, 0) => true,
            (first, last) if first > last => id < last || id > first,
            (first, last) => (first..=last).contains(&id),
        }
    }
}

#[derive(Clone, Copy, Default)]
struct QueueStatusSeen {
    post: u64,
    key: u64,
    button: u64,
    motion: u64,
    paint: u64,
    send: u32,
    time: Option<u64>,
}

#[derive(Clone, Copy)]
struct Queue {
    handle: u32,
    process: u32,
    thread: u32,
    capacity: usize,
    code_page: u32,
    observed: u64,
    observed_time: Option<u64>,
    status_seen: QueueStatusSeen,
    handle_pending: bool,
    reply: Option<Reply>,
    selection: Option<Selection>,
    destroy_scope: u32,
    cursor_paint: Option<u32>,
    cancel_shutdown_always: bool,
    cancel_shutdown_round: bool,
}

#[derive(Clone, Copy)]
struct Shutdown {
    initiator: u32,
    limit: u32,
    waiting: u32,
    desktop_order: [u32; QUEUES],
    stamp: Message,
}

#[derive(Clone, Copy)]
enum Reply {
    Word(u32),
    Pair([u32; 2]),
    Rect([i32; 4]),
    QueueInfo([u32; 5]),
    Placement { fields: [u32; 6], include_order: bool },
    Destroy(u32),
    Window(WindowReply),
    AtomName,
    KeyStateTable,
}

#[derive(Clone, Copy)]
pub(super) enum WindowReply {
    ChildIds { parent: u32, first: u16, last: u16 },
    ClassName(u32),
    DestroyScope(u32),
    UpdateScope(u32),
    SyncPaintScope,
    PaintDamage(u32),
    CursorInfo([u8; CURSOR_INFO_BYTES]),
    FrameRectangle([u8; FRAME_RECT_BYTES]),
    WindowPositions([u8; WINDOW_POS_PAIR_BYTES]),
    DamageRegionPage(usize),
    WindowTextChunk { token: u32, offset: usize, length: usize },
}

impl Reply {
    fn size(self) -> usize {
        match self {
            Self::Word(_) | Self::Destroy(_) => 4,
            Self::Pair(_) => 8,
            Self::QueueInfo(_) => QUEUE_INFO_BYTES,
            Self::Placement { include_order: false, .. } => APPLIED_PLACEMENT_BYTES,
            Self::Placement { include_order: true, .. } => WINDOW_PLACEMENT_BYTES,
            Self::Rect(_) => 16,
            Self::Window(WindowReply::ChildIds { .. }) => CHILD_IDS_BYTES,
            Self::Window(WindowReply::ClassName(_)) => CLASS_NAME_BYTES,
            Self::Window(WindowReply::DestroyScope(_) | WindowReply::UpdateScope(_) | WindowReply::SyncPaintScope) => WINDOW_SCOPE_BYTES,
            Self::Window(WindowReply::PaintDamage(_)) => 4,
            Self::Window(WindowReply::CursorInfo(_)) => CURSOR_INFO_BYTES,
            Self::Window(WindowReply::FrameRectangle(_)) => FRAME_RECT_BYTES,
            Self::Window(WindowReply::WindowPositions(_)) => WINDOW_POS_PAIR_BYTES,
            Self::Window(WindowReply::DamageRegionPage(_)) => UPDATE_REGION_HEADER,
            Self::Window(WindowReply::WindowTextChunk { length, .. }) => length,
            Self::AtomName => ATOM_NAME_BYTES,
            Self::KeyStateTable => KEY_STATE_BYTES,
        }
    }

    fn write(self, output: &mut [u8], atom_name: &[u8; ATOM_NAME_BYTES], key_states: &[u8; KEY_STATE_BYTES]) -> Result<usize, u32> {
        let output = output.get_mut(..self.size()).ok_or(EINVAL)?;
        let words = match &self {
            Self::Word(word) => {
                output.copy_from_slice(&word.to_le_bytes());
                return Ok(output.len());
            }
            Self::Pair([first, second]) => {
                output[..4].copy_from_slice(&first.to_le_bytes());
                output[4..].copy_from_slice(&second.to_le_bytes());
                return Ok(output.len());
            }
            Self::AtomName => {
                output.copy_from_slice(atom_name);
                return Ok(output.len());
            }
            Self::KeyStateTable => {
                output.copy_from_slice(key_states);
                return Ok(output.len());
            }
            Self::QueueInfo(info) => {
                for (field, value) in output.as_chunks_mut::<4>().0.iter_mut().zip(info) {
                    *field = value.to_le_bytes();
                }
                return Ok(output.len());
            }
            Self::Placement { fields, .. } => {
                for (output, value) in output.as_chunks_mut::<4>().0.iter_mut().zip(fields) {
                    *output = value.to_le_bytes();
                }
                return Ok(output.len());
            }
            Self::Rect(rect) => &rect[..],
            Self::Destroy(_) | Self::Window(_) => return Err(EAGAIN),
        };
        for (field, value) in output.as_chunks_mut::<4>().0.iter_mut().zip(words) {
            *field = value.to_le_bytes();
        }
        Ok(output.len())
    }
}

#[derive(Clone, Copy)]
struct Queued {
    handle: u32,
    source: u32,
    sequence: u64,
    message: Message,
}

impl Queued {
    fn update_logical_key(self, states: &mut [u8; KEY_STATE_BYTES]) {
        let (key, down, repeated) = match self.source {
            QS_KEY if self.message.first & 2 != 0 => (
                (self.message.second >> 16) as u8, self.message.first & 0x40 == 0, self.message.first & 0x80 != 0,
            ),
            QS_MOUSEBUTTON if (0x71..=0x79).contains(&self.message.id) => {
                let button = self.message.id - 0x71;
                ((button / 3 + 1) as u8, button % 3 != 1, false)
            }
            _ => return,
        };
        let state = &mut states[usize::from(key)];
        if down && !repeated && *state & 0x80 == 0 { *state ^= 1; }
        *state = (*state & 0x7f) | u8::from(down) << 7;
    }
}


#[derive(Clone, Copy)]
struct Timer {
    queue: u32,
    window: u32,
    id: u16,
    period: u64,
    due: u64,
}

impl Timer {
    fn next_after(self, time: u64) -> u64 {
        if time < self.due {
            return self.due;
        }
        time.saturating_add(self.period - (time - self.due) % self.period)
    }
}

pub(super) struct RecordUpload<const BYTES: usize> {
    storage: crate::SharedRam,
    received: usize,
}

impl<const BYTES: usize> RecordUpload<BYTES> {
    pub fn records(&self) -> impl Iterator<Item = [u8; BYTES]> + Clone + '_ {
        (0..self.received / BYTES).map(|index| {
            let mut record = [0; BYTES];
            self.storage.read(index * BYTES, &mut record);
            record
        })
    }

    fn append(&mut self, bytes: &[u8]) -> Result<bool, u32> {
        if bytes.is_empty() || bytes.len() % BYTES != 0
            || bytes.len() > self.storage.len() - self.received
        {
            return Err(EINVAL);
        }
        self.storage.write(self.received, bytes);
        self.received += bytes.len();
        Ok(self.received == self.storage.len())
    }
}

impl<const BYTES: usize> Drop for RecordUpload<BYTES> {
    fn drop(&mut self) {
        let _ = self.storage.release();
    }
}

pub(super) struct RegionUpload {
    pub window: u32,
    pub children: bool,
    pub invalidate: bool,
    pub rectangles: RecordUpload<UPDATE_REGION_RECTANGLE>,
}

pub(super) struct PositionUpload {
    pub version: u16,
    pub parent: u32,
    pub records: RecordUpload<RESIZE_POSITION_FIELDS_BYTES>,
}

impl PositionUpload {
    pub fn scope(&self) -> u16 {
        self.version & !RESIZE_POSITION_BATCH
    }

    fn append(&mut self, bytes: &[u8]) -> Result<bool, u32> {
        if self.version & RESIZE_POSITION_BATCH != 0 { return self.records.append(bytes); }
        let length = if self.version == 0 { LEGACY_POSITION_FIELDS_BYTES } else { POSITION_FIELDS_BYTES };
        if bytes.is_empty() || bytes.len() % length != 0 { return Err(EINVAL); }
        let mut complete = false;
        for record in bytes.chunks_exact(length) {
            if self.version == 0 && u32::from_le_bytes(record[..4].try_into().unwrap()) > 3 { return Err(EINVAL); }
            let mut extended = [0; RESIZE_POSITION_FIELDS_BYTES];
            extended[..length].copy_from_slice(record);
            complete = self.records.append(&extended)?;
        }
        Ok(complete)
    }
}

pub(super) struct Queues {
    queues: [Option<Queue>; QUEUES],
    position_uploads: [Option<PositionUpload>; QUEUES],
    region_uploads: [Option<RegionUpload>; QUEUES],
    paint_scopes: [Option<RecordUpload<4>>; QUEUES],
    damage_regions: [Option<(crate::session_windows::PmDamage, bool)>; QUEUES],
    atom_names: [[u8; ATOM_NAME_BYTES]; QUEUES],
    key_states: [[u8; KEY_STATE_BYTES]; QUEUES],
    // One completion per queue and one in-flight shutdown request can coexist.
    messages: [Option<Queued>; MESSAGES + QUEUES + 1],
    timers: [Option<Timer>; TIMERS],
    len: usize,
    last_handle: u32,
    last_sequence: u64,
    shutdown: Option<Shutdown>,
}

impl Queues {
    pub const fn new() -> Self {
        Self { queues: [None; QUEUES], position_uploads: [const { None }; QUEUES], atom_names: [[0; ATOM_NAME_BYTES]; QUEUES],
            damage_regions: [const { None }; QUEUES],
            region_uploads: [const { None }; QUEUES],
            paint_scopes: [const { None }; QUEUES],
            key_states: [[0; KEY_STATE_BYTES]; QUEUES],
            messages: [None; MESSAGES + QUEUES + 1], timers: [None; TIMERS], len: 0,
            last_handle: HMQ_CURRENT, last_sequence: 0, shutdown: None }
    }

    pub fn open(&mut self, process: u32) -> Result<u32, u32> {
        let slot = self.queues.iter_mut().find(|queue| queue.is_none()).ok_or(ENOSPC)?;
        let handle = self.last_handle.checked_add(1).ok_or(ENOSPC)?;
        *slot = Some(Queue { handle, process, thread: 0, capacity: 0, observed: self.last_sequence,
            code_page: crate::encoding::pm::DEFAULT,
            observed_time: None, status_seen: QueueStatusSeen::default(),
            handle_pending: false, reply: None, selection: None, destroy_scope: 0, cursor_paint: None,
            cancel_shutdown_always: false, cancel_shutdown_round: false });
        self.last_handle = handle;
        Ok(handle)
    }

    fn index(&self, handle: u32) -> Result<usize, u32> {
        self.queues.iter().position(|queue| queue.is_some_and(|queue| queue.handle == handle))
            .ok_or(EBADF)
    }

    pub fn close(&mut self, handle: u32) {
        if let Ok(index) = self.index(handle) {
            self.queues[index] = None;
            self.position_uploads[index] = None;
            self.region_uploads[index] = None;
            self.paint_scopes[index] = None;
            self.damage_regions[index] = None;
            self.key_states[index].fill(0);
            self.retain_messages(|record| record.handle != handle);
            self.remove_timers(|timer| timer.queue == handle);
            if self.shutdown.is_some_and(|shutdown| shutdown.waiting == handle) {
                self.advance_shutdown();
            }
        }
    }

    pub(crate) fn begin_shutdown(
        &mut self, initiator: u32, stamp: Message, desktop_queues: impl Iterator<Item = u32>,
    ) -> Result<(), u32> {
        self.owner_for_window_request(initiator)?;
        self.retain_messages(|record| record.source != QS_SHUTDOWN || record.message.id != u32::from(WM_QUIT));
        for queue in self.queues.iter_mut().flatten() {
            queue.cancel_shutdown_round = false;
        }
        let mut desktop_order = [0; QUEUES];
        let mut len = 0;
        for handle in desktop_queues {
            if self.index(handle).is_ok() && !desktop_order[..len].contains(&handle) {
                desktop_order[len] = handle;
                len += 1;
            }
        }
        self.shutdown = Some(Shutdown { initiator, limit: self.last_handle, waiting: 0, desktop_order, stamp });
        self.advance_shutdown();
        Ok(())
    }

    pub(crate) fn cancel_shutdown(&mut self, caller: u32, target: u32, always: bool) -> Result<bool, u32> {
        self.owner_for_window_request(caller)?;
        if target != HMQ_CURRENT && target != caller { return Err(EBADF); }
        let index = self.index(caller)?;
        let queue = self.queues[index].as_mut().ok_or(EBADF)?;
        queue.cancel_shutdown_always = always;
        queue.cancel_shutdown_round = true;
        let acknowledged = self.shutdown.is_some_and(|shutdown| shutdown.waiting == caller);
        if acknowledged {
            self.retain_messages(|record| record.handle != caller || record.source != QS_SHUTDOWN
                || record.message.id != u32::from(WM_QUIT));
            self.advance_shutdown();
        }
        Ok(acknowledged)
    }

    pub(crate) fn reset_shutdown(&mut self) {
        self.shutdown = None;
        self.retain_messages(|record| record.source != QS_SHUTDOWN);
        for queue in self.queues.iter_mut().flatten() {
            queue.cancel_shutdown_always = false;
            queue.cancel_shutdown_round = false;
        }
    }

    fn advance_shutdown(&mut self) {
        let Some(mut shutdown) = self.shutdown.take() else { return; };
        let waiting = self.queues.iter().flatten().filter(|queue| {
            queue.thread != 0 && !queue.handle_pending && !queue.cancel_shutdown_always
                && !queue.cancel_shutdown_round && queue.handle <= shutdown.limit
        }).map(|queue| queue.handle).min_by_key(|handle| {
            let rank = shutdown.desktop_order.iter().position(|item| item == handle).unwrap_or(QUEUES);
            (rank, *handle)
        });
        if let Some(waiting) = waiting {
            shutdown.waiting = waiting;
            self.push_shutdown_message(waiting, WM_QUIT, shutdown.stamp);
            self.shutdown = Some(shutdown);
        } else if self.index(shutdown.initiator).is_ok() {
            self.retain_messages(|record| record.handle != shutdown.initiator || record.source != QS_SHUTDOWN
                || record.message.id != u32::from(WM_SHUTDOWN_COMPLETE));
            self.push_shutdown_message(shutdown.initiator, WM_SHUTDOWN_COMPLETE, shutdown.stamp);
        }
    }

    fn push_shutdown_message(&mut self, handle: u32, id: u16, stamp: Message) {
        self.last_sequence = self.last_sequence.saturating_add(1);
        let message = Message { id: u32::from(id), ..stamp };
        self.messages[self.len] = Some(Queued { handle, source: QS_SHUTDOWN, sequence: self.last_sequence, message });
        self.len += 1;
    }

    fn retain_messages(&mut self, mut keep: impl FnMut(Queued) -> bool) {
        let mut end = 0;
        for queued in 0..self.len {
            if self.messages[queued].is_some_and(&mut keep) {
                self.messages[end] = self.messages[queued];
                end += 1;
            }
        }
        self.messages[end..self.len].fill(None);
        self.len = end;
    }

    pub fn discard_window(&mut self, window: u32) {
        self.retain_messages(|record| record.message.window != window);
        self.remove_timers(|timer| timer.window == window);
    }

    fn remove_timers(&mut self, remove: impl Fn(Timer) -> bool) {
        for timer in &mut self.timers {
            if timer.is_some_and(&remove) { *timer = None; }
        }
    }

    pub fn has_timers(&self, handle: u32) -> bool {
        self.timers.iter().flatten().any(|timer| timer.queue == handle)
    }

    pub fn start_timer(&mut self, queue: u32, window: u32, id: u16, milliseconds: u32, now: u64) -> Result<u16, u32> {
        let period = (u64::from(milliseconds) * 1_000).max(MIN_TIMER_US);
        let due = now.checked_add(period).ok_or(EINVAL)?;
        let id = if window == 0 {
            (FIRST_THREAD_TIMER..FIRST_THREAD_TIMER + TIMERS as u16)
                .find(|&id| !self.timers.iter().flatten().any(|entry| entry.window == 0 && entry.id == id))
                .ok_or(ENOSPC)?
        } else {
            if id == 0 { return Err(EINVAL); }
            id
        };
        let slot = self.timers.iter().position(|timer| {
            timer.is_some_and(|timer| (timer.queue, timer.window, timer.id) == (queue, window, id))
        }).or_else(|| self.timers.iter().position(Option::is_none)).ok_or(ENOSPC)?;
        self.timers[slot] = Some(Timer { queue, window, id, period, due });
        Ok(id)
    }

    pub fn stop_timer(&mut self, queue: u32, window: u32, id: u16) -> Result<(), u32> {
        let slot = self.timers.iter_mut().find(|timer| {
            timer.is_some_and(|timer| (timer.queue, timer.window, timer.id) == (queue, window, id))
        }).ok_or(ENOENT)?;
        *slot = None;
        Ok(())
    }

    pub fn process_queues(&self, process: u32) -> [u32; QUEUES] {
        let mut handles = [0; QUEUES];
        for (handle, queue) in handles.iter_mut().zip(self.queues.iter().flatten().filter(|queue| queue.process == process)) {
            *handle = queue.handle;
        }
        handles
    }

    pub fn reset_process(&mut self, process: u32) {
        for handle in self.process_queues(process).into_iter().take_while(|&handle| handle != 0) {
            self.close(handle);
        }
    }

    pub fn owner_for_window_request(&self, handle: u32) -> Result<u32, u32> {
        let queue = self.queues[self.index(handle)?].ok_or(EBADF)?;
        if queue.thread == 0 || queue.handle_pending || queue.reply.is_some() {
            return Err(EINVAL);
        }
        Ok(queue.process)
    }

    pub fn query_process(&self, handle: u32) -> Result<u32, u32> {
        let queue = self.queues[self.index(handle)?].ok_or(EBADF)?;
        if queue.handle_pending || queue.reply.is_some() { return Err(EINVAL); }
        Ok(queue.process)
    }

    pub fn hold_paint_cursor(&mut self, handle: u32, owner: u32, window: u32) -> Result<(), u32> {
        let process = self.owner_for_window_request(owner)?;
        let slot = self.index(handle)?;
        let guard = self.queues[slot].as_mut().ok_or(EBADF)?;
        if guard.process != process || guard.thread != 0 || guard.cursor_paint.is_some() {
            return Err(EINVAL);
        }
        guard.cursor_paint = Some(window);
        Ok(())
    }

    pub fn paint_hides_cursor(&self, window: u32) -> bool {
        self.queues.iter().flatten().any(|guard| guard.cursor_paint == Some(window))
    }

    pub fn begin_position_batch(
        &mut self, handle: u32, count: u16, version: u16, parent: u32, allocate: fn(usize) -> Result<crate::SharedRam, u32>,
    ) -> Result<(), u32> {
        self.owner_for_window_request(handle)?;
        if count == 0 { return Err(EINVAL); }
        let index = self.index(handle)?;
        self.position_uploads[index] = None;
        let storage = allocate(usize::from(count) * RESIZE_POSITION_FIELDS_BYTES)?;
        self.position_uploads[index] = Some(PositionUpload { version, parent, records: RecordUpload { storage, received: 0 } });
        Ok(())
    }

    pub fn append_positions(&mut self, handle: u32, bytes: &[u8]) -> Result<Option<PositionUpload>, u32> {
        self.owner_for_window_request(handle)?;
        let index = self.index(handle)?;
        let slot = &mut self.position_uploads[index];
        match slot.as_mut().ok_or(ENOENT)?.append(bytes) {
            Ok(true) => Ok(slot.take()),
            Ok(false) => Ok(None),
            Err(error) => {
                *slot = None;
                Err(error)
            }
        }
    }

    pub fn begin_region_upload(
        &mut self, handle: u32, window: u32, children: bool, invalidate: bool, count: usize,
        allocate: Option<fn(usize) -> Result<crate::SharedRam, u32>>,
    ) -> Result<(), u32> {
        self.owner_for_window_request(handle)?;
        let index = self.index(handle)?;
        self.region_uploads[index] = None;
        if count == 0 { return Ok(()); }
        let storage = allocate.ok_or(crate::ENOSPC)?(count * UPDATE_REGION_RECTANGLE)?;
        self.region_uploads[index] = Some(RegionUpload {
            window, children, invalidate, rectangles: RecordUpload { storage, received: 0 },
        });
        Ok(())
    }

    pub fn append_region(&mut self, handle: u32, bytes: &[u8]) -> Result<Option<RegionUpload>, u32> {
        self.owner_for_window_request(handle)?;
        let index = self.index(handle)?;
        let slot = &mut self.region_uploads[index];
        match slot.as_mut().ok_or(ENOENT)?.rectangles.append(bytes) {
            Ok(true) => Ok(slot.take()),
            Ok(false) => Ok(None),
            Err(error) => {
                *slot = None;
                Err(error)
            }
        }
    }

    pub fn cancel_position_batch(&mut self, handle: u32) -> Result<(), u32> {
        self.owner_for_window_request(handle)?;
        let index = self.index(handle)?;
        self.position_uploads[index] = None;
        Ok(())
    }

    pub fn query_info(&mut self, receiver: u32, target: u32) -> Result<(), u32> {
        self.query_process(receiver)?;
        let target = if target == HMQ_CURRENT { receiver } else { target };
        let queue = self.queues[self.index(target)?].filter(|queue| queue.thread != 0 && !queue.handle_pending)
            .ok_or(EBADF)?;
        let info = [QUEUE_INFO_BYTES as u32, queue.process, queue.thread, queue.capacity as u32, 0];
        let index = self.index(receiver)?;
        self.queues[index].as_mut().unwrap().reply = Some(Reply::QueueInfo(info));
        Ok(())
    }

    pub fn query_code_page(&mut self, receiver: u32, target: u32) -> Result<(), u32> {
        self.query_process(receiver)?;
        let target = if target == HMQ_CURRENT { receiver } else { target };
        let queue = self.queues[self.index(target)?].filter(|queue| queue.thread != 0 && !queue.handle_pending)
            .ok_or(EBADF)?;
        self.set_reply(receiver, queue.code_page);
        Ok(())
    }

    pub fn set_code_page(&mut self, receiver: u32, target: u32, page: u32) -> Result<(), u32> {
        let owner = self.query_process(receiver)?;
        let target = if target == HMQ_CURRENT { receiver } else { target };
        let index = self.index(target)?;
        let queue = self.queues[index].as_mut().filter(|queue| queue.thread != 0 && !queue.handle_pending)
            .ok_or(EBADF)?;
        if queue.process != owner { return Err(EPERM); }
        if !matches!(page, 437 | 850 | 1004) { return Err(ENOENT); }
        queue.code_page = page;
        Ok(())
    }

    pub fn bound_handle(&self, process: u32, thread: u32) -> Option<u32> {
        self.queues.iter().flatten().find(|queue| {
            queue.process == process && queue.thread == thread && !queue.handle_pending
        }).map(|queue| queue.handle)
    }

    pub(crate) fn logical_key_state(&self, handle: u32, key: u8) -> Result<u16, u32> {
        self.owner_for_window_request(handle)?;
        let value = self.key_states[self.index(handle)?][usize::from(key)];
        Ok(u16::from(value & 0x80) << 8 | u16::from(value & 0x7f))
    }

    pub(crate) fn query_key_state_table(&mut self, handle: u32) -> Result<(), u32> {
        self.owner_for_window_request(handle)?;
        self.queues[self.index(handle)?].as_mut().unwrap().reply = Some(Reply::KeyStateTable);
        Ok(())
    }

    pub(crate) fn set_key_state_table(&mut self, handle: u32, states: [u8; KEY_STATE_BYTES]) -> Result<(), u32> {
        self.owner_for_window_request(handle)?;
        let index = self.index(handle)?;
        self.key_states[index] = states;
        self.queues[index].as_mut().unwrap().reply = Some(Reply::Word(1));
        Ok(())
    }

    pub fn window_creator(&self, handle: u32) -> Result<[u32; 2], u32> {
        let queue = self.queues[self.index(handle)?].ok_or(EBADF)?;
        if queue.thread == 0 { return Err(EINVAL); }
        Ok([queue.process, queue.thread])
    }

    pub fn begin_destroy(&mut self, handle: u32, hwnd: u32) {
        let slot = self.index(handle).unwrap();
        self.queues[slot].as_mut().unwrap().reply = Some(Reply::Destroy(hwnd));
    }

    pub fn pending_destroy(&self, handle: u32) -> Option<u32> {
        match self.queues[self.index(handle).ok()?]?.reply? {
            Reply::Destroy(hwnd) => Some(hwnd),
            _ => None,
        }
    }

    pub fn prepare_destroy(&mut self, handle: u32, hwnd: u32) -> Result<(), u32> {
        self.owner_for_window_request(handle)?;
        let slot = self.index(handle)?;
        let queue = self.queues[slot].as_mut().unwrap();
        if queue.destroy_scope != 0 { return Err(EBUSY); }
        queue.destroy_scope = hwnd;
        queue.reply = Some(Reply::Window(WindowReply::DestroyScope(hwnd)));
        Ok(())
    }

    pub fn destroy_scope(&self, handle: u32) -> Option<u32> {
        let hwnd = self.queues[self.index(handle).ok()?]?.destroy_scope;
        (hwnd != 0).then_some(hwnd)
    }

    pub fn pending_destroys(&self) -> impl Iterator<Item = (u32, u32)> + '_ {
        self.queues.iter().flatten().filter_map(|queue| {
            let root = if queue.destroy_scope != 0 { queue.destroy_scope } else {
                match queue.reply {
                    Some(Reply::Destroy(hwnd)) => hwnd,
                    _ => return None,
                }
            };
            Some((queue.handle, root))
        })
    }

    pub fn clear_destroy(&mut self, handle: u32, hwnd: u32) -> Result<(), u32> {
        if self.pending_destroy(handle) != Some(hwnd) && self.destroy_scope(handle) != Some(hwnd) {
            return Err(ENOENT);
        }
        let slot = self.index(handle)?;
        let queue = self.queues[slot].as_mut().unwrap();
        queue.destroy_scope = 0;
        queue.reply = None;
        Ok(())
    }

    pub fn bound_process(&self, handle: u32) -> Result<u32, u32> {
        let queue = self.queues[self.index(handle)?].ok_or(EBADF)?;
        if queue.thread == 0 || queue.handle_pending { return Err(ENOENT); }
        Ok(queue.process)
    }

    pub fn set_reply(&mut self, handle: u32, value: u32) {
        let slot = self.index(handle).unwrap();
        self.queues[slot].as_mut().unwrap().reply = Some(Reply::Word(value));
    }

    pub fn set_atom_name_reply(&mut self, handle: u32, name: [u8; ATOM_NAME_BYTES]) {
        let slot = self.index(handle).unwrap();
        self.atom_names[slot] = name;
        self.queues[slot].as_mut().unwrap().reply = Some(Reply::AtomName);
    }

    pub fn set_window_reply(&mut self, handle: u32, request: WindowReply) {
        let slot = self.index(handle).unwrap();
        self.queues[slot].as_mut().unwrap().reply = Some(Reply::Window(request));
    }

    pub fn take_window_reply(&mut self, handle: u32, capacity: usize) -> Result<Option<WindowReply>, u32> {
        let slot = self.index(handle)?;
        let queue = self.queues[slot].as_mut().ok_or(EBADF)?;
        let Some(reply @ Reply::Window(request)) = queue.reply else { return Ok(None); };
        if capacity < reply.size() { return Err(EINVAL); }
        queue.reply = None;
        Ok(Some(request))
    }

    pub fn allocate_paint_scope(
        allocate: Option<fn(usize) -> Result<crate::SharedRam, u32>>,
    ) -> Result<RecordUpload<4>, u32> {
        let storage = allocate.ok_or(crate::ENOSPC)?(WINDOW_SCOPE_BYTES)?;
        Ok(RecordUpload { storage, received: 0 })
    }

    pub fn set_paint_scope(
        &mut self, handle: u32, scope: Option<RecordUpload<4>>, targets: impl Iterator<Item = u32>,
    ) {
        self.save_paint_scope(handle, scope, targets);
        self.set_window_reply(handle, WindowReply::SyncPaintScope);
    }

    pub fn save_paint_scope(
        &mut self, handle: u32, scope: Option<RecordUpload<4>>, targets: impl Iterator<Item = u32>,
    ) {
        let slot = self.index(handle).unwrap();
        self.paint_scopes[slot] = scope.map(|scope| {
            let mut count = 0usize;
            for window in targets.take(crate::session_windows::USER_SESSION_WINDOW_LIMIT) {
                scope.storage.write(4 + count * 4, &window.to_le_bytes());
                count += 1;
            }
            scope.storage.write(0, &(count as u32).to_le_bytes());
            scope.storage.zero(4 + count * 4, WINDOW_SCOPE_BYTES);
            scope
        });
    }

    pub fn read_paint_scope(&mut self, handle: u32, output: &mut [u8]) -> Result<usize, u32> {
        let index = self.index(handle)?;
        let output = output.get_mut(..WINDOW_SCOPE_BYTES).ok_or(EINVAL)?;
        if let Some(scope) = self.paint_scopes[index].take() {
            scope.storage.read(0, output);
        } else {
            output.fill(0);
        }
        Ok(output.len())
    }

    pub fn begin_damage_region(
        &mut self, handle: u32, damage: crate::session_windows::PmDamage, whole_window: bool,
    ) -> Result<(), u32> {
        self.query_process(handle)?;
        let index = self.index(handle)?;
        self.damage_regions[index] = Some((damage, whole_window));
        self.queues[index].as_mut().unwrap().reply = Some(Reply::Window(WindowReply::DamageRegionPage(0)));
        Ok(())
    }

    pub fn read_damage_region(&mut self, handle: u32, first: usize, output: &mut [u8]) -> Result<usize, u32> {
        let index = self.index(handle)?;
        let (damage, whole_window) = self.damage_regions[index].as_ref().ok_or(ENOENT)?;
        let rects = damage.rectangles();
        let capacity = output.len().min(UPDATE_REGION_PAGE);
        let count = (rects.len() - first).min((capacity - UPDATE_REGION_HEADER) / UPDATE_REGION_RECTANGLE);
        if count == 0 && first != rects.len() {
            self.queues[index].as_mut().unwrap().reply = Some(Reply::Window(WindowReply::DamageRegionPage(first)));
            return Err(EINVAL);
        }
        let end = first + count;
        let total = rects.len() as u32 | if *whole_window { ENTIRE_WINDOW_DAMAGE } else { 0 };
        output[..4].copy_from_slice(&total.to_le_bytes());
        output[4..8].copy_from_slice(&(first as u32).to_le_bytes());
        let size = UPDATE_REGION_HEADER + count * UPDATE_REGION_RECTANGLE;
        for (record, rect) in output[UPDATE_REGION_HEADER..size].as_chunks_mut::<UPDATE_REGION_RECTANGLE>().0
            .iter_mut().zip(&rects[first..end])
        {
            for (field, coord) in record.as_chunks_mut::<4>().0.iter_mut().zip(*rect) {
                *field = coord.to_le_bytes();
            }
        }
        if end == rects.len() {
            self.damage_regions[index] = None;
        } else {
            self.queues[index].as_mut().unwrap().reply = Some(Reply::Window(WindowReply::DamageRegionPage(end)));
        }
        Ok(size)
    }

    pub fn set_pair_reply(&mut self, handle: u32, pair: [u32; 2]) {
        let slot = self.index(handle).unwrap();
        self.queues[slot].as_mut().unwrap().reply = Some(Reply::Pair(pair));
    }

    pub fn set_rect_reply(&mut self, handle: u32, rect: [i32; 4]) {
        let slot = self.index(handle).unwrap();
        self.queues[slot].as_mut().unwrap().reply = Some(Reply::Rect(rect));
    }

    pub fn set_placement_reply(&mut self, handle: u32, style: u32, bounds: [i32; 4], behind: Option<u32>) {
        let [x, y, width, height] = bounds.map(|value| value as u32);
        let fields = [style, x, y, width, height, behind.unwrap_or_default()];
        let slot = self.index(handle).unwrap();
        self.queues[slot].as_mut().unwrap().reply = Some(Reply::Placement { fields, include_order: behind.is_some() });
    }

    pub fn request(&mut self, handle: u32, bytes: &[u8], window: u32) -> Result<usize, u32> {
        let [first, second] = bytes.as_chunks::<4>().0 else { return Err(EINVAL) };
        if bytes.len() != 8 { return Err(EINVAL); }
        let first = u32::from_le_bytes(*first);
        let second = u32::from_le_bytes(*second);
        let slot = self.index(handle)?;
        let mut queue = self.queues[slot].ok_or(EBADF)?;
        if queue.thread == 0 {
            if window != 0 || first == 0 || second > MESSAGES as u32 { return Err(EINVAL); }
            if self.queues.iter().flatten().any(|entry| entry.process == queue.process && entry.thread == first) {
                return Err(EBUSY);
            }
            let capacity = if second == 0 { 10 } else { second as usize };
            if self.queues.iter().flatten().map(|queue| queue.capacity).sum::<usize>() + capacity > MESSAGES {
                return Err(ENOSPC);
            }
            queue.thread = first;
            queue.capacity = capacity;
            queue.handle_pending = true;
        } else {
            if queue.handle_pending || queue.reply.is_some() { return Err(EINVAL); }
            if second == DESTROY && first == 0 && window == 0 {
                self.close(handle);
                return Ok(bytes.len());
            }
            let (op, include_source) = match second {
                PEEK_WITH_SOURCE => (PEEK, true),
                GET_WITH_SOURCE => (GET, true),
                PEEK | GET | WAIT | SENT_ONLY => (second, false),
                _ => return Err(EINVAL),
            };
            queue.selection = Some(Selection { first: first as u16, last: (first >> 16) as u16, op, window, include_source });
        }
        self.queues[slot] = Some(queue);
        Ok(bytes.len())
    }

    pub fn post(&mut self, bytes: &[u8], target: Option<(u32, u32)>, time: u32, x: i32, y: i32) -> Result<usize, u32> {
        let [handle, id, first, second] = bytes.as_chunks::<4>().0 else { return Err(EINVAL) };
        if bytes.len() != 16 { return Err(EINVAL); }
        let (handle, window) = target.unwrap_or((u32::from_le_bytes(*handle), 0));
        let id = u32::from_le_bytes(*id);
        if id > u16::MAX as u32 { return Err(EINVAL); }
        self.append_message(handle, QS_POSTMSG, Message {
            window, id, first: u32::from_le_bytes(*first), second: u32::from_le_bytes(*second), time, x, y,
        })?;
        Ok(bytes.len())
    }

    pub(crate) fn post_to_every_queue(&mut self, mut record: [u8; 16], time: u32, x: i32, y: i32) -> bool {
        let mut success = true;
        for queue in self.queues.into_iter().flatten().filter(|queue| queue.thread != 0 && !queue.handle_pending) {
            record[..4].copy_from_slice(&queue.handle.to_le_bytes());
            success &= self.post(&record, None, time, x, y).is_ok();
        }
        success
    }

    pub(crate) fn post_input(&mut self, handle: u32, message: Message) -> Result<(), u32> {
        let source = match message.id {
            id if id == u32::from(WM_CHAR) => QS_KEY,
            id if id == u32::from(WM_MOUSEMOVE) => QS_MOUSEMOVE,
            _ => QS_MOUSEBUTTON,
        };
        self.append_message(handle, source, message)
    }

    pub(crate) fn hung_input_owner(&self, now: u32) -> [u32; 2] {
        const HUNG_INPUT_AFTER_MS: u32 = 100;
        self.messages[..self.len].iter().flatten().filter_map(|record| {
            if !matches!(record.source, QS_KEY | QS_MOUSEBUTTON | QS_MOUSEMOVE) { return None; }
            let age = now.wrapping_sub(record.message.time);
            if !(HUNG_INPUT_AFTER_MS..=i32::MAX as u32).contains(&age) { return None; }
            let queue = self.queues[self.index(record.handle).ok()?]?;
            (record.sequence > queue.observed).then_some([queue.process, queue.thread])
        }).next().unwrap_or_default()
    }

    pub(crate) fn retain_input(&mut self, keep: impl Fn(u32) -> bool) {
        self.retain_messages(|record| matches!(record.source, QS_POSTMSG | QS_SHUTDOWN) || keep(record.message.window));
    }

    fn append_message(&mut self, handle: u32, source: u32, mut message: Message) -> Result<(), u32> {
        let queue = self.queues[self.index(handle).map_err(|_| ENOENT)?].ok_or(ENOENT)?;
        if queue.thread == 0 || queue.handle_pending { return Err(ENOENT); }
        if self.messages[..self.len].iter().flatten()
            .filter(|record| record.handle == handle && record.source != QS_SHUTDOWN).count() == queue.capacity
        {
            return Err(EAGAIN);
        }
        // Hardware WM_CHAR carries the keyboard byte in the low word of mp2.
        use crate::encoding::pm::{CodePage, DEFAULT};
        if source == QS_KEY && message.first & 1 != 0 && queue.code_page != DEFAULT {
            if let (Some(keyboard), Some(destination)) = (CodePage::from_id(DEFAULT), CodePage::from_id(queue.code_page)) {
                let byte = keyboard.translate(message.second as u8, destination);
                message.second = (message.second & 0xffff_0000) | u32::from(byte);
            }
        }
        let sequence = self.last_sequence.checked_add(1).ok_or(ENOSPC)?;
        self.messages[self.len] = Some(Queued { handle, source, sequence, message });
        self.len += 1;
        self.last_sequence = sequence;
        Ok(())
    }

    fn matching(&self, queue: Queue, selection: Selection, in_window: impl Fn(u32, u32) -> bool) -> Option<usize> {
        if selection.op == SENT_ONLY { return None; }
        self.messages[..self.len].iter().position(|record| record.is_some_and(|record| {
            record.handle == queue.handle && selection.matches(record.message.id as u16)
                && (selection.window == 0 || in_window(selection.window, record.message.window))
                && (selection.op != WAIT || record.sequence > queue.observed)
        }))
    }

    fn next_timer(&self, queue: Queue, selection: Selection, in_window: impl Fn(u32, u32) -> bool) -> Option<(usize, u64)> {
        if selection.op == SENT_ONLY || !selection.matches(WM_TIMER) { return None; }
        let observed = if selection.op == WAIT { queue.observed_time } else { None };
        self.timers.iter().enumerate().filter_map(|(slot, timer)| {
            let timer = (*timer)?;
            (timer.queue == queue.handle && observed.is_none_or(|time| timer.due > time)
                && (selection.window == 0 || in_window(selection.window, timer.window)))
                .then_some((slot, timer.due))
        }).min_by_key(|&(_, deadline)| deadline)
    }

    pub fn queue_status(&mut self, handle: u32, now: u64, paint: u64, send: u32) -> Result<u32, u32> {
        self.owner_for_window_request(handle)?;
        let slot = self.index(handle)?;
        let newest = |source| self.messages[..self.len].iter().flatten()
            .filter(|message| message.handle == handle
                && (message.source == source || source == QS_POSTMSG && message.source == QS_SHUTDOWN))
            .map(|message| message.sequence).max().unwrap_or_default();
        let [post, key, button, motion] = [QS_POSTMSG, QS_KEY, QS_MOUSEBUTTON, QS_MOUSEMOVE].map(newest);
        let timer = self.timers.iter().flatten().filter(|timer| timer.queue == handle && timer.due <= now)
            .map(|timer| timer.due).max();
        let seen = &mut self.queues[slot].as_mut().unwrap().status_seen;
        let mut current = 0;
        let mut added = 0;
        for (flag, newest, previous) in [
            (QS_POSTMSG, post, seen.post), (QS_KEY, key, seen.key), (QS_MOUSEBUTTON, button, seen.button),
            (QS_MOUSEMOVE, motion, seen.motion), (QS_PAINT, paint, seen.paint),
            (QS_SENDMSG, u64::from(send), u64::from(seen.send)),
        ] {
            if newest != 0 { current |= flag; }
            if newest > previous { added |= flag; }
        }
        if let Some(due) = timer {
            current |= QS_TIMER;
            if seen.time.is_none_or(|time| due > time) { added |= QS_TIMER; }
        }
        seen.post = seen.post.max(post);
        seen.key = seen.key.max(key);
        seen.button = seen.button.max(button);
        seen.motion = seen.motion.max(motion);
        seen.paint = seen.paint.max(paint);
        seen.send = seen.send.max(send);
        seen.time = Some(now);
        Ok((current << 16) | added)
    }

    pub fn timer_wait(&self, handle: u32, now: u64, in_window: impl Fn(u32, u32) -> bool) -> Result<u32, u32> {
        let queue = self.queues[self.index(handle)?].ok_or(EBADF)?;
        let deadline = queue.selection.and_then(|selection| self.next_timer(queue, selection, in_window));
        Ok(deadline.map_or(u32::MAX, |(_, due)| {
            due.saturating_sub(now).div_ceil(1_000).min(i32::MAX as u64) as u32
        }))
    }

    pub fn dispatches_sent(&self, handle: u32) -> bool {
        self.index(handle).ok().and_then(|slot| self.queues[slot]).is_some_and(|queue| {
            queue.selection.is_some() && queue.reply.is_none()
        })
    }

    pub fn paint_filter(&self, handle: u32) -> Option<u32> {
        let queue = self.queues[self.index(handle).ok()?]?;
        let selection = queue.selection?;
        (queue.reply.is_none() && matches!(selection.op, GET | PEEK) && selection.matches(WM_PAINT))
            .then_some(selection.window)
    }

    pub fn ready_bytes(&self, handle: u32, now: u64, in_window: impl Fn(u32, u32) -> bool) -> Result<i64, u32> {
        let queue = self.queues[self.index(handle)?].ok_or(EBADF)?;
        if let Some(reply) = queue.reply.or(queue.handle_pending.then_some(Reply::Word(handle))) {
            return Ok(reply.size() as i64);
        }
        let ready = queue.selection.is_some_and(|selection| {
            self.matching(queue, selection, &in_window).is_some()
                || self.next_timer(queue, selection, in_window).is_some_and(|(_, due)| due <= now)
        });
        Ok(if ready { MESSAGE_BYTES as i64 } else { 0 })
    }

    pub fn read(&mut self, handle: u32, out: &mut [u8], now: u64, pointer: [i32; 2], in_window: impl Fn(u32, u32) -> bool) -> Result<usize, u32> {
        let slot = self.index(handle)?;
        let mut queue = self.queues[slot].ok_or(EBADF)?;
        if let Some(reply) = queue.reply.or(queue.handle_pending.then_some(Reply::Word(handle))) {
            let size = reply.write(out, &self.atom_names[slot], &self.key_states[slot])?;
            queue.handle_pending = false;
            queue.reply = None;
            self.queues[slot] = Some(queue);
            return Ok(size);
        }
        let selection = queue.selection.ok_or(EINVAL)?;
        if selection.op == SENT_ONLY { return Err(EAGAIN); }
        let out: &mut [u8; MESSAGE_BYTES] = out.get_mut(..MESSAGE_BYTES).ok_or(EINVAL)?
            .try_into().map_err(|_| EINVAL)?;
        let matched = self.matching(queue, selection, &in_window);
        let timer = matched.is_none().then(|| self.next_timer(queue, selection, in_window))
            .flatten().filter(|&(_, deadline)| deadline <= now);
        if matched.is_some() || timer.is_some() || selection.op != WAIT {
            queue.observed = self.last_sequence;
            queue.observed_time = Some(now);
            self.queues[slot] = Some(queue);
        }
        if let Some((index, _)) = timer {
            let timer = self.timers[index].as_mut().ok_or(EBADF)?;
            Message {
                window: timer.window, id: u32::from(WM_TIMER), first: u32::from(timer.id), second: 0,
                time: (now / 1_000) as u32, x: pointer[0], y: pointer[1],
            }.write(out);
            if selection.op == GET {
                timer.due = timer.next_after(now);
            }
            return Ok(MESSAGE_BYTES);
        }
        let index = matched.ok_or(EAGAIN)?;
        let record = self.messages[index].ok_or(EBADF)?;
        let mut message = record.message;
        if selection.include_source && record.source == QS_KEY {
            message.id |= HARDWARE_KEY;
        }
        message.write(out);
        if selection.op == GET {
            record.update_logical_key(&mut self.key_states[slot]);
            self.messages.copy_within(index + 1..self.len, index);
            self.len -= 1;
            self.messages[self.len] = None;
        }
        Ok(MESSAGE_BYTES)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shutdown_waits_for_each_queue_and_preserves_application_quit_messages() {
        let mut queues = Queues::new();
        let initiator = bound(&mut queues, 1, 1, 1);
        let first = bound(&mut queues, 2, 1, 1);
        let second = bound(&mut queues, 3, 1, 1);
        let late = queues.open(4).unwrap();
        let read = |queues: &mut Queues, handle| {
            queues.request(handle, &select(0, 0, GET), 0)?;
            let mut bytes = [0; MESSAGE_BYTES];
            queues.read(handle, &mut bytes, 42, [0; 2], |_, _| false)?;
            Ok(Message::from_bytes(bytes))
        };
        let stamp = Message { time: 23, x: 8, y: 13, ..Message::default() };
        assert_eq!(queues.cancel_shutdown(initiator, HMQ_CURRENT, true), Ok(false));
        queues.post(&post(first, WM_QUIT, 91, 92), None, 0, 0, 0).unwrap();
        queues.begin_shutdown(initiator, stamp, [second, second, first].into_iter()).unwrap();
        assert_eq!(queues.cancel_shutdown(second, first, false), Err(EBADF));
        let quit = Message { id: u32::from(WM_QUIT), ..stamp };
        assert_eq!(read(&mut queues, second), Ok(quit));
        assert_eq!(read(&mut queues, first).unwrap().first, 91);
        assert_eq!(read(&mut queues, first), Err(EAGAIN));
        queues.post(&post(first, WM_QUIT, 93, 94), None, 0, 0, 0).unwrap();
        assert_eq!(read(&mut queues, initiator), Err(EAGAIN));
        queues.close(second);
        assert_eq!(queues.cancel_shutdown(first, first, false), Ok(true));
        assert_eq!(read(&mut queues, first).unwrap().first, 93);
        assert_eq!(read(&mut queues, first), Err(EAGAIN));
        let complete = Message { id: u32::from(WM_SHUTDOWN_COMPLETE), ..stamp };
        assert_eq!(read(&mut queues, initiator), Ok(complete));

        assert_eq!(queues.request(late, &bind(1, 1), 0), Ok(8));
        let mut reply = [0; 4];
        assert_eq!(queues.read(late, &mut reply, 42, [0; 2], |_, _| false), Ok(4));
        queues.begin_shutdown(initiator, stamp, core::iter::empty()).unwrap();
        assert_eq!(read(&mut queues, first), Ok(quit));
        queues.cancel_shutdown(first, first, true).unwrap();
        assert_eq!(read(&mut queues, late), Ok(quit));
        queues.close(late);
        assert_eq!(read(&mut queues, initiator), Ok(complete));

        queues.begin_shutdown(initiator, stamp, core::iter::empty()).unwrap();
        assert_eq!(read(&mut queues, first), Err(EAGAIN));
        assert_eq!(read(&mut queues, initiator), Ok(complete));
    }

    fn bound(queues: &mut Queues, pid: u32, thread: u32, capacity: u32) -> u32 {
        let queue = queues.open(pid).unwrap();
        assert_eq!(queues.request(queue, &bind(thread, capacity), 0), Ok(8));
        assert_eq!(queues.ready_bytes(queue, 0, |_, _| false), Ok(4));
        let mut reply = [0; 4];
        assert_eq!(queues.read(queue, &mut reply, 0, [0; 2], |_, _| false), Ok(4));
        assert_eq!(u32::from_le_bytes(reply), queue);
        queue
    }

    #[test]
    fn logical_key_table_tracks_removed_hardware_messages_and_is_queue_local() {
        let mut queues = Queues::new();
        let queue = bound(&mut queues, 1, 1, 8);
        let other = bound(&mut queues, 1, 2, 8);
        let mut table = [0; KEY_STATE_BYTES];
        table[32] = 0x18;
        table[255] = 0x81;
        assert_eq!(queues.set_key_state_table(queue, table), Ok(()));
        let mut word = [0; 4];
        assert_eq!(queues.read(queue, &mut word, 0, [0; 2], |_, _| true), Ok(4));
        assert_eq!(u32::from_le_bytes(word), 1);
        assert_eq!(queues.logical_key_state(queue, 255), Ok(0x8001));
        assert_eq!(queues.logical_key_state(other, 255), Ok(0));
        assert_eq!(queues.query_key_state_table(queue), Ok(()));
        let mut output = [0; KEY_STATE_BYTES];
        assert_eq!(queues.read(queue, &mut output, 0, [0; 2], |_, _| true), Ok(KEY_STATE_BYTES));
        assert_eq!(table, output);

        for flags in [2, 0x82, 0xc2] {
            queues.post_input(queue, Message { id: u32::from(WM_CHAR), first: flags, second: 32 << 16,
                ..Message::default() }).unwrap();
        }
        queues.post(&post(queue, WM_CHAR, 2, 32 << 16), None, 0, 0, 0).unwrap();
        queues.post_input(queue, Message { id: 0x71, ..Message::default() }).unwrap();
        let mut message = [0; MESSAGE_BYTES];
        queues.request(queue, &select(0, 0, PEEK), 0).unwrap();
        assert_eq!(queues.read(queue, &mut message, 0, [0; 2], |_, _| true), Ok(MESSAGE_BYTES));
        assert_eq!(Message::from_bytes(message).id, u32::from(WM_CHAR));
        queues.request(queue, &select(0, 0, PEEK_WITH_SOURCE), 0).unwrap();
        assert_eq!(queues.read(queue, &mut message, 0, [0; 2], |_, _| true), Ok(MESSAGE_BYTES));
        assert_eq!(Message::from_bytes(message).id, u32::from(WM_CHAR) | HARDWARE_KEY);
        assert_eq!(queues.logical_key_state(queue, 32), Ok(0x18));
        queues.request(queue, &select(0, 0, GET_WITH_SOURCE), 0).unwrap();
        for (expected, source) in [(0x8019, HARDWARE_KEY), (0x8019, HARDWARE_KEY), (0x19, HARDWARE_KEY), (0x19, 0)] {
            assert_eq!(queues.read(queue, &mut message, 0, [0; 2], |_, _| true), Ok(MESSAGE_BYTES));
            assert_eq!(Message::from_bytes(message).id, u32::from(WM_CHAR) | source);
            assert_eq!(queues.logical_key_state(queue, 32), Ok(expected));
        }
        assert_eq!(queues.read(queue, &mut message, 0, [0; 2], |_, _| true), Ok(MESSAGE_BYTES));
        assert_eq!(Message::from_bytes(message).id, 0x71);
        assert_eq!(queues.logical_key_state(queue, 1), Ok(0x8001));
        queues.close(queue);
        let next = bound(&mut queues, 1, 3, 8);
        assert_eq!(queues.logical_key_state(next, 255), Ok(0));
    }

    #[test]
    fn queue_status_observes_each_source_without_consuming_messages() {
        let mut queues = Queues::new();
        let queue = bound(&mut queues, 1, 1, 2);
        let other = bound(&mut queues, 1, 2, 1);
        let belongs = |_, _| true;
        let mut bytes = [0; MESSAGE_BYTES];
        queues.start_timer(queue, 0, 10, 55, 0).unwrap();
        queues.post(&post(queue, WM_PAINT, 0, 0), None, 0, 0, 0).unwrap();
        queues.post(&post(other, WM_TIMER, 0, 0), None, 0, 0, 0).unwrap();

        let flags = QS_POSTMSG | QS_PAINT | QS_SENDMSG | QS_TIMER;
        assert_eq!(queues.queue_status(queue, 55_000, 2, 3), Ok((flags << 16) | flags));
        assert_eq!(queues.queue_status(queue, 110_000, 2, 3), Ok(flags << 16));

        queues.request(queue, &select(0, 0, WAIT), 0).unwrap();
        assert_eq!(queues.read(queue, &mut bytes, 110_000, [0; 2], belongs), Ok(MESSAGE_BYTES));
        assert_eq!(Message::from_bytes(bytes).id, u32::from(WM_PAINT));

        queues.request(queue, &select(0, 0, GET), 0).unwrap();
        assert_eq!(queues.read(queue, &mut bytes, 110_000, [0; 2], belongs), Ok(MESSAGE_BYTES));
        assert_eq!(queues.read(queue, &mut bytes, 110_000, [0; 2], belongs), Ok(MESSAGE_BYTES));
        assert_eq!(Message::from_bytes(bytes).id, u32::from(WM_TIMER));

        assert_eq!(queues.queue_status(queue, 165_000, 1, 2), Ok(((flags ^ QS_POSTMSG) << 16) | QS_TIMER));
        assert_eq!(queues.queue_status(other, 165_000, 0, 0), Ok((QS_POSTMSG << 16) | QS_POSTMSG));
        assert_eq!(queues.queue_status(queue, 165_000, 0, 0), Ok(QS_TIMER << 16));
    }

    #[test]
    fn filter_wait_has_queue_wide_observation_and_keeps_old_posts() {
        let mut queues = Queues::new();
        let queue = bound(&mut queues, 1, 1, 2);
        let other = bound(&mut queues, 1, 2, 1);
        let duplicate = queues.open(1).unwrap();
        assert_eq!(queues.request(duplicate, &bind(1, 2), 0), Err(EBUSY));
        let mut reply = [0; MESSAGE_BYTES];
        assert_eq!(queues.post(&post(queue, 20, 1, 2), None, 3, 4, 5), Ok(16));
        assert_eq!(queues.post(&post(other, 20, 8, 9), None, 10, 11, 12), Ok(16));
        queues.request(queue, &select(40, 40, PEEK), 0).unwrap();
        assert_eq!(queues.read(queue, &mut reply, 0, [0; 2], |_, _| false), Err(EAGAIN));
        queues.request(queue, &select(20, 20, WAIT), 0).unwrap();
        assert_eq!(queues.ready_bytes(queue, 0, |_, _| false), Ok(0));
        assert_eq!(queues.post(&post(queue, 20, 6, 7), None, 8, 9, 10), Ok(16));
        assert_eq!(queues.post(&post(queue, 21, 0, 0), None, 0, 0, 0), Err(EAGAIN));
        assert_eq!(queues.ready_bytes(queue, 0, |_, _| false), Ok(MESSAGE_BYTES as i64));
        assert_eq!(queues.read(queue, &mut reply, 0, [0; 2], |_, _| false), Ok(MESSAGE_BYTES));
        assert_eq!(Message::from_bytes(reply).first, 6);
        assert_eq!(queues.ready_bytes(queue, 0, |_, _| false), Ok(0));
        queues.request(queue, &select(0, 0, GET), 0).unwrap();
        for expected in [1, 6] {
            assert_eq!(queues.read(queue, &mut reply, 0, [0; 2], |_, _| false), Ok(MESSAGE_BYTES));
            assert_eq!(Message::from_bytes(reply).first, expected);
        }
        assert_eq!(queues.request(queue, &select(0, 0, DESTROY), 0), Ok(8));
        queues.close(queue);
        assert_eq!(queues.post(&post(queue, 20, 0, 0), None, 0, 0, 0), Err(ENOENT));
        assert_eq!(queues.open(1).map(|id| id > queue), Ok(true));
        queues.request(other, &select(0, 0, GET), 0).unwrap();
        assert_eq!(queues.read(other, &mut reply, 0, [0; 2], |_, _| false), Ok(MESSAGE_BYTES));
        assert_eq!(Message::from_bytes(reply).first, 8);
        let unrelated = bound(&mut queues, 2, 1, 1);
        queues.reset_process(1);
        assert_eq!(queues.ready_bytes(other, 0, |_, _| false), Err(EBADF));
        assert_eq!(queues.post(&post(unrelated, 20, 0, 0), None, 0, 0, 0), Ok(16));
    }

    #[test]
    fn polling_only_for_sent_calls_does_not_observe_posted_messages() {
        let mut queues = Queues::new();
        let queue = bound(&mut queues, 1, 1, 2);
        assert_eq!(queues.post(&post(queue, 20, 1, 2), None, 3, 4, 5), Ok(16));
        queues.request(queue, &select(0, 0, SENT_ONLY), 0).unwrap();
        assert_eq!(queues.read(queue, &mut [0; MESSAGE_BYTES], 0, [0; 2], |_, _| false), Err(EAGAIN));
        queues.request(queue, &select(0, 0, WAIT), 0).unwrap();
        assert_eq!(queues.ready_bytes(queue, 0, |_, _| false), Ok(MESSAGE_BYTES as i64));
    }

    #[test]
    fn expired_timers_coalesce_and_poll_respects_the_message_filter() {
        let mut queues = Queues::new();
        let queue = bound(&mut queues, 1, 1, 1);
        let other = bound(&mut queues, 1, 2, 1);
        let hwnd = 3;
        let in_window = |parent, window| parent == window;
        let mut record = [0; MESSAGE_BYTES];
        assert_eq!(queues.start_timer(queue, hwnd, 49, 1, 0), Ok(49));
        assert_eq!(queues.start_timer(queue, 0, 49, 60, 0), Ok(FIRST_THREAD_TIMER));
        assert_eq!(queues.start_timer(other, 0, 49, 60, 0), Ok(FIRST_THREAD_TIMER + 1));
        queues.request(queue, &select(1, 1, GET), 0).unwrap();
        assert_eq!(queues.timer_wait(queue, 0, in_window), Ok(u32::MAX));
        queues.request(queue, &select(WM_TIMER, WM_TIMER, GET), hwnd).unwrap();
        assert_eq!(queues.timer_wait(queue, 1, in_window), Ok(55));
        assert_eq!(queues.ready_bytes(queue, 54_999, in_window), Ok(0));
        assert_eq!(queues.ready_bytes(queue, 55_000, in_window), Ok(MESSAGE_BYTES as i64));
        assert_eq!(queues.read(queue, &mut record, 200_000, [12, 14], in_window), Ok(MESSAGE_BYTES));
        assert_eq!(Message::from_bytes(record), Message {
            window: hwnd, id: u32::from(WM_TIMER), first: 49, second: 0, time: 200, x: 12, y: 14,
        });
        assert_eq!(queues.read(queue, &mut record, 200_000, [0; 2], in_window), Err(EAGAIN));
        assert_eq!(queues.timer_wait(queue, 200_000, in_window), Ok(20));
        assert_eq!(queues.start_timer(queue, hwnd, 49, 100, 200_000), Ok(49));
        assert_eq!(queues.timer_wait(queue, 200_000, in_window), Ok(100));
        queues.request(queue, &select(0, 0, GET), 0).unwrap();
        assert_eq!(queues.stop_timer(other, 0, FIRST_THREAD_TIMER), Err(ENOENT));
        assert_eq!(queues.stop_timer(queue, 0, FIRST_THREAD_TIMER), Ok(()));
        assert_eq!(queues.read(queue, &mut record, 200_000, [0; 2], in_window), Err(EAGAIN));
        queues.discard_window(hwnd);
        assert_eq!(queues.timer_wait(queue, 200_000, in_window), Ok(u32::MAX));
        queues.close(other);
        assert_eq!(queues.start_timer(queue, 0, 0, 0, 200_000), Ok(FIRST_THREAD_TIMER));
    }

    #[test]
    fn only_overdue_unobserved_hardware_input_identifies_a_hung_thread() {
        let mut queues = Queues::new();
        let other = bound(&mut queues, 1, 2, 4);
        let target = bound(&mut queues, 6, 8, 4);
        queues.post(&post(other, WM_CHAR, 0, 0), None, 10, 0, 0).unwrap();
        queues.post_input(target, Message { window: 12, id: u32::from(WM_CHAR), time: 50, ..Message::default() }).unwrap();
        assert_eq!(queues.hung_input_owner(149), [0, 0]);
        assert_eq!(queues.hung_input_owner(150), [6, 8]);
        queues.request(target, &select(0, 0, GET), 0).unwrap();
        queues.read(target, &mut [0; MESSAGE_BYTES], 150_000, [0; 2], |_, _| true).unwrap();
        assert_eq!(queues.hung_input_owner(170), [0, 0]);
    }

    #[test]
    fn posted_messages_precede_timers_and_wait_preserves_a_pending_timer() {
        let mut queues = Queues::new();
        let queue = bound(&mut queues, 1, 1, 1);
        let in_window = |parent, window| parent == window;
        let mut record = [0; MESSAGE_BYTES];
        queues.start_timer(queue, 3, 5, 0, 0).unwrap();
        queues.post(&post(queue, 100, 0, 0), None, 0, 0, 0).unwrap();
        queues.request(queue, &select(0, 0, GET), 0).unwrap();
        queues.read(queue, &mut record, 60_000, [0; 2], in_window).unwrap();
        assert_eq!(Message::from_bytes(record).id, 100);
        queues.request(queue, &select(0, 0, WAIT), 0).unwrap();
        assert_eq!(queues.timer_wait(queue, 60_000, in_window), Ok(u32::MAX));
        queues.start_timer(queue, 3, 6, 55, 60_000).unwrap();
        assert_eq!(queues.timer_wait(queue, 60_000, in_window), Ok(55));
        queues.read(queue, &mut record, 115_000, [0; 2], in_window).unwrap();
        assert_eq!(Message::from_bytes(record).id, u32::from(WM_TIMER));
        assert_eq!(Message::from_bytes(record).first, 6);
        assert_eq!(queues.ready_bytes(queue, 115_000, in_window), Ok(0));
        queues.request(queue, &select(0, 0, GET), 0).unwrap();
        queues.read(queue, &mut record, 115_000, [0; 2], in_window).unwrap();
        assert_eq!(Message::from_bytes(record).first, 5);
        queues.read(queue, &mut record, 115_000, [0; 2], in_window).unwrap();
        assert_eq!(Message::from_bytes(record).first, 6);
        assert_eq!(queues.ready_bytes(queue, 115_000, in_window), Ok(0));
    }
}

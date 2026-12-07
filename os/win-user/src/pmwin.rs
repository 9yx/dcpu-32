//! Thread-owned Presentation Manager anchor and posted-message queue.

use core::cell::Cell;

use crate::Point;

mod rect;
pub use rect::RectL;
mod track;
pub use track::*;
mod hooks;
pub use hooks::*;
mod frame;
mod frame_position;
pub use frame::{
    CreateStdWindow, FrameControls, FrameCreateData, FrameInsets, FrameMetrics,
    FID_CLIENT, FID_SIZEBORDER, FID_SYSMENU, FI_ACTIVATEOK, FI_FRAME, FI_NOMOVEWITHOWNER, FI_OWNERHIDE,
    FS_BORDER, FS_DLGBORDER, FS_NOBYTEALIGN, FS_NOMOVEWITHOWNER, FS_SIZEBORDER, STANDARD_FRAME_CONTROL_CAPACITY,
    TBM_QUERYHILITE, TBM_SETHILITE, WC_FRAME, WC_SIZEBORDER, WC_TITLEBAR, WM_QUERYFRAMEINFO, WM_QUERYTRACKINFO,
    WM_TRACKFRAME,
};
mod window;
pub use window::*;
mod paint;
pub use paint::Paint;
mod pointer;
pub use pointer::*;
mod accelerator;
pub use accelerator::AccelTable;
mod text_resource;
pub use text_resource::{substitute_strings, TextResource};
mod heap;
pub use heap::{HeapOptions, NativeHeap, HEAP_MOVEABLE, HEAP_VALIDATE_SIZE};

/// Opaque pointer to a caller-owned native semaphore using the guest POSIX runtime.
#[repr(C)]
pub struct FsrSemaphoreHandle {
    private: [u8; 0],
}
mod keyboard;
pub use keyboard::{
    KeyComposition, KeyboardCharacterTable, KeyboardDeadKey, KeyboardLayout, KeyboardScanTable, KeyboardTranslation, ScanTableKind,
};
mod error;
pub use error::ErrorInfo;
mod dialog;
pub use dialog::{dialog_point, DialogClass, DialogItem, DialogTemplate};
mod list_box;
pub use list_box::*;
mod menu;
pub use menu::{
    MenuItem, MenuItemInfo, MenuTemplate, OwnerItem, MM_DELETEITEM, MM_ENDMENUMODE, MM_INSERTITEM, MM_ISITEMVALID, MM_ITEMIDFROMPOSITION,
    MM_ITEMPOSITIONFROMID, MM_QUERYITEM, MM_QUERYITEMATTR, MM_QUERYITEMCOUNT, MM_QUERYITEMTEXT,
    MM_QUERYITEMTEXTLENGTH, MM_QUERYSELITEMID, MM_REMOVEITEM, MM_SELECTITEM, MM_SETITEM, MM_SETITEMATTR,
    MM_SETITEMHANDLE, MM_SETITEMTEXT, MM_STARTMENUMODE, MIS_BITMAP, WC_MENU,
};
pub use dcpu32_gpi::bitmap::system::{
    system_bitmap_info, SBMP_BTNCORNERS, SBMP_CHECKBOXES, SBMP_CHILDSYSMENU, SBMP_DRIVE, SBMP_FILE,
    SBMP_FOLDER, SBMP_MAXBUTTON, SBMP_MENUATTACHED, SBMP_MENUCHECK, SBMP_MINBUTTON, SBMP_PROGRAM,
    SBMP_RESTOREBUTTON, SBMP_SBDNARROW, SBMP_SBLFARROW, SBMP_SBRGARROW, SBMP_SBUPARROW, SBMP_SIZEBOX,
    SBMP_SYSMENU, SBMP_TREEMINUS, SBMP_TREEPLUS,
};

pub const PM_NOREMOVE: u32 = 0;
pub const PM_REMOVE: u32 = 1;
pub const DBM_NORMAL: u32 = 0;
pub const DBM_INVERT: u32 = 1;
pub const DBM_HALFTONE: u32 = 2;
pub const DBM_STRETCH: u32 = 4;
pub const DBM_IMAGEATTRS: u32 = 8;
pub const DB_PATCOPY: u32 = 0;
pub const DB_PATINVERT: u32 = 1;
pub const DB_DESTINVERT: u32 = 2;
pub const DB_AREAMIXMODE: u32 = 3;
pub const DB_ROP: u32 = 7;
pub const DB_INTERIOR: u32 = 8;
pub const DB_AREAATTRS: u32 = 0x0010;
pub const DB_STANDARD: u32 = 0x0100;
pub const DB_DLGBORDER: u32 = 0x0200;
pub const DT_LEFT: u32 = 0;
pub const DT_TOP: u32 = 0;
pub const DT_QUERYEXTENT: u32 = 0x0002;
pub const DT_UNDERSCORE: u32 = 0x0010;
pub const DT_STRIKEOUT: u32 = 0x0020;
pub const DT_TEXTATTRS: u32 = 0x0040;
pub const DT_EXTERNALLEADING: u32 = 0x0080;
pub const DT_CENTER: u32 = 0x0100;
pub const DT_RIGHT: u32 = 0x0200;
pub const DT_VCENTER: u32 = 0x0400;
pub const DT_BOTTOM: u32 = 0x0800;
pub const DT_HALFTONE: u32 = 0x1000;
pub const DT_MNEMONIC: u32 = 0x2000;
pub const DT_WORDBREAK: u32 = 0x4000;
pub const DT_ERASERECT: u32 = 0x8000;
pub const BMSG_POST: u16 = 0;
pub const BMSG_SEND: u16 = 1;
pub const BMSG_POSTQUEUE: u16 = 2;
pub const BMSG_DESCENDANTS: u16 = 4;
pub const BMSG_FRAMEONLY: u16 = 8;
pub const WM_CLOSE: u32 = 0x0029;
pub const WM_QUIT: u32 = 0x002a;
pub const WM_TIMER: u32 = 0x0024;
pub const QWL_HMQ: i16 = -4;
pub const WM_PAINT: u32 = 0x0023;
pub const WM_COMMAND: u32 = 0x0020;
pub const WM_SYSCOMMAND: u32 = 0x0021;
pub const WM_CONTROLPOINTER: u32 = 0x0038;
pub const WM_HELP: u32 = 0x0022;
pub const WM_INITMENU: u32 = 0x0033;
pub const WM_MENUSELECT: u32 = 0x0034;
pub const WM_MENUEND: u32 = 0x0035;
pub const WM_DRAWITEM: u32 = 0x0036;
pub const WM_MEASUREITEM: u32 = 0x0037;
pub const DID_CANCEL: u16 = 2;
pub const DID_ERROR: u16 = u16::MAX;
pub const WM_INITDLG: u32 = 0x003b;
pub const WM_SUBSTITUTESTRING: u32 = 0x003c;
pub const WM_SETACCELTABLE: u32 = 0x0049;
pub const WM_QUERYACCELTABLE: u32 = 0x004a;
pub const WM_TRANSLATEACCEL: u32 = 0x004b;
pub const WM_BUTTON1DOWN: u32 = 0x0071;
pub const WM_CHAR: u32 = 0x007a;
pub const WM_QUERYDLGCODE: u32 = 0x003a;
pub const WM_MATCHMNEMONIC: u32 = 0x003d;
pub const KEY_STATE_BYTES: usize = 256;
pub const CURSOR_SOLID: u32 = 0;
pub const CURSOR_HALFTONE: u32 = 1;
pub const CURSOR_FRAME: u32 = 2;
pub const CURSOR_FLASH: u32 = 4;
pub const CURSOR_SETPOS: u32 = 0x8000;
const DEFAULT_QUEUE_SIZE: usize = 10;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CursorInfo {
    pub window: u32,
    pub position: Point,
    pub size: Point,
    pub flags: u32,
    pub clip: RectL,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Message {
    pub window: u32,
    pub id: u32,
    pub param1: u32,
    pub param2: u32,
    pub time: u32,
    pub x: i32,
    pub y: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct PostStamp {
    pub time: u32,
    pub x: i32,
    pub y: i32,
}

use dcpu32_gpi::{bitmap::Bitmap, metafile::Metafile, Rgb};

/// Caller-owned storage for a clipboard transfer.
#[repr(C)]
pub struct ClipboardBuffer<'a> {
    pub bytes: *mut u8,
    pub length: usize,
    lifetime: core::marker::PhantomData<&'a mut [u8]>,
}

impl<'a> ClipboardBuffer<'a> {
    pub fn new(bytes: &'a mut [u8]) -> Self {
        Self { bytes: bytes.as_mut_ptr(), length: bytes.len(), lifetime: core::marker::PhantomData }
    }
}

/// Source for the native WinSetClipbrdData entry point.
#[repr(C)]
pub enum ClipboardInput<'call, 'object> {
    Bytes { bytes: *const u8, length: usize },
    Bitmap { handle: &'call mut Option<Bitmap<'object>>, buffer: ClipboardBuffer<'call> },
    Metafile(&'call mut Option<Metafile<'object>>),
    Deferred,
}

/// Destination for the native WinQueryClipbrdData entry point.
#[repr(C)]
pub enum ClipboardOutput<'call, 'storage> {
    Size,
    Bytes(ClipboardBuffer<'call>),
    Bitmap {
        handle: &'call mut Option<Bitmap<'storage>>,
        buffer: ClipboardBuffer<'storage>,
        colors: &'storage mut [Rgb; 256],
    },
    Metafile { handle: &'call mut Option<Metafile<'storage>>, buffer: ClipboardBuffer<'storage> },
}

pub const CFI_OWNERFREE: u16 = 0x0001;
pub const CFI_OWNERDISPLAY: u16 = 0x0002;
pub const CFI_HANDLE: u16 = 0x0200;
pub const CFI_POINTER: u16 = 0x0400;
pub const WM_RENDERFMT: u16 = 0x0060;

pub const HMQ_CURRENT: u32 = 1;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct QueueInfo {
    pub size: u32,
    pub process: u32,
    pub thread: u32,
    pub capacity: u32,
    pub reserved: u32,
}

/// Open description that owns a session queue. The close port releases it on drop.
pub struct QueueLease {
    pub handle: u32,
    pub descriptor: i32,
    pub owner: (u32, u32),
    pub close: fn(u32, i32) -> Result<(), u32>,
}

impl Drop for QueueLease {
    fn drop(&mut self) {
        let _ = (self.close)(self.handle, self.descriptor);
    }
}

#[derive(Clone, Copy)]
enum QueueProc {
    Default,
    Callback(WindowProc),
    Disabled,
}

/// A presentation thread supplies its message storage. Handles belong to this context.
pub struct Thread<'a> {
    messages: &'a mut [Message],
    last_handle: u32,
    anchor: u32,
    last_error: Cell<u32>,
    error_details: error::ErrorDetails,
    queue: u32,
    queue_accelerator: u32,
    queue_proc: QueueProc,
    input_hooks: hooks::HookChain<MessageHook>,
    send_hooks: hooks::HookChain<SendMessageHook>,
    destroy_window_hooks: hooks::HookChain<DestroyWindowHook>,
    help_hooks: hooks::HookChain<HelpHook>,
    message_control_hooks: hooks::HookChain<MessageControlHook>,
    message_filters: hooks::HookChain<MessageHook>,
    capacity: usize,
    len: usize,
    last_message: PostStamp,
    in_send_message: bool,
    lease: Option<QueueLease>,
    clipboard: Option<QueueLease>,
    clipboard_render: Option<(u32, u16)>,
    windows: window::Windows,
    frame_position_save: Option<frame_position::FramePositionSave>,
    placement_paints: Option<frame_position::PlacementPaints>,
    window_resolver: Option<window::Resolver>,
}

impl<'a> Thread<'a> {
    pub fn new(messages: &'a mut [Message]) -> Self {
        Self {
            messages, last_handle: 0, anchor: 0, last_error: Cell::new(0),
            error_details: error::ErrorDetails::default(), queue: 0, queue_accelerator: 0,
            queue_proc: QueueProc::Default,
            input_hooks: hooks::HookChain::default(),
            send_hooks: hooks::HookChain::default(),
            destroy_window_hooks: hooks::HookChain::default(),
            help_hooks: hooks::HookChain::default(),
            message_control_hooks: hooks::HookChain::default(),
            message_filters: hooks::HookChain::default(),
            capacity: 0, len: 0, last_message: PostStamp::default(), in_send_message: false, lease: None,
            clipboard: None, clipboard_render: None,
            windows: window::Windows::new(), frame_position_save: None, placement_paints: None, window_resolver: None,
        }
    }

    fn next_handle(&mut self) -> Option<u32> {
        self.last_handle = self.last_handle.checked_add(1)?;
        Some(self.last_handle)
    }

    pub fn initialize(&mut self, _options: u32) -> u32 {
        // Build 4.99 ignores the reserved options.
        if self.anchor != 0 {
            return self.anchor;
        }
        let Some(anchor) = self.next_handle() else { return 0 };
        self.anchor = anchor;
        anchor
    }

    pub fn terminate(&self, _anchor: u32) -> bool {
        // Build 4.99 reports success and leaves the queue available to its thread.
        true
    }

    /// Replace the thread's error ID and return its previous value.
    pub fn set_last_error(&self, error: u32) -> u32 {
        self.last_error.replace(error)
    }

    /// Return and clear the thread's error ID.
    pub fn take_last_error(&self) -> u32 {
        self.set_last_error(0)
    }

    /// Record a PM failure for both the numeric and detailed error queries.
    pub fn record_error(&self, error: u32, messages: &'static [&'static core::ffi::CStr]) {
        self.set_last_error(error);
        self.error_details.record(error, messages);
    }

    pub fn error_info(&self) -> *mut ErrorInfo {
        self.error_details.get()
    }

    pub fn free_error_info(&self, info: *const ErrorInfo) -> bool {
        self.error_details.free(info)
    }

    pub fn anchor(&self) -> u32 {
        self.anchor
    }

    pub fn valid_anchor(&self, anchor: u32) -> bool {
        anchor != 0 && anchor == self.anchor
    }

    pub fn create_queue(&mut self, anchor: u32, count: i32) -> u32 {
        if !self.can_create_queue(anchor, count) {
            return 0;
        }
        let capacity = if count == 0 { DEFAULT_QUEUE_SIZE } else { count as usize };
        if capacity > self.messages.len() {
            return 0;
        }
        let Some(queue) = self.next_handle() else { return 0 };
        self.capacity = capacity;
        self.last_message = PostStamp::default();
        self.queue = queue;
        queue
    }

    pub fn can_create_queue(&self, anchor: u32, count: i32) -> bool {
        anchor != 0 && anchor == self.anchor && self.queue == 0 && (0..=i32::from(i16::MAX)).contains(&count)
    }

    pub fn bind_queue(&mut self, lease: QueueLease) -> u32 {
        if self.anchor == 0 || self.queue != 0 || lease.handle == 0 {
            return 0;
        }
        self.queue = lease.handle;
        self.lease = Some(lease);
        self.last_message = PostStamp::default();
        self.queue
    }

    pub fn clipboard_lease(&self, owner: (u32, u32)) -> Option<&QueueLease> {
        self.clipboard.as_ref().filter(|lease| lease.owner == owner)
    }

    pub fn clipboard_descriptor(&self, owner: (u32, u32)) -> Option<i32> {
        self.clipboard_lease(owner).map(|lease| lease.descriptor)
    }

    pub fn clipboard_render_window(&self, format: u16) -> Option<u32> {
        self.clipboard_render.filter(|&(_, requested)| requested == format).map(|(window, _)| window)
    }

    pub fn bind_clipboard(&mut self, lease: QueueLease) {
        self.clipboard = Some(lease);
    }

    pub fn take_clipboard(&mut self, owner: (u32, u32)) -> Option<QueueLease> {
        self.clipboard_descriptor(owner)?;
        self.clipboard.take()
    }

    pub fn descriptor(&self, anchor: u32, owner: (u32, u32)) -> Option<i32> {
        self.lease.as_ref().filter(|lease| anchor == self.anchor && owner == lease.owner)
            .map(|lease| lease.descriptor)
    }

    pub fn descriptor_by_queue(&self, queue: u32, owner: (u32, u32)) -> Option<i32> {
        self.lease.as_ref().filter(|lease| queue == self.queue && owner == lease.owner)
            .map(|lease| lease.descriptor)
    }

    pub fn current_queue(&self, owner: (u32, u32)) -> Option<u32> {
        self.lease.as_ref().filter(|lease| owner == lease.owner).map(|lease| lease.handle)
    }

    pub fn queue_accelerator(&self) -> u32 {
        self.queue_accelerator
    }

    pub fn set_queue_accelerator(&mut self, handle: u32) {
        self.queue_accelerator = handle;
    }

    pub fn set_queue_proc(&mut self, proc: Option<WindowProc>) {
        if !matches!(self.queue_proc, QueueProc::Disabled) {
            self.queue_proc = proc.map_or(QueueProc::Disabled, QueueProc::Callback);
        }
    }

    pub fn queue_proc(&self, default: WindowProc) -> Option<WindowProc> {
        match self.queue_proc {
            QueueProc::Default => Some(default),
            QueueProc::Callback(proc) => Some(proc),
            QueueProc::Disabled => None,
        }
    }

    pub fn destroy_queue(&mut self, queue: u32) -> bool {
        if queue == 0 || queue != self.queue {
            return false;
        }
        self.queue = 0;
        self.queue_accelerator = 0;
        self.queue_proc = QueueProc::Default;
        self.input_hooks.clear();
        self.send_hooks.clear();
        self.destroy_window_hooks.clear();
        self.help_hooks.clear();
        self.message_control_hooks.clear();
        self.message_filters.clear();
        self.len = 0;
        self.windows = window::Windows::new();
        self.lease = None;
        true
    }

    pub fn post(&mut self, queue: u32, id: u16, param1: u32, param2: u32, stamp: PostStamp) -> bool {
        if queue == 0 || queue != self.queue || self.len == self.capacity {
            return false;
        }
        self.messages[self.len] = Message {
            window: 0, id: u32::from(id), param1, param2, time: stamp.time, x: stamp.x, y: stamp.y,
        };
        self.len += 1;
        true
    }

    pub fn peek(&mut self, anchor: u32, window: u32, first: u16, last: u16, flags: u32) -> Option<Message> {
        if anchor == 0 || anchor != self.anchor || self.queue == 0 || window != 0 {
            return None;
        }
        let queue = self.queue;
        let flags = flags & PM_REMOVE;
        while self.queue == queue {
            let index = self.messages[..self.len].iter().position(|message| {
                let id = message.id as u16;
                match (first, last) {
                    (0, 0) => true,
                    (a, b) if a > b => id < b || id > a,
                    (a, b) => (a..=b).contains(&id),
                }
            })?;
            let mut message = self.messages[index];
            self.record_message(message);
            if flags == PM_REMOVE {
                self.messages.copy_within(index + 1..self.len, index);
                self.len -= 1;
            }
            if !self.call_message_hooks(MessageHookKind::Input, &mut message, flags) {
                return Some(message);
            }
        }
        None
    }

    pub fn last_message(&self, anchor: u32) -> Option<PostStamp> {
        (self.queue != 0 && anchor == self.anchor).then_some(self.last_message)
    }

    pub fn in_send_message(&self) -> bool {
        self.in_send_message
    }

    pub fn dispatch_sent(&mut self, hwnd: u32, id: u32, first: usize, second: usize) -> usize {
        let Some(proc) = self.window_proc(hwnd) else { return 0; };
        let render = if id == u32::from(WM_RENDERFMT) { Some((hwnd, first as u16)) } else { None };
        let previous_render = core::mem::replace(&mut self.clipboard_render, render);
        let result = self.call_sent_proc(proc, hwnd, id, first, second);
        self.clipboard_render = previous_render;
        result
    }

    pub fn call_sent_proc(&mut self, proc: WindowProc, target: u32, id: u32, first: usize, second: usize) -> usize {
        self.with_sent_context(|thread| proc(thread, target, id, first, second))
    }

    pub fn with_sent_context<T>(&mut self, call: impl FnOnce(&mut Self) -> T) -> T {
        let previous = core::mem::replace(&mut self.in_send_message, true);
        let result = call(self);
        self.in_send_message = previous;
        result
    }

    pub fn record_message(&mut self, message: Message) {
        self.last_message = PostStamp { time: message.time, x: message.x, y: message.y };
    }
}

/// Shared dispatch layout for the native DLL and its POSIX loader.
#[repr(C)]
pub struct QueueApi {
    pub initialize: extern "C" fn(&mut Thread<'_>, u32) -> u32,
    pub terminate: extern "C" fn(&mut Thread<'_>, u32) -> u32,
    pub create: extern "C" fn(&mut Thread<'_>, u32, i32) -> u32,
    pub destroy: extern "C" fn(&mut Thread<'_>, u32) -> u32,
    pub post: extern "C" fn(&mut Thread<'_>, u32, u16, u32, u32, &PostStamp) -> u32,
    pub peek: extern "C" fn(&mut Thread<'_>, u32, Option<&mut Message>, u32, u16, u16, u32) -> u32,
    pub query_pos: extern "C" fn(&Thread<'_>, u32, Option<&mut Point>) -> u32,
    pub query_time: extern "C" fn(&Thread<'_>, u32) -> u32,
    pub get: extern "C" fn(&mut Thread<'_>, u32, Option<&mut Message>, u32, u16, u16) -> u32,
    pub wait: extern "C" fn(&mut Thread<'_>, u32, u16, u16) -> u32,
    pub post_window: extern "C" fn(&mut Thread<'_>, u32, u16, u32, u32) -> u32,
    pub query_sys_value: extern "C" fn(u32, i16) -> i32,
    pub set_sys_value: extern "C" fn(u32, i16, i32) -> u32,
    pub set_capture: extern "C" fn(&Thread<'_>, u32, u32) -> u32,
    pub query_capture: extern "C" fn(&Thread<'_>, u32, u32) -> u32,
    pub set_sys_modal: extern "C" fn(&Thread<'_>, u32, u32) -> u32,
    pub query_sys_modal: extern "C" fn(&Thread<'_>, u32, u32) -> u32,
    pub query_sys_color: extern "C" fn(u32, i32, i32) -> i32,
    pub set_sys_colors: unsafe extern "C" fn(&mut Thread<'_>, u32, u32, u32, i32, usize, *const i32) -> u32,
    pub alarm: extern "C" fn(u32, u16) -> u32,
    pub get_phys_key_state: extern "C" fn(u32, i16) -> i16,
    pub get_key_state: extern "C" fn(&Thread<'_>, u32, i16) -> i16,
    pub set_keyboard_state_table: extern "C" fn(&Thread<'_>, u32, Option<&mut [u8; KEY_STATE_BYTES]>, u32) -> u32,
    pub query_desktop_window: extern "C" fn(&Thread<'_>, u32, u32) -> u32,
    pub query_object_window: extern "C" fn(u32) -> u32,
    pub register_class: unsafe extern "C" fn(&Thread<'_>, u32, *const u8, Option<WindowProc>, u32, u32) -> u32,
    pub create_window: unsafe extern "C" fn(&mut Thread<'_>, &CreateWindow) -> u32,
    pub destroy_window: extern "C" fn(&mut Thread<'_>, u32) -> u32,
    pub register_window_destroy: extern "C" fn(&Thread<'_>, u32, u32) -> u32,
    pub query_window_text_length: extern "C" fn(&mut Thread<'_>, u32) -> i16,
    pub subclass_window: extern "C" fn(u32, Option<WindowProc>) -> Option<WindowProc>,
    pub set_window_text: unsafe extern "C" fn(&mut Thread<'_>, u32, *const u8) -> u32,
    pub query_window_text: unsafe extern "C" fn(&mut Thread<'_>, u32, i16, *mut u8) -> i16,
    pub broadcast_message: extern "C" fn(&mut Thread<'_>, u32, u16, u32, u32, u16) -> u32,
    pub dispatch_message: extern "C" fn(&mut Thread<'_>, u32, Option<&Message>) -> usize,
    pub query_window_pos: extern "C" fn(&Thread<'_>, u32, Option<&mut WindowPos>) -> u32,
    pub query_class_info: unsafe extern "C" fn(&Thread<'_>, u32, *const u8, Option<&mut ClassInfo>) -> u32,
    pub send_window: extern "C" fn(&mut Thread<'_>, u32, u16, usize, usize) -> usize,
    pub start_timer: extern "C" fn(&Thread<'_>, u32, u32, u16, u32) -> u32,
    pub stop_timer: extern "C" fn(&Thread<'_>, u32, u32, u16) -> u32,
    pub set_window_pos: extern "C" fn(&mut Thread<'_>, &WindowPos) -> u32,
    pub show_window: extern "C" fn(&mut Thread<'_>, u32, u32) -> u32,
    pub is_window_visible: extern "C" fn(&Thread<'_>, u32) -> u32,
    pub query_window_rect: extern "C" fn(&Thread<'_>, u32, Option<&mut RectL>) -> u32,
    pub invalidate_rect: extern "C" fn(&mut Thread<'_>, u32, Option<&RectL>, u32) -> u32,
    pub invalidate_region: extern "C" fn(&mut Thread<'_>, u32, Option<&dcpu32_gpi::region::RegionHandle>, u32) -> u32,
    pub scroll_window: unsafe extern "C" fn(&mut Thread<'_>, &ScrollWindow) -> i16,
    pub validate_rect: extern "C" fn(&Thread<'_>, u32, Option<&RectL>, u32) -> u32,
    pub validate_region: extern "C" fn(&Thread<'_>, u32, Option<&dcpu32_gpi::region::RegionHandle>, u32) -> u32,
    pub query_update_rect: extern "C" fn(&Thread<'_>, u32, Option<&mut RectL>) -> u32,
    pub query_update_region: extern "C" fn(u32, Option<&dcpu32_gpi::region::RegionHandle>) -> i16,
    pub lock_vis_regions: extern "C" fn(&mut Thread<'_>, u32, u32) -> u32,
    pub lock_window_update: extern "C" fn(&mut Thread<'_>, u32, u32) -> u32,
    pub exclude_update_region: for<'a> extern "C" fn(Option<&mut dcpu32_gpi::Gpi<'a>>, u32, Option<&'a dcpu32_gpi::region::RegionHandle>) -> i16,
    pub update_window: extern "C" fn(&mut Thread<'_>, u32) -> u32,
    pub begin_paint: extern "C" fn(&Thread<'_>, u32, &mut Paint<'_, '_>, Option<&mut RectL>) -> u32,
    pub end_paint: extern "C" fn(&Thread<'_>, &mut Paint<'_, '_>) -> u32,
    pub is_window: extern "C" fn(&Thread<'_>, u32, u32) -> u32,
    pub is_child: extern "C" fn(&Thread<'_>, u32, u32) -> u32,
    pub window_from_point: extern "C" fn(&mut Thread<'_>, u32, Option<&Point>, u32, u32) -> u32,
    pub map_window_points: unsafe extern "C" fn(&Thread<'_>, u32, u32, *mut Point, i32) -> u32,
    pub lock_window: extern "C" fn(&Thread<'_>, u32, u32) -> u32,
    pub query_window_lock_count: extern "C" fn(&Thread<'_>, u32) -> u32,
    pub query_window: extern "C" fn(&Thread<'_>, u32, u16, u32) -> u32,
    pub window_from_id: extern "C" fn(&Thread<'_>, u32, u16) -> u32,
    pub begin_enum_windows: extern "C" fn(&Thread<'_>, u32) -> u32,
    pub get_next_window: extern "C" fn(&Thread<'_>, u32) -> u32,
    pub end_enum_windows: extern "C" fn(&Thread<'_>, u32) -> u32,
    pub mult_window_from_ids: unsafe extern "C" fn(&Thread<'_>, u32, *mut u32, u16, u16) -> u32,
    pub set_window_ushort: extern "C" fn(&Thread<'_>, u32, i16, u16) -> u32,
    pub query_window_ushort: extern "C" fn(&Thread<'_>, u32, i16) -> u16,
    pub set_window_ulong: extern "C" fn(&Thread<'_>, u32, i16, u32) -> u32,
    pub query_window_ulong: extern "C" fn(&Thread<'_>, u32, i16) -> u32,
    pub set_window_bits: extern "C" fn(&Thread<'_>, u32, i16, u32, u32) -> u32,
    pub query_class_name: unsafe extern "C" fn(&Thread<'_>, u32, i16, *mut u8) -> u32,
    pub query_window_process: extern "C" fn(&Thread<'_>, u32, Option<&mut u32>, Option<&mut u32>) -> u32,
    pub set_owner: extern "C" fn(&Thread<'_>, u32, u32) -> u32,
    pub is_window_enabled: extern "C" fn(&Thread<'_>, u32) -> u32,
    pub enable_window: extern "C" fn(&mut Thread<'_>, u32, u32) -> u32,
    pub enable_window_update: extern "C" fn(&Thread<'_>, u32, u32) -> u32,
    pub query_focus: extern "C" fn(&Thread<'_>, u32, u32) -> u32,
    pub set_focus: extern "C" fn(&mut Thread<'_>, u32, u32) -> u32,
    pub set_pointer_pos: extern "C" fn(&Thread<'_>, u32, i16, i16) -> u32,
    pub query_pointer_pos: extern "C" fn(&Thread<'_>, u32, Option<&mut Point>) -> u32,
    pub get_current_time: extern "C" fn(u32) -> u32,
    pub in_send_message: extern "C" fn(&Thread<'_>, u32) -> u32,
    pub query_queue_status: extern "C" fn(&Thread<'_>, u32) -> u32,
    pub fill_rect: extern "C" fn(Option<&mut dcpu32_gpi::Gpi<'_>>, Option<&RectL>, i32) -> u32,
    pub invert_rect: extern "C" fn(Option<&mut dcpu32_gpi::Gpi<'_>>, Option<&RectL>) -> u32,
    pub create_atom_table: extern "C" fn(u16, u16) -> u32,
    pub destroy_atom_table: extern "C" fn(u32) -> u32,
    pub add_atom: unsafe extern "C" fn(u32, *const u8) -> u16,
    pub find_atom: unsafe extern "C" fn(u32, *const u8) -> u16,
    pub delete_atom: extern "C" fn(u32, u16) -> u16,
    pub query_atom_usage: extern "C" fn(u32, u16) -> u16,
    pub query_atom_length: extern "C" fn(u32, u16) -> u16,
    pub query_atom_name: unsafe extern "C" fn(u32, u16, *mut u8, u16) -> u16,
    pub query_system_atom_table: extern "C" fn() -> u32,
    pub open_clipboard: extern "C" fn(&mut Thread<'_>, u32) -> u32,
    pub close_clipboard: extern "C" fn(&mut Thread<'_>, u32) -> u32,
    pub enum_clipboard_formats: extern "C" fn(&Thread<'_>, u32, u16) -> u16,
    pub query_clipboard_format_info: extern "C" fn(&Thread<'_>, u32, u16, Option<&mut u16>) -> u32,
    pub set_clipboard_owner: extern "C" fn(&Thread<'_>, u32, u32) -> u32,
    pub query_clipboard_owner: extern "C" fn(&Thread<'_>, u32, u32) -> u32,
    pub set_clipboard_data: unsafe extern "C" fn(&mut Thread<'_>, u32, &mut ClipboardInput<'_, '_>, u16, u16) -> u32,
    pub query_clipboard_data: unsafe extern "C" fn(&mut Thread<'_>, u32, u16, ClipboardOutput<'_, '_>) -> u32,
    pub empty_clipboard: extern "C" fn(&mut Thread<'_>, u32) -> u32,
    pub set_clipboard_viewer: extern "C" fn(&mut Thread<'_>, u32, u32) -> u32,
    pub enum_dialog_item: extern "C" fn(&Thread<'_>, u32, u32, u16, u32) -> u32,
    pub query_window_proc: extern "C" fn(u32) -> Option<WindowProc>,
    pub query_queue_info: unsafe extern "C" fn(&Thread<'_>, u32, *mut QueueInfo, u16) -> u32,
    pub set_mult_window_pos: unsafe extern "C" fn(&mut Thread<'_>, u32, *const WindowPos, u16) -> u32,
    pub set_parent: extern "C" fn(&Thread<'_>, u32, u32, u32) -> u32,
    pub query_clipboard_viewer: extern "C" fn(&Thread<'_>, u32, u32) -> u32,
    pub open_window_dc: extern "C" fn(u32, Option<&dcpu32_gpi::device::NativeDc<'_>>) -> *const (),
    pub query_window_dc: extern "C" fn(&Thread<'_>, u32) -> *const (),
    pub window_from_dc: extern "C" fn(&Thread<'_>, *const ()) -> u32,
    pub get_ps: extern "C" fn(u32, Option<&mut dcpu32_gpi::device::CachedWindowPs<'_>>) -> *mut (),
    pub release_ps: extern "C" fn(*const (), Option<&mut dcpu32_gpi::device::CachedWindowPs<'_>>) -> u32,
    pub get_clip_ps: extern "C" fn(u32, u32, u32, Option<&mut dcpu32_gpi::device::CachedWindowPs<'_>>) -> *mut (),
    pub get_screen_ps: extern "C" fn(u32, Option<&mut dcpu32_gpi::device::CachedWindowPs<'_>>) -> *mut (),
    pub create_cursor: extern "C" fn(&Thread<'_>, u32, &Point, &Point, u32, Option<&RectL>) -> u32,
    pub destroy_cursor: extern "C" fn(&Thread<'_>, u32) -> u32,
    pub show_cursor: extern "C" fn(&Thread<'_>, u32, u32) -> u32,
    pub query_cursor: extern "C" fn(u32, Option<&mut CursorInfo>) -> u32,
    pub calc_frame_rect: extern "C" fn(&mut Thread<'_>, u32, Option<&mut RectL>, u32) -> u32,
    pub format_frame: unsafe extern "C" fn(&Thread<'_>, u32, *const RectL, *mut WindowPos, u16, *mut RectL) -> i16,
    pub create_std_window: unsafe extern "C" fn(&mut Thread<'_>, &CreateStdWindow) -> u32,
    pub create_frame_controls: unsafe extern "C" fn(&mut Thread<'_>, u32, *const FrameCreateData, *const u8, u32) -> u32,
    pub set_active_window: extern "C" fn(&mut Thread<'_>, u32, u32) -> u32,
    pub query_active_window: extern "C" fn(&Thread<'_>, u32, u32) -> u32,
    pub is_thread_active: extern "C" fn(&Thread<'_>, u32) -> u32,
    pub def_window_proc: WindowProc,
    pub frame_window_proc: WindowProc,
    pub focus_change: extern "C" fn(&mut Thread<'_>, u32, u32, u16) -> u32,
    pub flash_window: extern "C" fn(&mut Thread<'_>, u32, u32) -> u32,
    pub get_max_position: extern "C" fn(&Thread<'_>, u32, Option<&mut WindowPos>) -> u32,
    pub get_min_position: extern "C" fn(&Thread<'_>, u32, Option<&mut WindowPos>, Option<&Point>) -> u32,
    pub create_pointer: extern "C" fn(u32, Option<&dcpu32_gpi::bitmap::Bitmap<'_>>, u32, i16, i16) -> u32,
    pub destroy_pointer: extern "C" fn(u32) -> u32,
    pub draw_pointer: extern "C" fn(Option<&mut dcpu32_gpi::Gpi<'_>>, i16, i16, u32, u32) -> u32,
    pub load_pointer: extern "C" fn(u32, i32, u16) -> u32,
    pub query_pointer_info: extern "C" fn(u32, Option<&mut PointerImage>) -> u32,
    pub query_sys_pointer: extern "C" fn(u32, i16, u32) -> u32,
    pub show_pointer: extern "C" fn(u32, u32) -> u32,
    pub set_pointer: extern "C" fn(u32, u32) -> u32,
    pub query_pointer: extern "C" fn(u32) -> u32,
    pub load_accel_table: extern "C" fn(&Thread<'_>, u32, i32, u16) -> u32,
    pub create_accel_table: unsafe extern "C" fn(&Thread<'_>, u32, *const u8) -> u32,
    pub destroy_accel_table: extern "C" fn(u32) -> u32,
    pub copy_accel_table: unsafe extern "C" fn(u32, *mut u8, u16) -> u16,
    pub translate_accel: extern "C" fn(&Thread<'_>, u32, u32, u32, Option<&mut Message>) -> u32,
    pub set_accel_table: extern "C" fn(&mut Thread<'_>, u32, u32, u32) -> u32,
    pub query_accel_table: extern "C" fn(&mut Thread<'_>, u32, u32) -> u32,
    pub load_string: unsafe extern "C" fn(&Thread<'_>, u32, i32, u16, i16, *mut u8) -> i16,
    pub load_message: unsafe extern "C" fn(&Thread<'_>, u32, i32, u16, i16, *mut u8) -> i16,
    pub substitute_strings: unsafe extern "C" fn(&mut Thread<'_>, u32, *const u8, i16, *mut u8) -> i16,
    pub set_last_error: extern "C" fn(&Thread<'_>, u32, u32) -> u32,
    pub get_last_error: extern "C" fn(&Thread<'_>, u32) -> u32,
    pub get_error_info: extern "C" fn(&Thread<'_>, u32) -> *mut ErrorInfo,
    pub free_error_info: extern "C" fn(&Thread<'_>, *const ErrorInfo) -> u32,
    pub create_dialog: unsafe extern "C" fn(&mut Thread<'_>, u32, u32, Option<WindowProc>, *const u8, usize, usize) -> u32,
    pub load_dialog: extern "C" fn(&mut Thread<'_>, u32, u32, Option<WindowProc>, i32, u16, usize) -> u32,
    pub process_dialog: extern "C" fn(&mut Thread<'_>, u32) -> u16,
    pub dialog_box: extern "C" fn(&mut Thread<'_>, u32, u32, Option<WindowProc>, i32, u16, usize) -> u16,
    pub dismiss_dialog: extern "C" fn(&mut Thread<'_>, u32, u16) -> u32,
    pub def_dialog: WindowProc,
    pub load_menu: extern "C" fn(&mut Thread<'_>, u32, i32, u16) -> u32,
    pub create_menu: unsafe extern "C" fn(&mut Thread<'_>, u32, *const u8, usize) -> u32,
    pub draw_bitmap: unsafe extern "C" fn(
        Option<&mut dcpu32_gpi::Gpi<'_>>, Option<&Bitmap<'_>>, Option<&RectL>, *const Point, i32, i32, u32,
    ) -> u32,
    pub load_bitmap: extern "C" fn(
        &Thread<'_>, Option<&dcpu32_gpi::Gpi<'_>>, i32, u16, i32, i32, &mut dcpu32_gpi::bitmap::LoadBitmap<'_, '_>,
    ) -> u32,
    pub get_sys_bitmap: extern "C" fn(u32, u16, &mut dcpu32_gpi::bitmap::LoadBitmap<'_, '_>) -> u32,
    pub draw_border: extern "C" fn(
        &Thread<'_>, Option<&mut dcpu32_gpi::Gpi<'_>>, Option<&RectL>, i32, i32, i32, i32, u32,
    ) -> u32,
    pub draw_text: unsafe extern "C" fn(
        &Thread<'_>, Option<&mut dcpu32_gpi::Gpi<'_>>, i32, *const u8, Option<&mut RectL>, i32, i32, u32,
    ) -> i32,
    pub track_rect: extern "C" fn(&mut Thread<'_>, u32, Option<&dcpu32_gpi::Gpi<'_>>, Option<&mut TrackInfo>) -> u32,
    pub show_track_rect: extern "C" fn(u32, u32) -> u32,
    pub set_hook: unsafe extern "C" fn(&mut Thread<'_>, u32, u32, i32, Option<HookProcedure>, u32) -> u32,
    pub release_hook: unsafe extern "C" fn(&mut Thread<'_>, u32, u32, i32, Option<HookProcedure>, u32) -> u32,
    pub call_msg_filter: extern "C" fn(&mut Thread<'_>, u32, Option<&mut Message>, u32) -> u32,
    pub message_box: unsafe extern "C" fn(&mut Thread<'_>, u32, u32, *const u8, *const u8, u32, u32) -> u32,
    pub call_help_hook: extern "C" fn(&mut Thread<'_>, i32, u32, u32, Option<&mut RectL>) -> u32,
    pub button_proc: WindowProc,
    pub static_proc: WindowProc,
    pub edit_proc: WindowProc,
    pub scrollbar_proc: WindowProc,
    pub titlebar_proc: WindowProc,
    pub size_border_proc: WindowProc,
    pub desktop_proc: WindowProc,
    pub message_box_proc: WindowProc,
    pub menu_proc: WindowProc,
    pub list_box_proc: WindowProc,
    pub icon_text_proc: WindowProc,
    pub query_process_cp: extern "C" fn() -> u32,
    pub set_cp: extern "C" fn(&Thread<'_>, u32, u32) -> u32,
    pub query_cp: extern "C" fn(&Thread<'_>, u32) -> u32,
    pub query_cp_list: unsafe extern "C" fn(&Thread<'_>, u32, u32, *mut u32) -> u32,
    pub cp_translate_string: unsafe extern "C" fn(&Thread<'_>, u32, u32, *const u8, u32, u32, *mut u8) -> u32,
    pub cp_translate_char: extern "C" fn(&Thread<'_>, u32, u32, u8, u32) -> u8,
    pub compare_strings: unsafe extern "C" fn(&Thread<'_>, u32, u32, u32, *const u8, *const u8, u32) -> u32,
    pub upper: unsafe extern "C" fn(&Thread<'_>, u32, u32, u32, *mut u8) -> u32,
    pub upper_char: extern "C" fn(&Thread<'_>, u32, u32, u32, u32) -> u32,
    pub next_char: unsafe extern "C" fn(&Thread<'_>, u32, u32, u32, *const u8) -> *const u8,
    pub prev_char: unsafe extern "C" fn(&Thread<'_>, u32, u32, u32, *const u8, *const u8) -> *const u8,
    pub enable_phys_input: extern "C" fn(&Thread<'_>, u32, u32) -> u32,
    pub is_phys_input_enabled: extern "C" fn(&Thread<'_>, u32) -> u32,
    pub set_msg_interest: extern "C" fn(&mut Thread<'_>, u32, u32, i32) -> u32,
    pub system_shutdown: extern "C" fn(&Thread<'_>, u32) -> u32,
    pub cancel_shutdown: extern "C" fn(&mut Thread<'_>, u32, u32) -> u32,
    pub queue_window_proc: WindowProc,
    pub send_queue_message: extern "C" fn(&mut Thread<'_>, u32, u16, u32, u32) -> usize,
    pub set_queue_proc: extern "C" fn(&mut Thread<'_>, u32, Option<WindowProc>) -> usize,
    pub def_queue_proc: WindowProc,
    pub engine_region: extern "C" fn(
        &mut dcpu32_gpi::Gpi<'_>, &mut dcpu32_gpi::pmgre::RegionOperation<'_>, u32,
    ) -> i32,
    pub engine_clip_edit: for<'a> extern "C" fn(&mut dcpu32_gpi::Gpi<'a>, &dcpu32_gpi::pmgre::ClipRegionEdit<'a>) -> i32,
    pub engine_clip_query: for<'a> extern "C" fn(&dcpu32_gpi::Gpi<'a>) -> Option<&'a dcpu32_gpi::region::RegionHandle>,
    pub engine_clip_select: for<'a> extern "C" fn(
        &mut dcpu32_gpi::Gpi<'a>, Option<&'a dcpu32_gpi::region::RegionHandle>,
    ) -> i32,
    pub engine_text: extern "C" fn(&mut dcpu32_gpi::Gpi<'_>, &mut EngineTextOperation<'_>) -> i32,
    pub engine_bitmap_create: extern "C" fn(&dcpu32_gpi::Gpi<'_>, u32, &mut dcpu32_gpi::pmgre::CreateBitmap<'_, '_>) -> i32,
    pub engine_bitmap_delete: extern "C" fn(&mut Option<dcpu32_gpi::bitmap::Bitmap<'_>>) -> i32,
    pub engine_bitmap_select: for<'a> extern "C" fn(
        &mut dcpu32_gpi::Gpi<'a>, &mut Option<dcpu32_gpi::bitmap::Bitmap<'a>>,
    ) -> i32,
    pub engine_bitmap_scans: extern "C" fn(
        &mut dcpu32_gpi::Gpi<'_>, Option<&mut dcpu32_gpi::bitmap::Bitmap<'_>>,
        u16, &mut dcpu32_gpi::pmgre::BitmapScans<'_>, u32,
    ) -> i32,
    pub engine_bitmap_parameters: extern "C" fn(
        Option<&dcpu32_gpi::bitmap::Bitmap<'_>>, &mut dcpu32_gpi::bitmap::BitmapInfo,
    ) -> i32,
    pub engine_blt: unsafe extern "C" fn(
        &mut dcpu32_gpi::Gpi<'_>, &mut dcpu32_gpi::pmgre::BlitSource<'_, '_>,
        *const dcpu32_gpi::Point, i32, i32, u32,
    ) -> i32,
    pub engine_visible_region: extern "C" fn(&mut dcpu32_gpi::Gpi<'_>, &mut Option<dcpu32_gpi::region::RegionHandle>) -> i32,
    pub engine_create_dc: for<'a> extern "C" fn(
        &mut dcpu32_gpi::device::NativeDevice<'a, '_>, &EngineString<'_>,
        Option<&dcpu32_gpi::device::NativeDc<'_>>, &mut dcpu32_gpi::device::DeviceOpen<'a>,
    ) -> *const (),
    pub engine_delete_dc: for<'a> extern "C" fn(
        &mut dcpu32_gpi::device::NativeDevice<'a, '_>, *const (), &mut Option<dcpu32_gpi::bitmap::Bitmap<'a>>,
    ) -> i32,
    pub engine_set_origin: extern "C" fn(&mut dcpu32_gpi::Gpi<'_>, &dcpu32_gpi::Point) -> i32,
    pub engine_query_origin: extern "C" fn(&dcpu32_gpi::Gpi<'_>, &mut dcpu32_gpi::Point),
    pub engine_fill_color: extern "C" fn(&mut dcpu32_gpi::Gpi<'_>, i32) -> i32,
    pub engine_fill_pattern: for<'a> extern "C" fn(
        &mut dcpu32_gpi::Gpi<'a>, Option<&'a dcpu32_gpi::bitmap::Bitmap<'a>>,
    ) -> i32,
    pub engine_set_pointer: extern "C" fn(Option<&dcpu32_gpi::bitmap::Bitmap<'_>>, Option<&dcpu32_gpi::Point>) -> i32,
    pub engine_take_bounds: extern "C" fn(&mut dcpu32_gpi::Gpi<'_>, &mut dcpu32_gpi::Rect) -> i32,
    pub create_heap: extern "C" fn(&HeapOptions, &mut Option<NativeHeap>) -> u32,
    pub destroy_heap: extern "C" fn(&mut Option<NativeHeap>) -> u32,
    pub available_heap_memory: extern "C" fn(Option<&mut NativeHeap>, u32) -> usize,
    pub allocate_heap_memory: extern "C" fn(Option<&mut NativeHeap>, usize) -> u32,
    pub resize_heap_memory: extern "C" fn(Option<&mut NativeHeap>, u32, usize, usize) -> u32,
    pub free_heap_memory: extern "C" fn(Option<&mut NativeHeap>, u32, usize) -> u32,
    pub lock_heap: extern "C" fn(Option<&mut NativeHeap>) -> *mut u8,
    pub msg_semaphore_wait: extern "C" fn(&mut Thread<'_>, &MsgSemaphoreWait<'_>, &mut u16) -> u32,
    pub translate_keyboard_message: extern "C" fn(
        &mut KeyboardTranslation, &KeyboardLayout<'_>, &KeyboardCharacterTable, &KeyboardComposition<'_>, &mut Message,
    ) -> u32,
    pub load_character_table: extern "C" fn(i32, u16, &mut Option<KeyboardCharacterTable>) -> i32,
    pub load_scan_table: extern "C" fn(i32, u16, u16, u16, &mut Option<KeyboardScanTable>) -> i32,
    pub set_scan_table: for<'a> extern "C" fn(
        &mut KeyboardLayout<'a>, u16, Option<&'a KeyboardScanTable>, &mut Option<&'a KeyboardScanTable>,
    ) -> i32,
    pub query_scan_table: for<'a> extern "C" fn(
        &KeyboardLayout<'a>, u16, &mut Option<&'a KeyboardScanTable>,
    ) -> i32,
    pub scan_id_from_virtual_key: extern "C" fn(&KeyboardLayout<'_>, u16) -> u16,
    pub fsr_semaphore_enter: unsafe extern "C" fn(*const FsrSemaphoreHandle) -> u32,
    pub fsr_semaphore_leave: unsafe extern "C" fn(*const FsrSemaphoreHandle) -> u32,
    pub fsr_semaphore_exit: unsafe extern "C" fn(*const FsrSemaphoreHandle) -> u32,
    pub fsr_semaphore_check: unsafe extern "C" fn(*const FsrSemaphoreHandle) -> u64,
    pub allocate_thread_registers: extern "C" fn(u16) -> u16,
    pub get_thread_register: extern "C" fn(u16) -> u32,
    pub set_thread_register: extern "C" fn(u16, u32) -> u32,
    pub save_window_pos: unsafe extern "C" fn(&mut Thread<'_>, u32, *const WindowPos, u16) -> u32,
    pub initialize_system: extern "C" fn() -> u32,
    pub switch_screen: extern "C" fn(u32) -> u32,
    pub query_hung_process: extern "C" fn(Option<&mut u32>, Option<&mut u32>) -> u32,
    pub lock_start_input: extern "C" fn(u32) -> u32,
    pub retain_module_handle: extern "C" fn(usize) -> u32,
    pub sync_start_program: extern "C" fn(&SyncProgram<'_>) -> u32,
    pub debug_break: extern "C" fn(),
    pub engine_process_control: extern "C" fn(&mut dcpu32_gpi::Gpi<'_>, u32, u32) -> i32,
}

#[repr(C)]
pub struct MsgSemaphoreWait<'a> {
    pub descriptors: &'a [i32],
    pub timeout_ms: i32,
}

#[repr(C)]
pub struct KeyboardComposition<'a> {
    pub dead_keys: &'a [KeyboardDeadKey<'a>],
}

#[repr(C)]
pub struct SyncProgram<'a> {
    pub path: &'a [u8],
    pub arguments: &'a [&'a [u8]],
    pub environment: &'a [&'a [u8]],
}

#[repr(C)]
pub struct EngineString<'a> {
    pub bytes: &'a [u8],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EngineFontAttributes {
    pub average_width: i32,
    pub maximum_increment: i32,
    pub baseline_extent: i32,
    pub maximum_ascender: i32,
    pub maximum_descender: i32,
    pub external_leading: i32,
}

pub enum EngineTextOperation<'a> {
    Draw(dcpu32_gpi::Point, &'a [u8]),
    SetColors(i32, i32),
    GetColors(&'a mut [i32; 2]),
    Extent(&'a [u8], &'a mut dcpu32_gpi::Point),
    FontAttributes(&'a mut EngineFontAttributes),
}

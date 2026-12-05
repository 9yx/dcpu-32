//! Process-local 32-bit Windows-style window and message services.
#![no_std]
#![forbid(unsafe_code)]

mod accelerators;
mod bitmap_resource;
mod button;
mod caret;
pub mod comm;
mod control_color;
mod credits;
mod cursors;
mod dialog;
mod dialog_template;
mod directory;
mod display_dc;
mod edit;
mod gray_string;
mod iconic;
mod icons;
mod listbox;
mod masked_image;
mod menu_bar;
mod menu_popup;
mod non_client_calc;
mod menus;
mod message_box;
mod messages;
mod modal_dialog;
pub mod oem_data;
pub mod pmwin;
mod oem_text;
mod paint;
mod properties;
pub mod rects;
pub mod utilities;
pub mod resources;
mod scroll;
mod scrollbar;
mod static_control;
mod system_colors;
mod system_menu;
mod system_metrics;
mod text_layout;
mod tiling;
mod window_move;
mod windows;

pub use accelerators::{load_accelerators, AcceleratorTable, KeyModifiers};
pub use button::{
    ButtonKind, ButtonSpec, BM_GETCHECK, BM_GETSTATE, BM_SETCHECK, BM_SETSTATE, BN_CLICKED,
    BN_DISABLE, BN_HILITE, BN_PAINT, BN_UNHILITE,
};
pub use caret::{CaretSessionUpdate, CaretShape};
pub use control_color::{ControlColor, PaintBrush};
pub use cursors::{CursorHandle, CursorOverlay, PointerPositions, PointerSession, IDC_WAIT};
/// Reserve local words and consume argument words for USER.300.
///
/// Both counts come from the OEM descriptor. The native words are 32-bit.
///
/// ```
/// use dcpu32_win_user::user_farframe;
///
/// let mut stack = [0];
/// let mut arguments = [70_000, 80_000, 90_000].as_slice();
/// let sum = user_farframe(0x0201, &mut stack, &mut arguments, |locals, args| {
///     locals[0] = args[0] + args[1];
///     locals[0]
/// }).unwrap();
/// assert_eq!(sum, 150_000);
/// assert_eq!(arguments, [90_000]);
/// ```
pub use dcpu32_gdi::gdi_farframe as user_farframe;
pub use dcpu32_gdi::{Point, Rect};
pub use dialog::{
    DialogSpec, DialogUnits, DLG_HASSETSEL, DLG_WANTALLKEYS, DLG_WANTARROWS, DLG_WANTTAB,
    DS_ABSALIGN, DWL_DLGPROC, DWL_MSGRESULT, DWL_USER, IDCANCEL, IDOK,
};
pub use dialog_template::{
    load_dialog_template, DialogControl, DialogControlClass, DialogTemplate,
};
pub use directory::{
    Directory, DirectoryEntry, DirectoryError, DirectoryWaitCursor, RewindableDirectory, DDL_ARCHIVE, DDL_DIRECTORY, DDL_DRIVES,
    DDL_EXCLUSIVE, DDL_HIDDEN, DDL_READONLY, DDL_SYSTEM,
};
pub use display_dc::ClassDcStyle;
pub use edit::{
    EditClipboard, EditSpec, ES_AUTOHSCROLL, ES_AUTOVSCROLL, ES_CENTER, ES_LEFT, ES_MULTILINE, ES_RIGHT, EM_CANUNDO, EM_FMTLINES, EM_LINELENGTH, EM_GETLINECOUNT, EM_LINEINDEX, EM_GETMODIFY, EM_GETSEL, EM_LIMITTEXT, EM_SETCOLOR, EM_SETFONT, EM_SETMODIFY, EM_SETSEL, EM_UNDO, EN_CHANGE,
    EN_ERRSPACE, EN_HSCROLL, EN_KILLFOCUS, EN_VSCROLL, EN_SETFOCUS, ES_NOHIDESEL, MAX_EDIT_BYTES,
};
pub use gray_string::{GrayString, GrayStringProc};
pub use iconic::ShowWindowMode;
pub use icons::{icon_size, IconHandle};
pub use listbox::*;
pub use menu_popup::vk_convert;
pub use menus::{
    menu_character_index,
    MenuAvailability, MenuBitmap, SharedMenuBitmap, MenuBreak, MenuChange, MenuHandle, MenuItem, MenuItemKind,
    MenuSelector, MF_BYPOSITION, MF_CHECKED, MF_DISABLED, MF_GRAYED, MF_HILITE, MF_MENUBARBREAK,
    MF_MENUBREAK,
};
pub use message_box::*;
pub use messages::*;
pub use modal_dialog::{DialogBoxError, SessionDialogOwner, SessionDialogOwnerState};
pub use oem_text::{
    fold_window_caption_byte, OemLeadBytes, FIND_WINDOW_TEXT_BUFFER_BYTES, INTEGER_ATOM_NAME_BYTES,
};
pub use paint::{NonClientPaintProc, Paint, PaintSession, UpdateOptions};
pub use properties::{PropertyKey, MAX_PROPERTIES, MAX_PROPERTY_NAME_BYTES};
pub use scroll::ScrollWindowSpec;
pub use scrollbar::{
    ScrollBarSpec, ScrollBarTarget, ScrollOrientation, SBM_GETPOS, SBM_SETPOS, SBM_SETRANGE,
    SB_BOTTOM, SB_ENDSCROLL, SB_LINEDOWN, SB_LINEUP, SB_PAGEDOWN, SB_PAGEUP, SB_THUMBPOSITION,
    SB_THUMBTRACK, SB_TOP, SBS_SIZEBOX,
};
pub use static_control::{StaticColor, StaticKind, StaticOutput, StaticSpec};
pub use system_colors::*;
pub use system_menu::{SystemMenuBitmap, SystemMenuCommand, SystemMenuEdit, SystemMenuEntry, SystemMenuOrder, SystemMenuPayload, SystemMenuTreeEdit, SYSTEM_MENU_MAX_ITEMS, SystemMenuItem, SystemMenuSession, SYSTEM_MENU_FLAG_COUNT, SYSTEM_MENU_LABEL_BYTES, SC_CLOSE, SC_ICON, SC_KEYMENU, SC_MOUSEMENU, SC_MOVE, SC_SIZE, SC_ZOOM};
pub use system_metrics::*;
pub use text_layout::{
    buffered_text_extent, buffered_text_out, draw_text, TextAlignment, TextFormat, TextVertical, DEFAULT_TAB_COLUMNS,
};
pub use tiling::TileColumn;
pub use utilities::mul_div;
pub use windows::{
    CS_CLASSDC, CS_DBLCLKS, CS_HREDRAW, CS_KEYCVTWINDOW, CS_OWNDC, CS_VREDRAW,
    CaptionHandle, Class, ClassLong, ClassMenuLoader, ClassRegistration, ClassSelector, WindowCreation, WindowSpec, WindowTextHandlers,
    GCL_MENUNAME, GCL_WNDPROC, GCW_CBCLSEXTRA, GCW_CBWNDEXTRA, GCW_HBRBACKGROUND,
    GCW_HCURSOR, GCW_HICON, GCW_HINSTANCE, GCW_STYLE, GWL_STYLE, GWL_WNDPROC, GWW_HINSTANCE, GWW_HWNDPARENT, GWW_HWNDTEXT, GWW_ID, MAX_EXTRA_BYTES,
    WindowLong, WS_BORDER, WS_CAPTION, WS_CHILD, WS_CLIPCHILDREN, WS_CLIPSIBLINGS, WS_DISABLED, WS_DLGFRAME, WS_GROUP, WS_HSCROLL, WS_ICONIC, WS_POPUP, WS_SIZEBOX, WS_SYSMENU,
    WS_TABSTOP, WS_VSCROLL,
};

use dcpu32_gdi::Region;

pub const MAX_WINDOWS: usize = 16;
pub const MAX_CLASSES: usize = 16;
pub const MAX_MESSAGE_QUEUE: usize = 64;
/// The CompuData OEM capacity for keyboard and mouse records.
pub const MAX_DEVICE_MESSAGE_QUEUE: usize = 30;
pub const MAX_TITLE_BYTES: usize = 96;
pub const MAX_WINDOW_CAPTION_BYTES: usize = FIND_WINDOW_TEXT_BUFFER_BYTES - 1;
const MAX_CLASS_NAME_BYTES: usize = 32;
pub const APPLICATION_TIMER_SLOTS: usize = 16;
pub const TIMER_SLOTS: usize = APPLICATION_TIMER_SLOTS + 2;
const GRAY_PATTERN: [u8; 8] = [0x55, 0xaa, 0x55, 0xaa, 0x55, 0xaa, 0x55, 0xaa];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(transparent)]
pub struct WindowHandle(u32);

impl WindowHandle {
    pub const DESKTOP: Self = Self(1);
    pub const BROADCAST: Self = Self(0xffff);

    pub const fn raw(self) -> u32 {
        self.0
    }
}

/// A window identity issued by the graphical session for a process.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SessionWindow {
    pub process: u32,
    pub id: u32,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum TopLevelGroup {
    Tiled = 0,
    Iconic = 1,
    Popup = 2,
    HiddenPopup = 3,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SessionTopLevelWindow {
    pub id: u32,
    pub group: TopLevelGroup,
    pub raise: bool,
    pub custom_text: bool,
    pub pointer_bounds: Option<Rect>,
    pub tile_origin: Option<Point>,
    class: Name<MAX_CLASS_NAME_BYTES>,
    caption: Name<MAX_TITLE_BYTES>,
}

impl SessionTopLevelWindow {
    const EMPTY: Self = Self {
        id: 0,
        group: TopLevelGroup::Tiled,
        raise: false,
        custom_text: false,
        pointer_bounds: None,
        tile_origin: None,
        class: Name::EMPTY,
        caption: Name::EMPTY,
    };

    pub fn class(&self) -> &[u8] {
        self.class.as_bytes()
    }

    pub fn caption(&self) -> &[u8] {
        self.caption.as_bytes()
    }
}

#[derive(Clone, Copy)]
pub enum SystemModalUpdate {
    Clear,
    Set,
    Activate,
    EnterDialog,
    /// Restore only if this window still owns modality. Return the resulting identity.
    LeaveDialog,
}

#[derive(Clone, Copy)]
pub struct PostedQueueSession {
    /// Publish capacity and local occupancy, or reserve the next local post.
    /// A reservation returns false while older records are pending import.
    pub publish: fn(capacity: u32, local: u32, reserve: bool) -> Result<bool, Error>,
    pub receive: fn(&mut User) -> Result<(), Error>,
}

#[derive(Clone, Copy)]
pub struct WindowSession {
    pub process: fn() -> Result<u32, Error>,
    pub acquire: fn(Option<SessionWindow>) -> Result<SessionWindow, Error>,
    pub publish_structural_parent: fn(SessionWindow, Option<SessionWindow>) -> Result<(), Error>,
    pub publish_popup_owner: fn(SessionWindow, Option<SessionWindow>) -> Result<(), Error>,
    pub publish_window_relation: fn(SessionWindow, Option<SessionWindow>, bool) -> Result<(), Error>,
    pub read_parent_client: fn(&mut User, SessionWindow) -> Result<Rect, Error>,
    pub notify_popup_owner_visibility: fn(SessionWindow, bool) -> Result<(), Error>,
    pub raise_child: fn(SessionWindow) -> Result<(), Error>,
    pub publish_client_bounds: fn(&[(SessionWindow, Rect)]) -> Result<(), Error>,
    pub publish_child_pointer_bounds: fn(&[(SessionWindow, Rect)]) -> Result<(), Error>,
    pub update_property_atom: fn(SessionWindow, &[u8], bool) -> Result<(), Error>,
    pub publish_classes: fn(&[&[u8]]) -> Result<u32, Error>,
    pub publish_top_level: fn(&[SessionTopLevelWindow]) -> Result<(), Error>,
    pub update_focus: fn(SessionWindow, bool) -> Result<Option<SessionWindow>, Error>,
    pub capture_owner: fn() -> Result<Option<SessionWindow>, Error>,
    /// Acquisition returns the displaced owner. Release returns the requester if it held capture.
    pub update_capture: fn(SessionWindow, bool) -> Result<Option<SessionWindow>, Error>,
    pub update_system_modal: fn(SessionWindow, SystemModalUpdate) -> Result<Option<SessionWindow>, Error>,
    pub caret_position: fn() -> Result<Point, Error>,
    /// False means the position changed before a compare-and-claim.
    pub update_caret: fn(SessionWindow, CaretSessionUpdate) -> Result<bool, Error>,
    pub send_broadcast: fn(&mut User, u32, u32, i32) -> Result<i32, Error>,
    pub send_size_box_command: fn(&mut User, SessionWindow, SessionWindow, u32, Point) -> Result<(), Error>,
    pub prepare_release: fn(&mut User, WindowHandle, SessionWindow) -> Result<(), Error>,
    /// Commit the local removal after the session accepts the release and before
    /// delivering any sent messages. Errors are returned only before commit.
    pub release: fn(Option<WindowRelease<'_>>, SessionWindow) -> Result<(), Error>,
}

pub struct WindowRelease<'a> {
    user: &'a mut User,
    refresh_system_modal: bool,
    commit: &'a mut dyn FnMut(&mut User),
}

impl<'a> WindowRelease<'a> {
    pub fn refresh_system_modal(&self) -> bool {
        self.refresh_system_modal
    }

    pub fn desktop(&mut self) -> Result<SessionWindow, Error> {
        self.user.session_window(WindowHandle::DESKTOP)
    }

    pub fn commit(self) -> &'a mut User {
        (self.commit)(self.user);
        self.user
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(transparent)]
pub struct ClassHandle(u32);

impl ClassHandle {
    pub const EDIT: Self = Self(u32::MAX);
    pub const BUTTON: Self = Self(u32::MAX - 1);
    pub const STATIC: Self = Self(u32::MAX - 2);
    pub const DIALOG: Self = Self(u32::MAX - 3);
    pub const LISTBOX: Self = Self(u32::MAX - 4);
    pub const SCROLLBAR: Self = Self(u32::MAX - 5);
    pub const MENU: Self = Self(u32::MAX - 6);
    pub const DESKTOP: Self = Self(u32::MAX - 7);
    pub const ICON_NAME: Self = Self(u32::MAX - 8);
}

pub type WindowProc = fn(&mut User, Message) -> i32;
pub type WindowProcOnDisplay = fn(&mut User, Message, &mut dcpu32_gdi::Gdi<'_>, dcpu32_gdi::DcHandle) -> i32;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    InvalidWindow,
    InvalidClass,
    InvalidMenu,
    InvalidResource,
    InvalidParameter,
    Unsupported,
    NameInUse,
    Capacity,
    WindowSession(u32),
    Graphics(dcpu32_gdi::Error),
}

impl From<dcpu32_gdi::Error> for Error {
    fn from(error: dcpu32_gdi::Error) -> Self {
        Self::Graphics(error)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Name<const N: usize> {
    bytes: [u8; N],
    len: usize,
}

impl<const N: usize> Name<N> {
    const EMPTY: Self = Self {
        bytes: [0; N],
        len: 0,
    };

    fn new(bytes: &[u8]) -> Result<Self, Error> {
        if bytes.len() > N || bytes.contains(&0) {
            return Err(Error::InvalidParameter);
        }
        let mut name = Self::EMPTY;
        name.bytes[..bytes.len()].copy_from_slice(bytes);
        name.len = bytes.len();
        Ok(name)
    }

    const fn literal(bytes: &[u8]) -> Self {
        assert!(bytes.len() <= N);
        let mut name = Self::EMPTY;
        while name.len < bytes.len() {
            name.bytes[name.len] = bytes[name.len];
            name.len += 1;
        }
        name
    }

    fn as_bytes(&self) -> &[u8] {
        &self.bytes[..self.len]
    }
}

#[derive(Clone, Copy)]
struct SessionParent {
    window: SessionWindow,
    client: Rect,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum StyleParent {
    Local(WindowHandle),
    Foreign(SessionWindow),
}

struct Window {
    handle: WindowHandle,
    session_window: Option<SessionWindow>,
    session_parent: Option<SessionParent>,
    track_client_bounds: bool,
    published_client_bounds: Option<Rect>,
    published_child_pointer_bounds: Rect,
    session_ready: bool,
    session_raise: bool,
    class: Option<ClassHandle>,
    has_own_dc: bool,
    instance: u32,
    procedure: WindowProc,
    procedure_on_display: Option<WindowProcOnDisplay>,
    system_class_procedure_overridden: bool,
    parent: WindowHandle,
    owner: Option<WindowHandle>,
    session_popup_owner: Option<SessionWindow>,
    dormant_style_parent: Option<StyleParent>,
    popup: bool,
    tiled: bool,
    icon_rect: Option<Rect>,
    last_icon_slot: u8,
    rect: Rect,
    frame_style: u32,
    style_metadata: u32,
    client_override: Option<Rect>,
    calculating_client: bool,
    caption: Option<CaptionHandle>,
    damage: Region,
    erase: bool,
    paint_session: Option<paint::ActivePaint>,
    visible: bool,
    enabled: bool,
    preparing_destroy: bool,
    destroying: bool,
    querying_icon_open: bool,
    notifying_visibility: bool,
    extra: windows::ExtraBytes,
    menu: Option<MenuHandle>,
    pending_menu_layout: Option<menu_bar::PendingMenuLayout>,
    notifying_menu_layout: bool,
    system_menu_enabled: bool,
    system_menu: Option<MenuHandle>,
    non_client_dirty: bool,
    non_client_painting: bool,
    non_client_active: bool,
    edit: Option<edit::Edit>,
    button: Option<button::Button>,
    static_kind: Option<StaticKind>,
    static_icon: Option<IconHandle>,
    scrollbar: Option<scrollbar::ScrollBar>,
    frame_scrollbars: [Option<scrollbar::ScrollBar>; 2],
    control_id: Option<u32>,
    dialog_tab: bool,
    dialog_group: bool,
    dialog: Option<dialog::Dialog>,
    message_box: Option<message_box::MessageBox>,
}

/// A desktop and message queue owned by one application. Device access is a
/// responsibility of the caller; this module can run without an OS.
pub struct User {
    windows: [Option<Window>; MAX_WINDOWS],
    captions: windows::Captions,
    edit_clipboard: Option<EditClipboard>,
    message_beep: Option<fn(u32)>,
    window_session: Option<WindowSession>,
    posted_queue_session: Option<PostedQueueSession>,
    posted_queue_owner: Option<u32>,
    session_popup_query: Option<fn(&mut User) -> Result<bool, Error>>,
    session_layout_counts: Option<fn(&mut User) -> Result<(u32, u32), Error>>,
    system_menu_session: Option<SystemMenuSession>,
    published_classes_for: Option<u32>,
    published_top_level: Option<(SessionWindow, windows::TopLevelSnapshot, [(Option<Rect>, Option<Point>); MAX_WINDOWS])>,
    sent_reply: Option<messages::SentReply>,
    session_hook_target: Option<SessionWindow>,
    message_filter_proc: Option<messages::MessageFilterProc>,
    hook_slots: [Option<messages::MessageFilterProc>; 5],
    order: [Option<WindowHandle>; MAX_WINDOWS],
    classes: [Option<windows::RegisteredClass>; MAX_CLASSES],
    builtin_classes: [windows::BuiltinClass; windows::BUILTIN_CLASS_COUNT],
    icons: [Option<masked_image::MaskedImage>; icons::MAX_ICONS],
    cursors: [Option<cursors::Cursor>; cursors::MAX_CURSORS],
    lists: [Option<listbox::ListBox>; MAX_WINDOWS],
    menus: menus::Menus,
    menu_popup: Option<menu_popup::Popup>,
    popup_metrics: Option<menu_popup::PopupMetrics>,
    popup_parents: [Option<menu_popup::PopupParent>; MAX_WINDOWS],
    icon_name_window: Option<WindowHandle>,
    untitled_icon_name: Name<MAX_TITLE_BYTES>,
    modals: [Option<modal_dialog::Modal>; MAX_WINDOWS],
    caret: caret::Caret,
    properties: [Option<properties::Property>; MAX_PROPERTIES],
    next_property: u64,
    display_dcs: [Option<display_dc::DisplayDc>; display_dc::MAX_COMMON_DCS],
    persistent_dcs: [Option<display_dc::PersistentDc>; MAX_WINDOWS + MAX_CLASSES],
    next_handle: u32,
    next_paint_session: u32,
    erase_request: Option<paint::EraseRequest>,
    non_client_paint_request: Option<paint::NonClientPaintRequest>,
    non_client_calc_request: Option<non_client_calc::NonClientCalcRequest>,
    window_creation: Option<windows::CreationRequest>,
    initializing_dialog: Option<WindowHandle>,
    preparing_client_layout: bool,
    queue: [Option<messages::QueuedMessage>; MAX_MESSAGE_QUEUE + MAX_DEVICE_MESSAGE_QUEUE],
    queue_len: usize,
    posted_queue_len: usize,
    queue_capacity: usize,
    // An application-targeted sample is raw until USER chooses its window.
    pending_pointer_motion: Option<Message>,
    app_initialized: bool,
    key_states: [u8; 256],
    control_scan: u32,
    keyboard_layout: Option<KeyboardLayout>,
    edit_input_yield: Option<fn(&mut Self) -> Result<(), Error>>,
    alt_scan: u32,
    oem_lead_bytes: OemLeadBytes,
    convert_window: Option<WindowHandle>,
    convert_window_height: i32,
    new_message: bool,
    display_redraw: bool,
    quit: Option<messages::PendingQuit>,
    last_message_time: u32,
    last_message_pos: Point,
    focus: Option<WindowHandle>,
    losing_focus: Option<WindowHandle>,
    focus_revision: u32,
    capture: Option<WindowHandle>,
    capture_mode: u32,
    window_move: Option<window_move::WindowMove>,
    active: Option<WindowHandle>,
    previous_active: Option<WindowHandle>,
    deactivating_for_focus: Option<WindowHandle>,
    credits_open: bool,
    credits_requested: bool,
    system_modal: Option<WindowHandle>,
    zoom: Option<iconic::Zoom>,
    icon_band_has_participated: bool,
    last_icon_band_height: i32,
    icon_band_resized: bool,
    cursor: cursors::CursorState,
    pointer_session: Option<cursors::PointerSession>,
    mouse_present: bool,
    mouse_buttons_swapped: bool,
    double_click_time: u32,
    mouse_click: Option<messages::MouseClick>,
    system_colors: [dcpu32_gdi::ColorRef; system_colors::COLOR_COUNT],
    control_color_request: Option<control_color::ColorRequest>,
    timers: [Option<Timer>; TIMER_SLOTS],
    timer_session: Option<messages::TimerSession>,
    now: u32,
    timer_now_us: u64,
    timer_resolution_us: u32,
    oem_timer_origin_tick: u64,
    oem_tick_count: u32,
    clock_anchored: bool,
    oem_layer_suspended: bool,
}

impl Drop for User {
    fn drop(&mut self) {
        self.release_session_timers();
        if let Some(session) = self.window_session {
            for identity in self.windows.iter().flatten().filter_map(|window| window.session_window) {
                let _ = (session.release)(None, identity);
            }
        }
    }
}

impl User {
    /// Install the application's best-effort MessageBeep output.
    pub const fn with_message_beep(mut self, beep: fn(u32)) -> Self {
        self.message_beep = Some(beep);
        self
    }

    pub const fn new(width: i32, height: i32) -> Self {
        Self::new_with_timer_resolution(width, height, 1_000)
    }

    /// Create a USER instance with the CompuData OEM system timer cadence.
    pub const fn new_with_oem_timing(width: i32, height: i32) -> Self {
        Self::new_with_timer_resolution(width, height, messages::OEM_TIMER_RESOLUTION_US)
    }

    const fn new_with_timer_resolution(width: i32, height: i32, timer_resolution_us: u32) -> Self {
        assert!(width > 0 && height > 0);
        let mut windows = [const { None }; MAX_WINDOWS];
        let desktop = WindowHandle::DESKTOP;
        windows[0] = Some(Window {
            handle: desktop,
            session_window: None,
            session_parent: None,
            track_client_bounds: false,
            published_client_bounds: None,
            published_child_pointer_bounds: Rect::new(0, 0, 0, 0),
            session_ready: false,
            session_raise: false,
            class: None,
            has_own_dc: false,
            instance: 0,
            procedure: Self::def_window_proc,
            procedure_on_display: None,
            system_class_procedure_overridden: false,
            parent: desktop,
            session_popup_owner: None,
            owner: None,
            dormant_style_parent: None,
            popup: false,
            tiled: false,
            icon_rect: None,
            last_icon_slot: 0,
            rect: Rect::new(0, 0, width, height),
            frame_style: 0,
            style_metadata: 0,
            client_override: None,
            calculating_client: false,
            caption: None,
            damage: Region::EMPTY,
            erase: false,
            paint_session: None,
            visible: true,
            enabled: true,
            preparing_destroy: false,
            destroying: false,
            querying_icon_open: false,
            notifying_visibility: false,
            extra: windows::ExtraBytes::EMPTY,
            menu: None,
            pending_menu_layout: None,
            notifying_menu_layout: false,
            system_menu_enabled: false,
            system_menu: None,
            non_client_dirty: false,
            non_client_painting: false,
            non_client_active: false,
            edit: None,
            button: None,
            static_kind: None,
            static_icon: None,
            scrollbar: None,
            frame_scrollbars: [None; 2],
            control_id: None,
            dialog_tab: false,
            dialog_group: false,
            dialog: None,
            message_box: None,
        });
        Self {
            windows,
            captions: windows::Captions::new(),
            edit_clipboard: None,
            message_beep: None,
            window_session: None,
            posted_queue_session: None,
            posted_queue_owner: None,
            session_popup_query: None,
            session_layout_counts: None,
            system_menu_session: None,
            published_classes_for: None,
            published_top_level: None,
            sent_reply: None,
            session_hook_target: None,
            message_filter_proc: None,
            hook_slots: [None; 5],
            order: [None; MAX_WINDOWS],
            classes: [None; MAX_CLASSES],
            builtin_classes: windows::BuiltinClass::DEFAULTS,
            icons: [None; icons::MAX_ICONS],
            cursors: [None; cursors::MAX_CURSORS],
            lists: [const { None }; MAX_WINDOWS],
            menus: menus::Menus::new(),
            menu_popup: None,
            popup_metrics: None,
            popup_parents: [const { None }; MAX_WINDOWS],
            icon_name_window: None,
            untitled_icon_name: Name::literal(b"Untitled"),
            modals: [None; MAX_WINDOWS],
            caret: caret::Caret::new(),
            properties: [None; MAX_PROPERTIES],
            next_property: 0,
            display_dcs: [None; display_dc::MAX_COMMON_DCS],
            persistent_dcs: [None; MAX_WINDOWS + MAX_CLASSES],
            next_handle: 2,
            next_paint_session: 1,
            erase_request: None,
            non_client_paint_request: None,
            non_client_calc_request: None,
            window_creation: None,
            initializing_dialog: None,
            preparing_client_layout: false,
            queue: [None; MAX_MESSAGE_QUEUE + MAX_DEVICE_MESSAGE_QUEUE],
            queue_len: 0,
            posted_queue_len: 0,
            queue_capacity: MAX_MESSAGE_QUEUE,
            pending_pointer_motion: None,
            app_initialized: false,
            key_states: [0; 256],
            control_scan: 0x80,
            keyboard_layout: None,
            edit_input_yield: None,
            alt_scan: 0x80,
            oem_lead_bytes: OemLeadBytes::SINGLE_BYTE,
            convert_window: None,
            convert_window_height: 0,
            new_message: false,
            display_redraw: false,
            quit: None,
            last_message_time: 0,
            last_message_pos: Point::new(0, 0),
            focus: None,
            losing_focus: None,
            focus_revision: 0,
            capture: None,
            capture_mode: 0,
            window_move: None,
            active: None,
            previous_active: None,
            deactivating_for_focus: None,
            credits_open: false,
            credits_requested: false,
            system_modal: None,
            zoom: None,
            icon_band_has_participated: false,
            last_icon_band_height: if height < iconic::ICON_HEIGHT { height } else { iconic::ICON_HEIGHT },
            icon_band_resized: false,
            cursor: cursors::CursorState::new(),
            pointer_session: None,
            mouse_present: false,
            mouse_buttons_swapped: false,
            double_click_time: messages::DEFAULT_DOUBLE_CLICK_TIME,
            mouse_click: None,
            system_colors: system_colors::OEM_COLORS,
            control_color_request: None,
            timers: [None; TIMER_SLOTS],
            timer_session: None,
            now: 0,
            timer_now_us: 0,
            timer_resolution_us,
            oem_timer_origin_tick: 0,
            oem_tick_count: 0,
            clock_anchored: false,
            oem_layer_suspended: false,
        }
    }

    fn window(&self, handle: WindowHandle) -> Result<&Window, Error> {
        self.windows
            .iter()
            .flatten()
            .find(|item| item.handle == handle)
            .ok_or(Error::InvalidWindow)
    }

    fn window_mut(&mut self, handle: WindowHandle) -> Result<&mut Window, Error> {
        self.windows
            .iter_mut()
            .flatten()
            .find(|item| item.handle == handle)
            .ok_or(Error::InvalidWindow)
    }
}

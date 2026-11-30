//! Process-local 32-bit Windows-style window and message services.
#![no_std]
#![forbid(unsafe_code)]

mod accelerators;
mod bitmap_resource;
mod button;
mod caret;
mod control_color;
mod cursors;
mod dialog;
mod dialog_template;
mod directory;
mod display_dc;
mod edit;
mod iconic;
mod icons;
mod listbox;
mod masked_image;
mod menu_bar;
mod menu_popup;
mod menus;
mod message_box;
mod messages;
mod modal_dialog;
mod paint;
mod properties;
pub mod rects;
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
pub use caret::CaretShape;
pub use control_color::ControlColor;
pub use cursors::{CursorHandle, CursorOverlay};
pub use dcpu32_gdi::{Point, Rect};
pub use dialog::{
    DialogSpec, DialogUnits, DLG_HASSETSEL, DLG_WANTALLKEYS, DLG_WANTARROWS, DLG_WANTTAB,
    IDCANCEL, IDOK,
};
pub use dialog_template::{
    load_dialog_template, DialogControl, DialogControlClass, DialogTemplate,
};
pub use directory::{
    Directory, DirectoryEntry, DirectoryError, DDL_DIRECTORY, DDL_EXCLUSIVE, DDL_HIDDEN,
    DDL_READONLY,
};
pub use display_dc::ClassDcStyle;
pub use edit::{
    EditSpec, EM_GETMODIFY, EM_GETSEL, EM_LIMITTEXT, EM_SETMODIFY, EM_SETSEL, EN_CHANGE,
    EN_ERRSPACE, EN_KILLFOCUS, EN_SETFOCUS, MAX_EDIT_BYTES,
};
pub use iconic::ShowWindowMode;
pub use icons::{icon_size, IconHandle};
pub use listbox::*;
pub use menus::{
    MenuAvailability, MenuChange, MenuHandle, MenuItem, MenuItemKind, MenuSelector,
};
pub use message_box::*;
pub use messages::*;
pub use modal_dialog::DialogBoxError;
pub use paint::{Paint, PaintSession};
pub use properties::{PropertyKey, MAX_PROPERTIES, MAX_PROPERTY_NAME_BYTES};
pub use scroll::ScrollWindowSpec;
pub use scrollbar::{
    ScrollBarSpec, ScrollBarTarget, ScrollOrientation, SBM_GETPOS, SBM_SETPOS, SBM_SETRANGE,
    SB_BOTTOM, SB_ENDSCROLL, SB_LINEDOWN, SB_LINEUP, SB_PAGEDOWN, SB_PAGEUP, SB_THUMBPOSITION,
    SB_THUMBTRACK, SB_TOP,
};
pub use static_control::{StaticColor, StaticKind, StaticSpec};
pub use system_colors::*;
pub use system_menu::{SC_CLOSE, SC_ICON, SC_MOUSEMENU, SC_MOVE, SC_SIZE, SC_ZOOM};
pub use system_metrics::*;
pub use text_layout::{
    draw_text, TextAlignment, TextFormat, TextVertical, DEFAULT_TAB_COLUMNS,
};
pub use tiling::TileColumn;
pub use windows::{
    Class, WindowSpec, WindowTextHandlers, GCW_CBCLSEXTRA, GCW_CBWNDEXTRA, GCW_HBRBACKGROUND,
    GCW_HCURSOR, GCW_HICON, GCW_STYLE, GWL_STYLE, GWW_HWNDPARENT, GWW_ID, MAX_EXTRA_BYTES,
    WS_BORDER, WS_CAPTION, WS_DLGFRAME, WS_HSCROLL, WS_SIZEBOX, WS_VSCROLL,
};

use dcpu32_gdi::Region;

pub const MAX_WINDOWS: usize = 16;
pub const MAX_CLASSES: usize = 16;
pub const MAX_MESSAGE_QUEUE: usize = 64;
pub const MAX_TITLE_BYTES: usize = 96;
const MAX_CLASS_NAME_BYTES: usize = 32;
const APPLICATION_TIMER_SLOTS: usize = 16;
const TIMER_SLOTS: usize = APPLICATION_TIMER_SLOTS + 2;
const GRAY_PATTERN: [u8; 8] = [0x55, 0xaa, 0x55, 0xaa, 0x55, 0xaa, 0x55, 0xaa];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(transparent)]
pub struct WindowHandle(u32);

impl WindowHandle {
    pub const DESKTOP: Self = Self(1);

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

#[derive(Clone, Copy)]
pub struct WindowSession {
    pub acquire: fn(Option<SessionWindow>) -> Result<SessionWindow, Error>,
    pub prepare_release: fn(&mut User, WindowHandle, SessionWindow) -> Result<(), Error>,
    pub release: fn(Option<&mut User>, SessionWindow) -> Result<(), Error>,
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
}

pub type WindowProc = fn(&mut User, Message) -> i32;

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

#[derive(Clone, Copy)]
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

struct Window {
    handle: WindowHandle,
    session_window: Option<SessionWindow>,
    class: Option<ClassHandle>,
    procedure: WindowProc,
    parent: WindowHandle,
    owner: Option<WindowHandle>,
    popup: bool,
    tiled: bool,
    icon_rect: Option<Rect>,
    rect: Rect,
    frame_style: u32,
    title: Name<MAX_TITLE_BYTES>,
    damage: Region,
    erase: bool,
    paint_session: Option<paint::ActivePaint>,
    visible: bool,
    enabled: bool,
    preparing_destroy: bool,
    destroying: bool,
    extra: windows::ExtraBytes,
    menu: Option<MenuHandle>,
    system_menu_enabled: bool,
    system_menu: Option<MenuHandle>,
    non_client_dirty: bool,
    non_client_active: bool,
    edit: Option<edit::Edit>,
    button: Option<button::Button>,
    static_kind: Option<StaticKind>,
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
    window_session: Option<WindowSession>,
    sent_reply: Option<messages::SentReply>,
    order: [Option<WindowHandle>; MAX_WINDOWS],
    classes: [Option<windows::RegisteredClass>; MAX_CLASSES],
    icons: [Option<masked_image::MaskedImage>; icons::MAX_ICONS],
    cursors: [Option<cursors::Cursor>; cursors::MAX_CURSORS],
    lists: [Option<listbox::ListBox>; MAX_WINDOWS],
    menus: menus::Menus,
    menu_popup: Option<menu_popup::Popup>,
    modals: [Option<modal_dialog::Modal>; MAX_WINDOWS],
    caret: caret::Caret,
    properties: [Option<properties::Property>; MAX_PROPERTIES],
    next_property: u64,
    display_dcs: [Option<display_dc::DisplayDc>; display_dc::MAX_COMMON_DCS],
    persistent_dcs: [Option<display_dc::PersistentDc>; MAX_WINDOWS + MAX_CLASSES],
    next_handle: u32,
    next_paint_session: u32,
    queue: [Option<Message>; MAX_MESSAGE_QUEUE],
    queue_len: usize,
    key_states: [u8; 256],
    new_message: bool,
    quit: Option<Message>,
    last_message_time: u32,
    last_message_pos: Point,
    focus: Option<WindowHandle>,
    capture: Option<WindowHandle>,
    window_move: Option<window_move::WindowMove>,
    active: Option<WindowHandle>,
    system_modal: Option<WindowHandle>,
    zoom: Option<iconic::Zoom>,
    cursor: cursors::CursorState,
    mouse_present: bool,
    mouse_buttons_swapped: bool,
    double_click_time: u32,
    mouse_click: Option<messages::MouseClick>,
    system_colors: [dcpu32_gdi::ColorRef; system_colors::COLOR_COUNT],
    control_color_request: Option<control_color::ColorRequest>,
    timers: [Option<Timer>; TIMER_SLOTS],
    now: u32,
    clock_anchored: bool,
}

impl Drop for User {
    fn drop(&mut self) {
        if let Some(session) = self.window_session {
            for identity in self.windows.iter().flatten().filter_map(|window| window.session_window) {
                let _ = (session.release)(None, identity);
            }
        }
    }
}

impl User {
    pub const fn new(width: i32, height: i32) -> Self {
        assert!(width > 0 && height > 0);
        let mut windows = [const { None }; MAX_WINDOWS];
        let desktop = WindowHandle::DESKTOP;
        windows[0] = Some(Window {
            handle: desktop,
            session_window: None,
            class: None,
            procedure: Self::def_window_proc,
            parent: desktop,
            owner: None,
            popup: false,
            tiled: false,
            icon_rect: None,
            rect: Rect::new(0, 0, width, height),
            frame_style: 0,
            title: Name::EMPTY,
            damage: Region::EMPTY,
            erase: false,
            paint_session: None,
            visible: true,
            enabled: true,
            preparing_destroy: false,
            destroying: false,
            extra: windows::ExtraBytes::DEFAULT_WINDOW,
            menu: None,
            system_menu_enabled: false,
            system_menu: None,
            non_client_dirty: false,
            non_client_active: false,
            edit: None,
            button: None,
            static_kind: None,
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
            window_session: None,
            sent_reply: None,
            order: [None; MAX_WINDOWS],
            classes: [None; MAX_CLASSES],
            icons: [None; icons::MAX_ICONS],
            cursors: [None; cursors::MAX_CURSORS],
            lists: [const { None }; MAX_WINDOWS],
            menus: menus::Menus::new(),
            menu_popup: None,
            modals: [None; MAX_WINDOWS],
            caret: caret::Caret::new(),
            properties: [None; MAX_PROPERTIES],
            next_property: 0,
            display_dcs: [None; display_dc::MAX_COMMON_DCS],
            persistent_dcs: [None; MAX_WINDOWS + MAX_CLASSES],
            next_handle: 2,
            next_paint_session: 1,
            queue: [None; MAX_MESSAGE_QUEUE],
            queue_len: 0,
            key_states: [0; 256],
            new_message: false,
            quit: None,
            last_message_time: 0,
            last_message_pos: Point::new(0, 0),
            focus: None,
            capture: None,
            window_move: None,
            active: None,
            system_modal: None,
            zoom: None,
            cursor: cursors::CursorState::new(),
            mouse_present: false,
            mouse_buttons_swapped: false,
            double_click_time: messages::DEFAULT_DOUBLE_CLICK_TIME,
            mouse_click: None,
            system_colors: system_colors::OEM_COLORS,
            control_color_request: None,
            timers: [None; TIMER_SLOTS],
            now: 0,
            clock_anchored: false,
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

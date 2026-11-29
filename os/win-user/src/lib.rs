//! Process-local 32-bit Windows-style window and message services.
#![no_std]
#![forbid(unsafe_code)]

mod accelerators;
mod button;
mod caret;
mod dialog;
mod dialog_template;
mod directory;
mod edit;
mod listbox;
mod menu_bar;
mod menu_popup;
mod menus;
mod messages;
mod modal_dialog;
mod paint;
pub mod rects;
pub mod resources;
mod scrollbar;
mod static_control;
mod system_menu;
mod text_layout;
mod windows;

pub use accelerators::{load_accelerators, AcceleratorTable, KeyModifiers};
pub use button::{
    ButtonKind, ButtonSpec, BM_GETCHECK, BM_GETSTATE, BM_SETCHECK, BM_SETSTATE, BN_CLICKED,
};
pub use caret::CaretShape;
pub use dcpu32_gdi::{Point, Rect};
pub use dialog::{
    DialogSpec, DialogUnits, DLG_HASSETSEL, DLG_WANTALLKEYS, DLG_WANTARROWS, DLG_WANTTAB, IDCANCEL,
    IDOK,
};
pub use dialog_template::{
    load_dialog_template, DialogControl, DialogControlClass, DialogTemplate,
};
pub use directory::{
    Directory, DirectoryEntry, DirectoryError, DDL_DIRECTORY, DDL_EXCLUSIVE, DDL_HIDDEN,
    DDL_READONLY,
};
pub use edit::{
    EditSpec, EM_GETMODIFY, EM_GETSEL, EM_LIMITTEXT, EM_SETMODIFY, EM_SETSEL, EN_CHANGE,
    EN_ERRSPACE, EN_KILLFOCUS, EN_SETFOCUS, MAX_EDIT_BYTES,
};
pub use listbox::*;
pub use menus::{MenuAvailability, MenuChange, MenuHandle, MenuItem, MenuItemKind, MenuSelector};
pub use messages::*;
pub use modal_dialog::DialogBoxError;
pub use paint::Paint;
pub use scrollbar::{
    ScrollBarSpec, ScrollOrientation, SBM_GETPOS, SBM_SETPOS, SBM_SETRANGE, SB_BOTTOM,
    SB_ENDSCROLL, SB_LINEDOWN, SB_LINEUP, SB_PAGEDOWN, SB_PAGEUP, SB_THUMBPOSITION, SB_THUMBTRACK,
    SB_TOP,
};
pub use static_control::{StaticColor, StaticKind, StaticSpec};
pub use system_menu::{SC_CLOSE, SC_ICON, SC_MOUSEMENU, SC_MOVE, SC_SIZE, SC_ZOOM};
pub use text_layout::{draw_text, TextAlignment, TextFormat, TextVertical};
pub use windows::{Class, WindowSpec};

use dcpu32_gdi::Region;

pub const MAX_WINDOWS: usize = 16;
pub const MAX_CLASSES: usize = 16;
pub const MAX_MESSAGE_QUEUE: usize = 64;
pub const MAX_TITLE_BYTES: usize = 96;
const MAX_CLASS_NAME_BYTES: usize = 32;
const MAX_TIMERS: usize = 16;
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
    class: Option<ClassHandle>,
    parent: WindowHandle,
    rect: Rect,
    title: Name<MAX_TITLE_BYTES>,
    damage: Region,
    erase: bool,
    visible: bool,
    enabled: bool,
    destroying: bool,
    data: u32,
    menu: Option<MenuHandle>,
    system_menu_enabled: bool,
    system_menu: Option<MenuHandle>,
    menu_dirty: bool,
    edit: Option<edit::Edit>,
    button: Option<button::Button>,
    static_kind: Option<StaticKind>,
    scrollbar: Option<scrollbar::ScrollBar>,
    control_id: Option<u32>,
    dialog_tab: bool,
    dialog_group: bool,
    dialog: Option<dialog::Dialog>,
}

/// A desktop and message queue owned by one application. Device access is a
/// responsibility of the caller; this module can run without an OS.
pub struct User {
    windows: [Option<Window>; MAX_WINDOWS],
    order: [Option<WindowHandle>; MAX_WINDOWS],
    classes: [Option<(Name<MAX_CLASS_NAME_BYTES>, Class)>; MAX_CLASSES],
    lists: [Option<listbox::ListBox>; MAX_WINDOWS],
    menus: menus::Menus,
    menu_popup: Option<menu_popup::Popup>,
    modals: [Option<modal_dialog::Modal>; MAX_WINDOWS],
    caret: caret::Caret,
    next_handle: u32,
    queue: [Option<Message>; MAX_MESSAGE_QUEUE],
    queue_len: usize,
    quit: Option<i32>,
    focus: Option<WindowHandle>,
    capture: Option<WindowHandle>,
    active: Option<WindowHandle>,
    cursor: Point,
    timers: [Option<Timer>; MAX_TIMERS],
    now: u32,
}

impl User {
    pub const fn new(width: i32, height: i32) -> Self {
        assert!(width > 0 && height > 0);
        let mut windows = [const { None }; MAX_WINDOWS];
        let desktop = WindowHandle::DESKTOP;
        windows[0] = Some(Window {
            handle: desktop,
            class: None,
            parent: desktop,
            rect: Rect::new(0, 0, width, height),
            title: Name::EMPTY,
            damage: Region::EMPTY,
            erase: false,
            visible: true,
            enabled: true,
            destroying: false,
            data: 0,
            menu: None,
            system_menu_enabled: false,
            system_menu: None,
            menu_dirty: false,
            edit: None,
            button: None,
            static_kind: None,
            scrollbar: None,
            control_id: None,
            dialog_tab: false,
            dialog_group: false,
            dialog: None,
        });
        Self {
            windows,
            order: [None; MAX_WINDOWS],
            classes: [None; MAX_CLASSES],
            lists: [const { None }; MAX_WINDOWS],
            menus: menus::Menus::new(),
            menu_popup: None,
            modals: [None; MAX_WINDOWS],
            caret: caret::Caret::new(),
            next_handle: 2,
            queue: [None; MAX_MESSAGE_QUEUE],
            queue_len: 0,
            quit: None,
            focus: None,
            capture: None,
            active: None,
            cursor: Point::new(0, 0),
            timers: [None; MAX_TIMERS],
            now: 0,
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

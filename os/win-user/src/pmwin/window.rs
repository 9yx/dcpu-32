extern crate alloc;

use alloc::vec::Vec;
use super::Thread;
use core::ffi::c_void;

pub const HWND_DESKTOP: u32 = 1;
pub const HWND_OBJECT: u32 = 2;
pub const HWND_TOP: u32 = 3;
pub const HWND_BOTTOM: u32 = 4;
pub const HWND_THREADCAPTURE: u32 = 5;
pub const DESKTOP_WINDOW: u32 = 0x7fff_fffe;
pub const WC_ICONTEXT: usize = 0xffff_7ffd;
pub const OBJECT_WINDOW: u32 = 0x7fff_fffd;
pub const QW_NEXT: u16 = 0;
pub const QW_PREV: u16 = 1;
pub const QW_TOP: u16 = 2;
pub const QW_BOTTOM: u16 = 3;
pub const QW_OWNER: u16 = 4;
pub const QW_PARENT: u16 = 5;
pub const QW_NEXTTOP: u16 = 6;
pub const QW_PREVTOP: u16 = 7;
pub const QW_FRAMEOWNER: u16 = 8;
pub const QWP_PFNWP: i16 = -3;
pub const WS_TABSTOP: u32 = 0x0002_0000;
pub const WM_CREATE: u32 = 1;
pub const WM_DESTROY: u32 = 2;
pub const WM_ENABLE: u32 = 4;
pub const WM_SHOW: u32 = 5;
pub const WM_MOVE: u32 = 6;
pub const WM_SIZE: u32 = 7;
pub const WM_ADJUSTWINDOWPOS: u32 = 8;
pub const WM_CALCVALIDRECTS: u32 = 9;
pub const WVR_ALIGNLEFT: u32 = 0x0001;
pub const WVR_ALIGNBOTTOM: u32 = 0x0002;
pub const WVR_ALIGNRIGHT: u32 = 0x0004;
pub const WVR_ALIGNTOP: u32 = 0x0008;
pub const WVR_REDRAW: u32 = 0x0010;
pub const WM_ACTIVATE: u32 = 0x000d;
pub const WM_SETFOCUS: u32 = 0x000f;
pub const WM_SETSELECTION: u32 = 0x0010;
pub const WM_FLASHWINDOW: u32 = 0x0040;
pub const WM_FORMATFRAME: u32 = 0x0041;
pub const WM_UPDATEFRAME: u32 = 0x0042;
pub const WM_FOCUSCHANGE: u32 = 0x0043;
pub const WM_MINMAXFRAME: u32 = 0x0046;
pub const WM_SETICON: u32 = 0x0047;
pub const WM_QUERYICON: u32 = 0x0048;
pub const WM_QUERYBORDERSIZE: u32 = 0x004d;
pub const FC_NOSETFOCUS: u16 = 0x0001;
pub const FC_NOLOSEFOCUS: u16 = 0x0002;
pub const FC_NOSETACTIVE: u16 = 0x0004;
pub const FC_NOLOSEACTIVE: u16 = 0x0008;
pub const FC_NOSETSELECTION: u16 = 0x0010;
pub const FC_NOLOSESELECTION: u16 = 0x0020;
pub const FC_NOBRINGTOTOP: u16 = 0x0040;
pub const FC_NOBRINGTOTOPFIRSTWINDOW: u16 = 0x0080;
pub const WM_WINDOWPOSCHANGED: u32 = 0x0051;
pub const WM_OWNERPOSCHANGE: u32 = 0x0052;
pub const WM_CALCFRAMERECT: u32 = 0x0053;
pub const WM_ADJUSTFRAMEPOS: u32 = 0x0056;
pub const WM_QUERYFRAMECTLCOUNT: u32 = 0x0059;
pub const SWP_SIZE: u32 = 1;
pub const SWP_MOVE: u32 = 2;
pub const SWP_ZORDER: u32 = 4;
pub const SWP_SHOW: u32 = 8;
pub const SWP_HIDE: u32 = 0x0010;
pub const SWP_NOREDRAW: u32 = 0x0020;
pub const SWP_NOADJUST: u32 = 0x0040;
pub const SWP_ACTIVATE: u32 = 0x0080;
pub const SWP_DEACTIVATE: u32 = 0x0100;
pub const SWP_MINIMIZE: u32 = 0x0400;
pub const SWP_MAXIMIZE: u32 = 0x0800;
pub const SWP_RESTORE: u32 = 0x1000;

pub type WindowProc = extern "C" fn(&mut Thread<'_>, u32, u32, usize, usize) -> usize;

/// Native WinScrollWindow arguments. Rectangles and the update region are optional.
#[repr(C)]
pub struct ScrollWindow {
    pub window: u32,
    pub dx: i32,
    pub dy: i32,
    pub area: *const super::RectL,
    pub clip: *const super::RectL,
    pub update_region: *const dcpu32_gpi::region::RegionHandle,
    pub update_bounds: *mut super::RectL,
    pub flags: u32,
}

pub const WM_SETWINDOWPARAMS: u32 = 0x000a;
pub const WM_QUERYWINDOWPARAMS: u32 = 0x000b;
pub const WPM_TEXT: u16 = 0x0001;
pub const WPM_CTLDATA: u16 = 0x0002;
pub const WPM_PRESPARAMS: u16 = 0x0004;
pub const WPM_CCHTEXT: u16 = 0x0008;
pub const WPM_CBCTLDATA: u16 = 0x0010;

/// Native WNDPARAMS for setting or querying parameters in a window procedure.
#[repr(C)]
#[derive(Default)]
pub struct WindowParams {
    pub status: u16,
    pub text_length: u16,
    pub text: *mut u8,
    pub presentation_bytes: u16,
    pub presentation: *mut c_void,
    pub control_bytes: u16,
    pub control: *mut c_void,
}


#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct ClassInfo {
    pub style: u32,
    pub proc: Option<WindowProc>,
    pub window_data: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct CreateWindow {
    pub presentation: *const c_void,
    pub control: *const c_void,
    pub id: u32,
    pub behind: u32,
    pub owner: u32,
    pub height: i32,
    pub width: i32,
    pub y: i32,
    pub x: i32,
    pub style: u32,
    pub text: *const u8,
    pub class: *const u8,
    pub parent: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WindowPos {
    pub flags: u32,
    pub height: i32,
    pub width: i32,
    pub y: i32,
    pub x: i32,
    pub behind: u32,
    pub window: u32,
    pub reserved: [u32; 2],
}

#[derive(Clone, Copy)]
struct Window {
    handle: u32,
    parent: u32,
    proc: WindowProc,
    position: WindowPos,
    class_style: u32,
    destroying: u32,
}

#[derive(Clone, Copy)]
pub struct WindowState {
    pub parent: u32,
    pub proc: WindowProc,
    pub position: WindowPos,
    pub class_style: u32,
}

pub type WindowStatePort = fn(u32, u32, Option<WindowPos>) -> Option<WindowState>;

#[derive(Clone, Copy)]
pub(super) enum Resolver {
    Procedure(fn(u32) -> Option<WindowProc>),
    State(WindowStatePort),
}

// Matches the shared session registry's limit per graphical session.
pub const WINDOW_CAPACITY: usize = 128;

// Allocate slots as windows are created so each PM thread can use a small stack.
pub(super) struct Windows(Vec<Option<Window>>);

impl Windows {
    pub const fn new() -> Self {
        Self(Vec::new())
    }

    fn find(&self, handle: u32) -> Option<&Window> {
        self.0.iter().flatten().find(|window| window.handle == handle)
    }

    fn find_mut(&mut self, handle: u32) -> Option<&mut Window> {
        self.0.iter_mut().flatten().find(|window| window.handle == handle)
    }

    fn contains(&self, root: u32, mut handle: u32) -> bool {
        while let Some(window) = self.find(handle) {
            if window.handle == root {
                return true;
            }
            handle = window.parent;
        }
        false
    }
}

impl Thread<'_> {
    pub fn window_child_allowed(&self, parent: u32) -> bool {
        matches!(parent, HWND_OBJECT | OBJECT_WINDOW | HWND_DESKTOP | DESKTOP_WINDOW)
            || self.window_proc(parent).is_some()
                && self.windows.find(parent).is_none_or(|window| window.destroying == 0)
    }

    pub fn remember_window(&mut self, handle: u32, parent: u32, proc: WindowProc, position: WindowPos, class_style: u32) -> bool {
        self.window_child_allowed(parent) && self.remember_confirmed_window(handle, parent, proc, position, class_style)
    }

    /// The window service has authorized the parent and registered the handle.
    pub fn remember_confirmed_window(
        &mut self, handle: u32, parent: u32, proc: WindowProc, position: WindowPos, class_style: u32,
    ) -> bool {
        if handle <= parent || self.windows.find(handle).is_some() { return false; }
        self.add_window(handle, WindowState { parent, proc, position, class_style })
    }

    fn add_window(&mut self, handle: u32, state: WindowState) -> bool {
        let slots = &mut self.windows.0;
        let WindowState { parent, proc, position, class_style } = state;
        let window = Some(Window { handle, parent, proc, position, class_style, destroying: 0 });
        if let Some(slot) = slots.iter_mut().find(|slot| slot.is_none()) {
            *slot = window;
            return true;
        }
        if slots.len() < WINDOW_CAPACITY {
            if slots.try_reserve(1).is_err() { return false; }
            slots.push(window);
            return true;
        }
        let Some(Resolver::State(resolve)) = self.window_resolver else { return false; };
        let Some(slot) = slots.iter_mut().find(|slot| {
            slot.is_some_and(|entry| entry.destroying == 0 && resolve(self.queue, entry.handle, None).is_none())
        }) else { return false; };
        *slot = window;
        true
    }

    pub fn bind_window_state(&mut self, resolve: WindowStatePort) {
        self.window_resolver = Some(Resolver::State(resolve));
    }

    pub fn resolve_window_procedures(&mut self, resolve: fn(u32) -> Option<WindowProc>) {
        self.window_resolver = Some(Resolver::Procedure(resolve));
    }

    fn window_state(&self, hwnd: u32) -> Option<WindowState> {
        if let Some(Resolver::State(resolve)) = self.window_resolver { return resolve(self.queue, hwnd, None); }
        let window = self.windows.find(hwnd)?;
        Some(WindowState { parent: window.parent, proc: window.proc, position: window.position, class_style: window.class_style })
    }

    pub fn window_proc(&self, hwnd: u32) -> Option<WindowProc> {
        let state = self.window_state(hwnd)?;
        match self.window_resolver {
            Some(Resolver::Procedure(resolve)) => resolve(hwnd),
            _ => Some(state.proc),
        }
    }

    pub fn window_position(&self, hwnd: u32) -> Option<WindowPos> {
        Some(self.window_state(hwnd)?.position)
    }

    pub fn window_class_style(&self, hwnd: u32) -> Option<u32> {
        Some(self.window_state(hwnd)?.class_style)
    }

    pub fn set_window_position(&mut self, hwnd: u32, position: WindowPos) -> bool {
        if let Some(Resolver::State(resolve)) = self.window_resolver {
            return resolve(self.queue, hwnd, Some(position)).is_some();
        }
        let Some(window) = self.windows.find_mut(hwnd) else { return false; };
        window.position = position;
        true
    }

    pub fn begin_window_destruction(&mut self, root: u32) -> bool {
        if self.windows.find(root).is_none() {
            return false;
        }
        let mut subtree = [false; WINDOW_CAPACITY];
        for (index, window) in self.windows.0.iter().enumerate() {
            if let Some(window) = window.filter(|window| self.windows.contains(root, window.handle)) {
                if window.destroying != 0 {
                    return false;
                }
                subtree[index] = true;
            }
        }
        for (slot, selected) in self.windows.0.iter_mut().zip(subtree) {
            if selected {
                slot.as_mut().unwrap().destroying = root;
            }
        }
        true
    }

    pub fn mark_window_destruction(&mut self, root: u32, scope: &[u32]) -> bool {
        if let Some(Resolver::State(resolve)) = self.window_resolver {
            for &hwnd in scope {
                if self.windows.find(hwnd).is_none() {
                    if let Some(state) = resolve(self.queue, hwnd, None) {
                        if !self.add_window(hwnd, state) { return false; }
                    }
                }
            }
        }
        if self.windows.find(root).is_none() {
            return false;
        }
        let selected = |handle| scope.contains(&handle);
        if self.windows.0.iter().flatten().any(|window| selected(window.handle) && window.destroying != 0) {
            return false;
        }
        for window in self.windows.0.iter_mut().flatten().filter(|window| selected(window.handle)) {
            window.destroying = root;
        }
        true
    }

    pub fn next_destroying_window(&self, root: u32, after: u32) -> Option<(u32, WindowProc)> {
        self.windows.0.iter().flatten()
            .filter(|window| window.destroying == root && window.handle > after)
            .filter_map(|window| Some((window.handle, self.window_proc(window.handle)?)))
            .min_by_key(|&(handle, _)| handle)
    }

    pub fn end_window_destruction(&mut self, root: u32, removed: bool) {
        for slot in &mut self.windows.0 {
            if let Some(window) = slot.as_mut().filter(|window| window.destroying == root) {
                if removed {
                    *slot = None;
                } else {
                    window.destroying = 0;
                }
            }
        }
    }
}
/// Initial control data supplied to WC_BUTTON at creation.
#[derive(Clone, Copy)]
#[repr(C, packed(2))]
pub struct ButtonControlData {
    pub size: u16,
    pub check_state: u16,
    pub highlight_state: u16,
    pub image: u32,
}

/// Drawing request delivered to the owner of a user button for the duration of BN_PAINT.
#[derive(Clone, Copy)]
#[repr(C)]
pub struct UserButton {
    pub window: u32,
    pub presentation_space: *mut (),
    pub state: u32,
    pub old_state: u32,
}

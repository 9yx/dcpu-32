use super::{ClassDcStyle, RegisteredClass, User, WindowHandle, WindowProc};
use crate::{ClassHandle, CursorHandle, Error, Message};

pub const MAX_EXTRA_BYTES: u32 = 64;

// Negative selectors from the Windows 1.01 SDK.
pub const GCW_HBRBACKGROUND: i32 = -10;
pub const GCW_HCURSOR: i32 = -12;
pub const GCW_HICON: i32 = -14;
pub const GCW_CBWNDEXTRA: i32 = -18;
pub const GCW_CBCLSEXTRA: i32 = -20;
pub const GCW_STYLE: i32 = -26;
pub const GWW_HWNDPARENT: i32 = -8;
pub const GWW_ID: i32 = -12;
pub const GWL_STYLE: i32 = -16;

const CS_DBLCLKS: u32 = 0x0008;
const CS_OWNDC: u32 = 0x0020;
const CS_CLASSDC: u32 = 0x0040;

pub(crate) const WS_POPUP: u32 = 0x8000_0000;
const WS_CHILD: u32 = 0x4000_0000;
const WS_ICONIC: u32 = 0x2000_0000;
pub(crate) const WS_VISIBLE: u32 = 0x1000_0000;
pub(crate) const WS_DISABLED: u32 = 0x0800_0000;
const WS_SYSMENU: u32 = 0x0008_0000;
pub(crate) const WS_GROUP: u32 = 0x0002_0000;
pub(crate) const WS_TABSTOP: u32 = 0x0001_0000;

#[derive(Clone, Copy)]
pub(crate) struct ExtraBytes {
    bytes: [u8; MAX_EXTRA_BYTES as usize],
    len: u32,
}

impl ExtraBytes {
    pub(crate) const DEFAULT_WINDOW: Self = Self {
        bytes: [0; MAX_EXTRA_BYTES as usize],
        len: 4,
    };
    const EMPTY: Self = Self {
        len: 0,
        ..Self::DEFAULT_WINDOW
    };

    pub(super) fn new(len: u32) -> Result<Self, Error> {
        if len > MAX_EXTRA_BYTES {
            return Err(Error::Capacity);
        }
        Ok(Self { len, ..Self::EMPTY })
    }

    pub(super) const fn len(&self) -> u32 {
        self.len
    }

    fn read(&self, index: i32) -> Result<u32, Error> {
        let start = self.offset(index)?;
        let bytes = self.bytes[start..start + 4].try_into().unwrap();
        Ok(u32::from_le_bytes(bytes))
    }

    fn replace(&mut self, index: i32, value: u32) -> Result<u32, Error> {
        let start = self.offset(index)?;
        let bytes: &mut [u8] = &mut self.bytes[start..start + 4];
        let old = u32::from_le_bytes(bytes.as_ref().try_into().unwrap());
        bytes.copy_from_slice(&value.to_le_bytes());
        Ok(old)
    }

    fn offset(&self, index: i32) -> Result<usize, Error> {
        let start = u32::try_from(index).map_err(|_| Error::Unsupported)?;
        if start + 4 > self.len {
            return Err(Error::InvalidParameter);
        }
        Ok(start as usize)
    }
}

impl User {
    /// Read a 32-bit window field or four little-endian extra bytes.
    pub fn get_window_word(&self, window: WindowHandle, index: i32) -> Result<u32, Error> {
        let node = self.window(window)?;
        match index {
            GWW_HWNDPARENT => Ok(self.get_parent(window)?.map_or(0, WindowHandle::raw)),
            GWW_ID => Ok(node.control_id.unwrap_or(0)),
            _ => node.extra.read(index),
        }
    }

    pub fn set_window_word(
        &mut self,
        window: WindowHandle,
        index: i32,
        value: u32,
    ) -> Result<u32, Error> {
        let node = self.window_mut(window)?;
        if index == GWW_ID {
            if node.parent == WindowHandle::DESKTOP {
                return Err(Error::InvalidParameter);
            }
            return Ok(node.control_id.replace(value).unwrap_or(0));
        }
        node.extra.replace(index, value)
    }

    /// Report the current native window styles or read four extra bytes.
    /// Use `get_window_procedure` for the typed GWL_WNDPROC selector.
    pub fn get_window_long(&self, window: WindowHandle, index: i32) -> Result<u32, Error> {
        let node = self.window(window)?;
        if index != GWL_STYLE {
            return node.extra.read(index);
        }
        let flags = [
            (node.popup, WS_POPUP),
            (node.parent != WindowHandle::DESKTOP, WS_CHILD),
            (node.icon_rect.is_some(), WS_ICONIC),
            (node.visible, WS_VISIBLE),
            (!node.enabled, WS_DISABLED),
            (node.system_menu_enabled, WS_SYSMENU),
            (node.dialog_group, WS_GROUP),
            (node.dialog_tab, WS_TABSTOP),
        ];
        Ok(flags.into_iter().fold(
            node.frame_style,
            |style, (set, flag)| {
                if set {
                    style | flag
                } else {
                    style
                }
            },
        ))
    }

    pub fn set_window_long(
        &mut self,
        window: WindowHandle,
        index: i32,
        value: u32,
    ) -> Result<u32, Error> {
        if index == GWL_STYLE {
            let old = self.get_window_long(window, index)?;
            if (old ^ value) & !super::FRAME_STYLES != 0 {
                return Err(Error::Unsupported);
            }
            self.set_window_frame(window, value & super::FRAME_STYLES)?;
            return Ok(old);
        }
        self.window_mut(window)?.extra.replace(index, value)
    }

    /// The default window data slot aliases the first four extra bytes.
    pub fn window_data(&self, window: WindowHandle) -> Result<u32, Error> {
        self.get_window_long(window, 0)
    }

    pub fn set_window_data(&mut self, window: WindowHandle, value: u32) -> Result<u32, Error> {
        self.set_window_long(window, 0, value)
    }

    pub fn get_class_word(&self, window: WindowHandle, index: i32) -> Result<u32, Error> {
        let handle = self.window_class(window)?;
        let class = self
            .classes
            .get(handle.0 as usize - 1)
            .and_then(Option::as_ref);
        match index {
            GCW_HBRBACKGROUND => Ok(self
                .class_background_brush(window)
                .map_or(0, |brush| brush.raw())),
            GCW_HICON => Ok(class
                .and_then(|entry| entry.icon)
                .map_or(0, crate::IconHandle::raw)),
            GCW_HCURSOR => Ok(class
                .and_then(|entry| entry.cursor)
                .map_or(0, CursorHandle::raw)),
            GCW_CBWNDEXTRA => {
                Ok(class.map_or(ExtraBytes::DEFAULT_WINDOW.len(), |c| c.window_extra_bytes))
            }
            GCW_CBCLSEXTRA => Ok(class.map_or(0, |c| c.extra.len())),
            GCW_STYLE => Ok(class.map_or(0, class_style) | builtin_class_style(handle)),
            _ => class.map_or(&ExtraBytes::EMPTY, |c| &c.extra).read(index),
        }
    }

    pub fn set_class_word(
        &mut self,
        window: WindowHandle,
        index: i32,
        value: u32,
    ) -> Result<u32, Error> {
        let handle = self.window_class(window)?;
        if index == GCW_HCURSOR {
            let selected = (value != 0).then_some(CursorHandle::from_raw(value));
            return Ok(self
                .set_class_cursor(handle, selected)?
                .map_or(0, CursorHandle::raw));
        }
        let class = self.application_class_mut(handle)?;
        if index == GCW_STYLE {
            let old = class_style(class);
            if (old ^ value) & !CS_DBLCLKS != 0 {
                return Err(Error::Unsupported);
            }
            class.double_clicks = value & CS_DBLCLKS != 0;
            return Ok(old);
        }
        class.extra.replace(index, value)
    }

    /// Read class extra bytes. Use `get_class_procedure` for GCL_WNDPROC.
    pub fn get_class_long(&self, window: WindowHandle, index: i32) -> Result<u32, Error> {
        let handle = self.window_class(window)?;
        self.classes
            .get(handle.0 as usize - 1)
            .and_then(Option::as_ref)
            .map_or(&ExtraBytes::EMPTY, |class| &class.extra)
            .read(index)
    }

    pub fn set_class_long(
        &mut self,
        window: WindowHandle,
        index: i32,
        value: u32,
    ) -> Result<u32, Error> {
        let handle = self.window_class(window)?;
        self.application_class_mut(handle)?
            .extra
            .replace(index, value)
    }

    /// The procedure copied from the class at creation, or its replacement.
    pub fn get_window_procedure(&self, window: WindowHandle) -> Result<WindowProc, Error> {
        Ok(self.window(window)?.procedure)
    }

    pub fn set_window_procedure(
        &mut self,
        window: WindowHandle,
        procedure: WindowProc,
    ) -> Result<WindowProc, Error> {
        self.window_class(window)?;
        Ok(core::mem::replace(
            &mut self.window_mut(window)?.procedure,
            procedure,
        ))
    }

    pub fn get_class_procedure(&self, window: WindowHandle) -> Result<WindowProc, Error> {
        Ok(self.class(self.window_class(window)?)?.1.procedure)
    }

    /// Update the class procedure inherited by windows created later.
    pub fn set_class_procedure(
        &mut self,
        window: WindowHandle,
        procedure: WindowProc,
    ) -> Result<WindowProc, Error> {
        let handle = self.window_class(window)?;
        let class = self.application_class_mut(handle)?;
        Ok(core::mem::replace(
            &mut class.definition.1.procedure,
            procedure,
        ))
    }

    pub fn call_window_proc(&mut self, procedure: WindowProc, message: Message) -> i32 {
        procedure(self, message)
    }

    fn window_class(&self, window: WindowHandle) -> Result<ClassHandle, Error> {
        self.window(window)?.class.ok_or(Error::InvalidClass)
    }

    pub(super) fn application_class_mut(
        &mut self,
        class: ClassHandle,
    ) -> Result<&mut RegisteredClass, Error> {
        self.classes
            .get_mut(class.0 as usize - 1)
            .and_then(Option::as_mut)
            .ok_or(Error::InvalidClass)
    }
}

fn class_style(class: &RegisteredClass) -> u32 {
    let dc = match class.dc_style {
        ClassDcStyle::Common => 0,
        ClassDcStyle::Own => CS_OWNDC,
        ClassDcStyle::Class => CS_CLASSDC,
    };
    dc | if class.double_clicks { CS_DBLCLKS } else { 0 }
}

fn builtin_class_style(class: ClassHandle) -> u32 {
    if matches!(class, ClassHandle::LISTBOX | ClassHandle::SCROLLBAR) {
        CS_DBLCLKS
    } else {
        0
    }
}

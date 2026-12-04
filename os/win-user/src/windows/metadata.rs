use super::{Class, ClassBackground, ClassDcStyle, RegisteredClass, User, WindowHandle, WindowProc};
use crate::{
    resources::ResourceId,
    ClassHandle, CursorHandle, Error, IconHandle, Message, Point, Window, WindowProcOnDisplay,
    DWL_DLGPROC, DWL_MSGRESULT, DWL_USER,
};

pub const MAX_EXTRA_BYTES: u32 = 64;

// Negative selectors from the Windows 1.01 SDK.
pub const GCL_MENUNAME: i32 = -8;
pub const GCW_HBRBACKGROUND: i32 = -10;
pub const GCW_HCURSOR: i32 = -12;
pub const GCW_HICON: i32 = -14;
pub const GCW_HINSTANCE: i32 = -16;
pub const GCW_CBWNDEXTRA: i32 = -18;
pub const GCW_CBCLSEXTRA: i32 = -20;
pub const GCL_WNDPROC: i32 = -24;
pub const GCW_STYLE: i32 = -26;
pub const GWW_HWNDPARENT: i32 = -8;
pub const GWW_HWNDTEXT: i32 = -10;
pub const GWW_HINSTANCE: i32 = -6;
pub const GWW_ID: i32 = -12;
pub const GWL_STYLE: i32 = -16;
pub const GWL_WNDPROC: i32 = -4;

pub const CS_VREDRAW: u32 = 0x0001;
pub const CS_HREDRAW: u32 = 0x0002;
pub const CS_KEYCVTWINDOW: u32 = 0x0004;
pub const CS_DBLCLKS: u32 = 0x0008;
pub const CS_OWNDC: u32 = 0x0020;
pub const CS_CLASSDC: u32 = 0x0040;

pub const WS_POPUP: u32 = 0x8000_0000;

/// A class field read by its SDK index. Procedures and resource names use
/// native types because they can contain process-local references.
#[derive(Clone, Copy, Debug)]
pub enum ClassLong<'a> {
    Scalar(u32),
    MenuName(Option<ResourceId<'a>>),
    Procedure(WindowProc),
}
/// A window field read by its SDK index.
#[derive(Clone, Copy, Debug)]
pub enum WindowLong {
    Scalar(u32),
    Procedure(WindowProc),
    DialogProcedure(Option<WindowProc>),
}

pub const WS_CHILD: u32 = 0x4000_0000;
pub const WS_ICONIC: u32 = 0x2000_0000;
pub(crate) const WS_VISIBLE: u32 = 0x1000_0000;
pub const WS_DISABLED: u32 = 0x0800_0000;
pub const WS_CLIPSIBLINGS: u32 = 0x0400_0000;
pub const WS_CLIPCHILDREN: u32 = 0x0200_0000;
pub const WS_SYSMENU: u32 = 0x0008_0000;
pub const WS_GROUP: u32 = 0x0002_0000;
pub const WS_TABSTOP: u32 = 0x0001_0000;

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
    pub(crate) const EMPTY: Self = Self {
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

    fn resize(&mut self, len: u32) -> Result<u32, Error> {
        if len > MAX_EXTRA_BYTES {
            return Err(Error::Capacity);
        }
        let previous = core::mem::replace(&mut self.len, len);
        if len < previous {
            self.bytes[len as usize..previous as usize].fill(0);
        }
        Ok(previous)
    }

    pub(crate) fn reserve_dialog_user_data(&mut self) {
        self.len = self.len.max(4);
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

impl Window {
    fn set_style_metadata(&mut self, value: u32, mask: u32) {
        self.style_metadata = (self.style_metadata & !mask) | (value & mask);
        self.dialog_tab = value & WS_TABSTOP != 0;
        self.dialog_group = value & WS_GROUP != 0;
        self.system_menu_enabled = value & WS_SYSMENU != 0;
    }

    fn read_extra(&self, index: i32) -> Result<u32, Error> {
        if let Some(dialog) = &self.dialog {
            match index {
                DWL_MSGRESULT => return Ok(dialog.message_result as u32),
                DWL_DLGPROC => return Err(Error::Unsupported),
                DWL_USER => return self.extra.read(0),
                _ => {}
            }
        }
        self.extra.read(index)
    }

    fn replace_extra(&mut self, index: i32, value: u32) -> Result<u32, Error> {
        if let Some(dialog) = &mut self.dialog {
            match index {
                DWL_MSGRESULT => {
                    return Ok(core::mem::replace(&mut dialog.message_result, value as i32) as u32);
                }
                DWL_DLGPROC => return Err(Error::Unsupported),
                DWL_USER => return self.extra.replace(0, value),
                _ => {}
            }
        }
        self.extra.replace(index, value)
    }
}

impl User {
    /// Read a 32-bit window field or four little-endian extra bytes.
    pub fn get_window_word(&self, window: WindowHandle, index: i32) -> Result<u32, Error> {
        self.get_window_long(window, index)
    }

    pub fn set_window_word(
        &mut self,
        window: WindowHandle,
        index: i32,
        value: u32,
    ) -> Result<u32, Error> {
        self.set_window_long(window, index, value)
    }

    /// Read a native window field or four extra bytes.
    /// Use `get_window_procedure` and `get_dialog_procedure` for the typed selectors.
    pub fn get_window_long(&self, window: WindowHandle, index: i32) -> Result<u32, Error> {
        let node = self.window(window)?;
        match index {
            GWW_HWNDPARENT => return Ok(self.get_parent(window)?.map_or(0, WindowHandle::raw)),
            GWW_HWNDTEXT => return Ok(node.caption.map_or(0, super::CaptionHandle::raw)),
            GWW_ID => return Ok(node.control_id.unwrap_or(0)),
            GWW_HINSTANCE => return Ok(node.instance),
            GWL_STYLE => {}
            _ => return node.read_extra(index),
        }
        let flags = [
            (node.popup, WS_POPUP),
            (node.is_child_window(), WS_CHILD),
            (node.visible, WS_VISIBLE),
            (!node.enabled, WS_DISABLED),
            (node.system_menu_enabled, WS_SYSMENU),
            (node.dialog_group, WS_GROUP),
            (node.dialog_tab, WS_TABSTOP),
            (node.edit.as_ref().is_some_and(|edit| edit.auto_vscroll), crate::ES_AUTOVSCROLL),
            (node.edit.as_ref().is_some_and(|edit| edit.auto_hscroll), crate::ES_AUTOHSCROLL),
            (node.edit.as_ref().is_some_and(|edit| edit.multiline), crate::ES_MULTILINE),
            (node.edit.as_ref().is_some_and(|edit| edit.no_hide_selection), crate::ES_NOHIDESEL),
        ];
        let control_style = match node.class {
            Some(ClassHandle::LISTBOX) => self.listbox_style_bits(window)?,
            Some(ClassHandle::SCROLLBAR) => node.scrollbar.map_or(0, crate::scrollbar::ScrollBar::style),
            _ => 0,
        };
        Ok(flags.into_iter().fold(
            node.style_metadata | node.frame_style | control_style
                | node.button.map_or(0, |button| button.kind as u32)
                | node.static_kind.map_or(0, crate::StaticKind::style)
                | node.edit.as_ref().map_or(0, |edit| edit.alignment),
            |style, (set, flag)| {
                if set {
                    style | flag
                } else {
                    style
                }
            },
        ))
    }

    /// Read a scalar field or a process-local callback without truncating its address.
    pub fn get_window_long_value(&self, window: WindowHandle, index: i32) -> Result<WindowLong, Error> {
        match index {
            GWL_WNDPROC => self.get_window_procedure(window).map(WindowLong::Procedure),
            DWL_DLGPROC if self.window(window)?.dialog.is_some() => {
                self.get_dialog_procedure(window).map(WindowLong::DialogProcedure)
            }
            _ => self.get_window_long(window, index).map(WindowLong::Scalar),
        }
    }

    pub fn set_window_long(
        &mut self,
        window: WindowHandle,
        index: i32,
        value: u32,
    ) -> Result<u32, Error> {
        if index == GWL_STYLE {
            return self.set_window_style(window, value);
        }
        if index == GWW_HWNDPARENT {
            let parent = (value != 0).then_some(WindowHandle(value));
            return self.set_window_parent(window, parent)
                .map(|previous| previous.map_or(0, WindowHandle::raw));
        }
        if index == GWW_HWNDTEXT {
            let caption = (value != 0).then_some(super::CaptionHandle::from_raw(value));
            return self.set_window_caption(window, caption)
                .map(|previous| previous.map_or(0, super::CaptionHandle::raw));
        }
        if index == GWW_HINSTANCE {
            self.window_class(window)?;
            return Ok(core::mem::replace(&mut self.window_mut(window)?.instance, value));
        }
        let node = self.window_mut(window)?;
        if index == GWW_ID {
            if !node.is_child_window() {
                return Err(Error::InvalidParameter);
            }
            return Ok(node.control_id.replace(value).unwrap_or(0));
        }
        node.replace_extra(index, value)
    }

    /// Exchange the indexed field with its native value and return the previous value.
    pub fn set_window_long_value(
        &mut self,
        window: WindowHandle,
        index: i32,
        value: WindowLong,
    ) -> Result<WindowLong, Error> {
        match (index, value) {
            (GWL_WNDPROC, WindowLong::Procedure(procedure)) => {
                self.set_window_procedure(window, procedure).map(WindowLong::Procedure)
            }
            (DWL_DLGPROC, WindowLong::DialogProcedure(procedure)) => {
                self.set_dialog_procedure(window, procedure).map(WindowLong::DialogProcedure)
            }
            (_, WindowLong::Scalar(value)) => self.set_window_long(window, index, value).map(WindowLong::Scalar),
            _ => Err(Error::InvalidParameter),
        }
    }

    fn set_window_style(&mut self, window: WindowHandle, value: u32) -> Result<u32, Error> {
        let old = self.get_window_long(window, GWL_STYLE)?;
        let changed = old ^ value;
        self.check_application_window(window)?;
        if changed == 0 {
            return Ok(old);
        }

        let node = self.window(window)?;
        let mut metadata = super::WINDOW_CLIP_STYLES | WS_ICONIC;
        let (control, frame) = match node.class {
            Some(ClassHandle::LISTBOX) => (0xf | crate::WS_VSCROLL, super::WS_BORDER),
            Some(ClassHandle::EDIT) => (crate::edit::EDIT_WINDOW_STYLES, super::WS_BORDER | super::WS_HSCROLL | super::WS_VSCROLL),
            Some(ClassHandle::SCROLLBAR) => {
                metadata |= crate::scrollbar::SBS_ALIGN;
                (1 | crate::SBS_SIZEBOX, 0)
            }
            Some(ClassHandle::STATIC) => (0x1f, 0),
            Some(ClassHandle::BUTTON) => (0xf, 0),
            Some(class) if self.is_application_class(class) || node.dialog.is_some() => {
                metadata |= super::CLASS_WINDOW_STYLES;
                (0, super::FRAME_STYLES)
            }
            _ => (0, 0),
        };
        let local = WS_GROUP | WS_TABSTOP | WS_SYSMENU;
        let window_types = WS_CHILD | WS_POPUP;
        if changed & !(metadata | control | frame | local | WS_DISABLED | WS_VISIBLE | window_types) != 0 {
            return Err(Error::Unsupported);
        }
        let class = node.class;
        let change_control = changed & control != 0;
        let button = if change_control && class == Some(ClassHandle::BUTTON) {
            Some(crate::ButtonKind::from_style(value)?)
        } else {
            None
        };
        let static_kind = if change_control && class == Some(ClassHandle::STATIC) {
            Some(crate::StaticKind::from_style(value, node.static_icon)?)
        } else {
            None
        };
        if change_control && class == Some(ClassHandle::EDIT) {
            node.edit.as_ref().ok_or(Error::InvalidWindow)?.validate_style(value)?;
        }
        if class == Some(ClassHandle::SCROLLBAR) && !crate::scrollbar::scroll_style_is_valid(value & 0xffff) {
            return Err(Error::Unsupported);
        }
        // Make the style fields visible during WM_NCCALCSIZE and restore them on failure.
        self.window_mut(window)?.set_style_metadata(value, metadata);
        let enabled = value & WS_DISABLED == 0;
        if changed & (frame | WS_VISIBLE | window_types) != 0 {
            let frame_style = (self.window(window)?.frame_style & !frame) | (value & frame);
            let result = if changed & window_types != 0 {
                self.set_style_window_type(window, value & window_types, frame_style, (value & WS_VISIBLE != 0, enabled))
            } else if changed & WS_VISIBLE == 0 {
                self.set_window_frame(window, frame_style)
            } else {
                self.set_window_frame_visibility(window, frame_style, (value & WS_VISIBLE != 0, enabled))
            };
            if let Err(error) = result {
                if let Ok(node) = self.window_mut(window) {
                    node.set_style_metadata(old, metadata);
                }
                return Err(error);
            }
        }
        if !self.is_window(window) {
            return Ok(old);
        }
        if changed & WS_ICONIC != 0 {
            self.invalidate_desktop();
            let _ = self.sync_session_top_level();
        }
        if changed & WS_DISABLED != 0 && changed & WS_VISIBLE == 0 {
            self.window_mut(window)?.enabled = enabled;
        }
        if let Some(kind) = static_kind {
            self.window_mut(window)?.static_kind = Some(kind);
            self.invalidate_desktop();
        }
        if let Some(kind) = button {
            self.change_button_kind(window, kind)?;
        }
        if change_control {
            match class {
                Some(ClassHandle::LISTBOX) => self.change_listbox_style(window, value)?,
                Some(ClassHandle::EDIT) => self.apply_edit_style(window, value)?,
                Some(ClassHandle::SCROLLBAR) => self.change_scrollbar_kind(window, value)?,
                _ => {}
            }
        } else if class == Some(ClassHandle::EDIT) && changed & frame != 0 {
            self.sync_edit_scroll_thumb(window)?;
        }
        if changed & WS_DISABLED != 0 && changed & WS_VISIBLE == 0 {
            self.release_unavailable_input();
            let _ = self.sync_session_top_level();
        }
        if changed & (WS_DISABLED | WS_SYSMENU) != 0 && self.is_window(window) {
            self.invalidate_rect(window, None, true)?;
        }
        Ok(old)
    }

    /// Read the first four bytes of application storage, known as DWL_USER on dialogs.
    pub fn window_data(&self, window: WindowHandle) -> Result<u32, Error> {
        self.window(window)?.extra.read(0)
    }

    pub fn set_window_data(&mut self, window: WindowHandle, value: u32) -> Result<u32, Error> {
        self.window_mut(window)?.extra.replace(0, value)
    }

    /// Read the typed DWL_DLGPROC field.
    pub fn get_dialog_procedure(&self, window: WindowHandle) -> Result<Option<WindowProc>, Error> {
        let dialog = self.window(window)?.dialog.as_ref().ok_or(Error::InvalidParameter)?;
        Ok(dialog.procedure)
    }

    /// Replace the application dialog callback and return its previous value.
    pub fn set_dialog_procedure(
        &mut self,
        window: WindowHandle,
        procedure: Option<WindowProc>,
    ) -> Result<Option<WindowProc>, Error> {
        let dialog = self.window_mut(window)?.dialog.as_mut().ok_or(Error::InvalidParameter)?;
        Ok(core::mem::replace(&mut dialog.procedure, procedure))
    }

    pub fn get_class_word(&self, window: WindowHandle, index: i32) -> Result<u32, Error> {
        if index == GCL_MENUNAME {
            return match self.get_class_menu_name(window)? {
                None => Ok(0),
                Some(crate::resources::ResourceId::Number(number)) => Ok(number),
                Some(crate::resources::ResourceId::Name(_)) => Err(Error::Unsupported),
            };
        }
        let class = self.class_words(self.metadata_class(window)?)?;
        match index {
            GCW_HINSTANCE => Ok(class.instance),
            GCW_HBRBACKGROUND => Ok(class.background.map_or(0, ClassBackground::raw)),
            GCW_HICON => Ok(class.icon.map_or(0, IconHandle::raw)),
            GCW_HCURSOR => Ok(class.cursor.map_or(0, CursorHandle::raw)),
            GCW_CBWNDEXTRA => Ok(class.window_extra_bytes),
            GCW_CBCLSEXTRA => Ok(class.extra.len()),
            GCW_STYLE => Ok(class.style_flags),
            _ => class.extra.read(index),
        }
    }

    /// Register a class with redraw, conversion-window, double-click and DC styles.
    pub fn register_class_with_style(
        &mut self,
        name: &[u8],
        class: Class,
        style: u32,
    ) -> Result<ClassHandle, Error> {
        self.register_class_fields(
            super::ClassSelector::Name(name),
            class,
            super::ClassRegistration { style, ..Default::default() },
        )
    }

    pub(crate) fn class_requires_redraw(
        &self,
        window: WindowHandle,
        previous: Point,
        current: Point,
    ) -> Result<bool, Error> {
        let style = self.get_class_word(window, GCW_STYLE)?;
        Ok((previous.x != current.x && style & CS_HREDRAW != 0)
            || (previous.y != current.y && style & CS_VREDRAW != 0))
    }

    pub fn set_class_word(
        &mut self,
        window: WindowHandle,
        index: i32,
        value: u32,
    ) -> Result<u32, Error> {
        if index == GCL_MENUNAME {
            let old = self.get_class_word(window, index)?;
            self.set_class_menu_selector(self.metadata_class(window)?, crate::resources::ResourceId::Number(value))?;
            return Ok(old);
        }
        let handle = self.metadata_class(window)?;
        if index == GCW_HCURSOR {
            let selected = (value != 0).then_some(CursorHandle::from_raw(value));
            return Ok(self
                .set_class_cursor(handle, selected)?
                .map_or(0, CursorHandle::raw));
        }
        if index == GCW_HICON {
            let selected = (value != 0).then_some(IconHandle::from_raw(value));
            return Ok(self.set_class_icon(handle, selected)?.map_or(0, IconHandle::raw));
        }
        let class = self.class_words_mut(handle)?;
        match index {
            GCW_HINSTANCE => Ok(core::mem::replace(&mut class.instance, value)),
            GCW_HBRBACKGROUND => {
                let background = ClassBackground::from_raw(value);
                Ok(core::mem::replace(&mut class.background, background).map_or(0, ClassBackground::raw))
            }
            GCW_STYLE => Ok(core::mem::replace(&mut class.style_flags, value)),
            GCW_CBWNDEXTRA if value <= MAX_EXTRA_BYTES => Ok(core::mem::replace(&mut class.window_extra_bytes, value)),
            GCW_CBWNDEXTRA => Err(Error::Capacity),
            GCW_CBCLSEXTRA => class.extra.resize(value),
            _ => class.extra.replace(index, value),
        }
    }

    /// Read the scalar form of a class field or four extra bytes.
    pub fn get_class_long(&self, window: WindowHandle, index: i32) -> Result<u32, Error> {
        match self.get_class_long_value(window, index)? {
            ClassLong::Scalar(value) | ClassLong::MenuName(Some(ResourceId::Number(value))) => Ok(value),
            ClassLong::MenuName(None) => Ok(0),
            ClassLong::MenuName(Some(ResourceId::Name(_))) | ClassLong::Procedure(_) => Err(Error::Unsupported),
        }
    }

    /// Read either SDK long selector or four extra bytes starting at a class offset.
    pub fn get_class_long_value(&self, window: WindowHandle, index: i32) -> Result<ClassLong<'_>, Error> {
        match index {
            GCL_MENUNAME => self.get_class_menu_name(window).map(ClassLong::MenuName),
            GCL_WNDPROC => self.get_class_procedure(window).map(ClassLong::Procedure),
            _ => self.get_class_word(window, index).map(ClassLong::Scalar),
        }
    }

    pub fn set_class_long(
        &mut self,
        window: WindowHandle,
        index: i32,
        value: u32,
    ) -> Result<u32, Error> {
        self.set_class_word(window, index, value)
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
        let window = self.window_mut(window)?;
        window.procedure_on_display = None;
        Ok(core::mem::replace(&mut window.procedure, procedure))
    }

    /// Set the procedure used by dispatch_message_on_display. Other messages
    /// use the ordinary window procedure. Replacing that procedure clears this one.
    pub fn set_window_procedure_on_display(
        &mut self,
        window: WindowHandle,
        procedure: Option<WindowProcOnDisplay>,
    ) -> Result<Option<WindowProcOnDisplay>, Error> {
        self.window_class(window)?;
        Ok(core::mem::replace(&mut self.window_mut(window)?.procedure_on_display, procedure))
    }

    pub fn get_class_procedure(&self, window: WindowHandle) -> Result<WindowProc, Error> {
        self.class_procedure(self.metadata_class(window)?)
    }

    /// Update the class procedure inherited by windows created later.
    pub fn set_class_procedure(
        &mut self,
        window: WindowHandle,
        procedure: WindowProc,
    ) -> Result<WindowProc, Error> {
        let handle = self.metadata_class(window)?;
        if let Some(index) = super::BuiltinClass::index(handle) {
            let previous = self.class_procedure(handle)?;
            let default = self.default_class_procedure(handle)?;
            self.builtin_classes[index].procedure =
                (!core::ptr::fn_addr_eq(procedure, default)).then_some(procedure);
            return Ok(previous);
        }
        let class = self.application_class_mut(handle)?;
        Ok(core::mem::replace(
            &mut class.definition.1.procedure,
            procedure,
        ))
    }

    pub fn call_window_proc(&mut self, procedure: WindowProc, message: Message) -> i32 {
        procedure(self, message)
    }

    pub(super) fn window_class(&self, window: WindowHandle) -> Result<ClassHandle, Error> {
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

pub(super) fn effective_dc_style(bits: u32) -> ClassDcStyle {
    if bits & CS_OWNDC != 0 {
        ClassDcStyle::Own
    } else if bits & CS_CLASSDC != 0 {
        ClassDcStyle::Class
    } else {
        ClassDcStyle::Common
    }
}

pub(super) fn dc_style_bits(style: ClassDcStyle) -> u32 {
    match style {
        ClassDcStyle::Common => 0,
        ClassDcStyle::Own => CS_OWNDC,
        ClassDcStyle::Class => CS_CLASSDC,
    }
}

pub(super) const fn builtin_class_style(class: ClassHandle) -> u32 {
    match class {
        ClassHandle::MENU => 0x0080,
        ClassHandle::ICON_NAME => CS_HREDRAW | CS_VREDRAW,
        ClassHandle::DESKTOP | ClassHandle::SCROLLBAR => CS_DBLCLKS | CS_HREDRAW | CS_VREDRAW,
        ClassHandle::LISTBOX | ClassHandle::DIALOG => CS_DBLCLKS,
        _ => 0,
    }
}

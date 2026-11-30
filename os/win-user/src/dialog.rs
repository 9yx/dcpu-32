use dcpu32_gdi::{DcHandle, Gdi};

use crate::{
    load_dialog_template,
    resources::{ResourceId, Resources},
    windows::{WS_DISABLED, WS_GROUP, WS_POPUP, WS_TABSTOP, WS_VISIBLE},
    ButtonKind, ButtonSpec, Class, ClassHandle, DialogControl, DialogControlClass,
    DialogTemplate, EditSpec, Error, Message, Name, Rect, StaticColor, StaticKind, StaticSpec,
    TextAlignment, User, WindowHandle, WindowProc, BM_GETCHECK, BM_SETCHECK, EM_SETSEL,
    MAX_CLASS_NAME_BYTES, MAX_WINDOWS, WM_CLOSE, WM_COMMAND, WM_GETDLGCODE, WM_INITDIALOG,
    WM_KEYDOWN,
};

const WS_VSCROLL: u32 = 0x0020_0000;
const VK_CANCEL: u32 = 0x03;
const VK_TAB: u32 = 0x09;
const VK_RETURN: u32 = 0x0d;
const VK_ESCAPE: u32 = 0x1b;
const VK_EXECUTE: u32 = 0x2b;
pub const IDOK: u32 = 1;
pub const IDCANCEL: u32 = 2;
pub const DLG_WANTARROWS: i32 = 1;
pub const DLG_WANTTAB: i32 = 2;
pub const DLG_WANTALLKEYS: i32 = 4;
pub const DLG_HASSETSEL: i32 = 8;

pub(crate) const DIALOG_CLASS: (Name<MAX_CLASS_NAME_BYTES>, Class) = (
    Name::literal(b"Dialog"),
    Class {
        procedure: dialog_window_proc,
    },
);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DialogUnits {
    width: u32,
    height: u32,
}

impl DialogUnits {
    pub fn new(width: u32, height: u32) -> Result<Self, Error> {
        if width == 0 || height == 0 {
            return Err(Error::InvalidParameter);
        }
        Ok(Self { width, height })
    }

    pub fn from_dc(gdi: &Gdi<'_>, dc: DcHandle) -> Result<Self, Error> {
        let font = gdi.text_metrics(dc)?;
        Self::new(font.average_width, font.height)
    }

    pub fn map_rect(self, rect: Rect) -> Result<Rect, Error> {
        Ok(Rect::new(
            scale(rect.left, self.width, 4)?,
            scale(rect.top, self.height, 8)?,
            scale(rect.right, self.width, 4)?,
            scale(rect.bottom, self.height, 8)?,
        ))
    }

    fn map_window(self, rect: Rect) -> Result<Rect, Error> {
        let width = rect
            .right
            .checked_sub(rect.left)
            .ok_or(Error::InvalidParameter)?;
        let height = rect
            .bottom
            .checked_sub(rect.top)
            .ok_or(Error::InvalidParameter)?;
        let mapped = self.map_rect(Rect::new(rect.left, rect.top, width, height))?;
        Ok(Rect::new(
            mapped.left,
            mapped.top,
            mapped
                .left
                .checked_add(mapped.right)
                .ok_or(Error::InvalidParameter)?,
            mapped
                .top
                .checked_add(mapped.bottom)
                .ok_or(Error::InvalidParameter)?,
        ))
    }
}

fn scale(value: i32, base: u32, divisor: i64) -> Result<i32, Error> {
    i32::try_from((i64::from(value) * i64::from(base) + divisor / 2) / divisor)
        .map_err(|_| Error::InvalidParameter)
}

#[derive(Clone, Copy)]
pub struct DialogSpec {
    pub owner: Option<WindowHandle>,
    pub units: DialogUnits,
    /// Return a nonzero value if the callback handled the message.
    pub procedure: Option<WindowProc>,
}

#[derive(Clone, Copy)]
pub(crate) struct Dialog {
    pub(crate) units: DialogUnits,
    pub(crate) procedure: Option<WindowProc>,
}

impl User {
    pub fn create_dialog(
        &mut self,
        resources: &Resources<'_>,
        resource: ResourceId<'_>,
        spec: DialogSpec,
    ) -> Result<Option<WindowHandle>, Error> {
        let Some(template) =
            load_dialog_template(resources, resource).map_err(|_| Error::InvalidResource)?
        else {
            return Ok(None);
        };
        self.create_dialog_from_template(resources, template, spec)
            .map(Some)
    }

    pub fn create_dialog_from_template(
        &mut self,
        resources: &Resources<'_>,
        template: DialogTemplate<'_>,
        spec: DialogSpec,
    ) -> Result<WindowHandle, Error> {
        let dialog = self.build_dialog(resources, template, spec)?;
        if let Err(error) = self.initialize_dialog(dialog, template.style & WS_VISIBLE != 0) {
            if self.is_window(dialog) {
                self.destroy_window(dialog)?;
            }
            return Err(error);
        }
        Ok(dialog)
    }

    pub(crate) fn build_dialog(
        &mut self,
        resources: &Resources<'_>,
        template: DialogTemplate<'_>,
        spec: DialogSpec,
    ) -> Result<WindowHandle, Error> {
        if let Some(owner) = spec.owner {
            let window = self.window(owner)?;
            if window.class.is_none() || window.destroying {
                return Err(Error::InvalidWindow);
            }
        }
        if !template.class.is_empty() {
            return Err(Error::Unsupported);
        }
        let bounds = spec.units.map_window(template.rect)?;
        let caption = Name::new(template.title)?;
        let dialog = self.insert_window(
            Some(ClassHandle::DIALOG),
            WindowHandle::DESKTOP,
            bounds,
            caption,
        )?;
        let result = self.populate_dialog(dialog, &template, resources, spec);
        if let Err(error) = result {
            if self.is_window(dialog) {
                self.destroy_window(dialog)?;
            }
            return Err(error);
        }
        Ok(dialog)
    }

    fn populate_dialog(
        &mut self,
        dialog: WindowHandle,
        template: &DialogTemplate<'_>,
        resources: &Resources<'_>,
        spec: DialogSpec,
    ) -> Result<(), Error> {
        for control in template.controls() {
            self.create_dialog_control(dialog, control, spec.units)?;
        }
        if template.menu != ResourceId::Name(b"") {
            let menu = self
                .load_menu(resources, template.menu)?
                .ok_or(Error::InvalidResource)?;
            if let Err(error) = self.set_menu(dialog, Some(menu)) {
                self.destroy_menu(menu)?;
                return Err(error);
            }
        }
        if template.style & WS_DISABLED != 0 {
            self.enable_window(dialog, false)?;
        }
        let node = self.window_mut(dialog)?;
        node.owner = spec.owner;
        node.popup = template.style & WS_POPUP != 0;
        node.dialog = Some(Dialog {
            units: spec.units,
            procedure: spec.procedure,
        });
        Ok(())
    }

    pub(crate) fn initialize_dialog(
        &mut self,
        dialog: WindowHandle,
        visible: bool,
    ) -> Result<(), Error> {
        if visible {
            self.window_mut(dialog)?.visible = true;
            self.invalidate_desktop();
        }
        let candidate = self.dialog_tabs(dialog).next();
        let initialized = self.send_message(
            dialog,
            WM_INITDIALOG,
            candidate.map_or(0, WindowHandle::raw),
            0,
        )?;
        if self.modal_result(dialog).is_some() {
            return Ok(());
        }
        self.window(dialog)?;
        if self.is_window_enabled(dialog) && self.is_window_visible(dialog) {
            self.set_active_window(Some(dialog))?;
            if initialized != 0
                && self.modal_result(dialog).is_none()
                && self.is_window_enabled(dialog)
                && self.is_window_visible(dialog)
            {
                let focus = self.dialog_tabs(dialog).find(|&handle| {
                    self.is_window_visible(handle) && self.is_window_enabled(handle)
                });
                self.focus_dialog_control(focus.unwrap_or(dialog))?;
            }
        }
        self.window(dialog)?;
        Ok(())
    }

    fn create_dialog_control(
        &mut self,
        dialog: WindowHandle,
        control: DialogControl<'_>,
        units: DialogUnits,
    ) -> Result<(), Error> {
        let text = match control.title {
            ResourceId::Name(text) => text,
            ResourceId::Number(0) => &[],
            ResourceId::Number(_) => return Err(Error::Unsupported),
        };
        if !control.creation_data.is_empty() {
            return Err(Error::Unsupported);
        }
        let class = match control.class {
            DialogControlClass::Builtin(0x80) => Some(ClassHandle::BUTTON),
            DialogControlClass::Builtin(0x81) => Some(ClassHandle::EDIT),
            DialogControlClass::Builtin(0x82) => Some(ClassHandle::STATIC),
            DialogControlClass::Builtin(0x83) => Some(ClassHandle::LISTBOX),
            DialogControlClass::Builtin(_) => None,
            DialogControlClass::Named(name) => self.find_class(name),
        };
        let rect = units.map_window(control.rect)?;
        let visible = control.style & WS_VISIBLE != 0;
        let child = match class {
            Some(ClassHandle::BUTTON) => self.create_button(ButtonSpec {
                parent: dialog,
                rect,
                text,
                visible,
                id: control.id,
                kind: button_kind(control.style & 0x000f)?,
            })?,
            Some(ClassHandle::EDIT) if control.style & 0xff7f == 0 => {
                self.create_edit(EditSpec {
                    parent: dialog,
                    rect,
                    text,
                    visible,
                    id: control.id,
                })?
            }
            Some(ClassHandle::STATIC) => self.create_static(StaticSpec {
                parent: dialog,
                rect,
                text,
                visible,
                kind: static_kind(control.style & 0x001f)?,
            })?,
            Some(ClassHandle::LISTBOX) if control.style & 0xfff0 == 0 => {
                self.create_listbox(crate::ListBoxSpec {
                    parent: dialog,
                    rect,
                    visible,
                    id: control.id,
                    style: crate::ListBoxStyle {
                        notify: control.style & 1 != 0,
                        sorted: control.style & 2 != 0,
                        no_redraw: control.style & 4 != 0,
                        multiple: control.style & 8 != 0,
                        vertical_scroll: control.style & WS_VSCROLL != 0,
                    },
                })?
            }
            Some(ClassHandle::SCROLLBAR) => {
                let (rect, orientation) =
                    crate::scrollbar::dialog_scrollbar_rect(rect, control.style & 0xffff)?;
                self.create_scrollbar(crate::ScrollBarSpec {
                    parent: dialog,
                    rect,
                    visible,
                    id: control.id,
                    orientation,
                })?
            }
            Some(class) if self.is_application_class(class) => self.create_dialog_child(
                crate::WindowSpec {
                    class,
                    parent: Some(dialog),
                    rect,
                    title: text,
                    visible,
                },
                control.id,
            )?,
            _ => return Err(Error::Unsupported),
        };
        self.window_mut(child)?.control_id = Some(control.id);
        self.set_dialog_navigation(
            child,
            control.style & WS_TABSTOP != 0,
            control.style & WS_GROUP != 0,
        )?;
        if control.style & WS_DISABLED != 0 {
            self.enable_window(child, false)?;
        }
        Ok(())
    }

    /// Set tab-stop and group-start styles for an application-created child.
    pub fn set_dialog_navigation(
        &mut self,
        window: WindowHandle,
        tab_stop: bool,
        group_start: bool,
    ) -> Result<(), Error> {
        if self.get_parent(window)?.is_none() {
            return Err(Error::InvalidWindow);
        }
        let node = self.window_mut(window)?;
        node.dialog_tab = tab_stop && !node.is_input_transparent();
        node.dialog_group = group_start;
        Ok(())
    }

    fn dialog_tabs(
        &self,
        dialog: WindowHandle,
    ) -> impl DoubleEndedIterator<Item = WindowHandle> + '_ {
        self.children(dialog).filter(|&handle| {
            self.window(handle).is_ok_and(|node| {
                node.dialog_tab && node.visible && node.enabled && !node.destroying
            })
        })
    }

    pub fn map_dialog_rect(&self, dialog: WindowHandle, rect: Rect) -> Result<Rect, Error> {
        self.window(dialog)?
            .dialog
            .ok_or(Error::InvalidWindow)?
            .units
            .map_rect(rect)
    }

    pub fn get_dlg_item(
        &self,
        window: WindowHandle,
        id: u32,
    ) -> Result<Option<WindowHandle>, Error> {
        self.window(window)?;
        Ok(self.children(window).find(|&child| {
            self.window(child)
                .is_ok_and(|node| node.control_id == Some(id) && !node.destroying)
        }))
    }

    pub fn set_dlg_item_text(
        &mut self,
        window: WindowHandle,
        id: u32,
        text: &[u8],
    ) -> Result<(), Error> {
        let child = self.required_dlg_item(window, id)?;
        self.set_window_text(child, text)
    }

    pub fn get_dlg_item_text(
        &self,
        window: WindowHandle,
        id: u32,
        output: &mut [u8],
    ) -> Result<u32, Error> {
        self.get_window_text_into(self.required_dlg_item(window, id)?, output)
    }

    /// Store the decimal representation of the value, interpreting its bits
    /// as i32 when signed is set.
    pub fn set_dlg_item_int(
        &mut self,
        window: WindowHandle,
        id: u32,
        value: u32,
        signed: bool,
    ) -> Result<(), Error> {
        let negative = signed && (value as i32).is_negative();
        let mut magnitude = if negative {
            value.wrapping_neg()
        } else {
            value
        };
        let mut text = [0; 11];
        let mut start = text.len();
        loop {
            start -= 1;
            text[start] = b'0' + (magnitude % 10) as u8;
            magnitude /= 10;
            if magnitude == 0 {
                break;
            }
        }
        if negative {
            start -= 1;
            text[start] = b'-';
        }
        self.set_dlg_item_text(window, id, &text[start..])
    }

    /// Return the decimal value and whether the entire string was consumed.
    /// A suffix leaves the parsed prefix available. Overflow returns zero
    /// with a false translation flag. Signed values use their u32 bit pattern.
    pub fn get_dlg_item_int(
        &self,
        window: WindowHandle,
        id: u32,
        signed: bool,
    ) -> Result<(u32, bool), Error> {
        let mut text = self.get_window_text(self.required_dlg_item(window, id)?)?;
        while let Some(rest) = text.strip_prefix(b" ") {
            text = rest;
        }
        let negative = signed && text.first() == Some(&b'-');
        if negative {
            text = &text[1..];
        }
        let limit = if signed {
            i32::MAX as u32 + u32::from(negative)
        } else {
            u32::MAX
        };
        let mut value = 0u32;
        let mut translated = true;
        for &byte in text {
            if !byte.is_ascii_digit() {
                translated = false;
                break;
            }
            let Some(next) = value
                .checked_mul(10)
                .and_then(|value| value.checked_add(u32::from(byte - b'0')))
                .filter(|&value| value <= limit)
            else {
                return Ok((0, false));
            };
            value = next;
        }
        Ok((
            if negative {
                value.wrapping_neg()
            } else {
                value
            },
            translated,
        ))
    }

    pub fn send_dlg_item_message(
        &mut self,
        window: WindowHandle,
        id: u32,
        message: u32,
        wparam: u32,
        lparam: i32,
    ) -> Result<i32, Error> {
        let child = self.required_dlg_item(window, id)?;
        self.send_message(child, message, wparam, lparam)
    }

    pub fn check_dlg_button(
        &mut self,
        window: WindowHandle,
        id: u32,
        state: u32,
    ) -> Result<(), Error> {
        let button = self.required_dlg_item(window, id)?;
        if self.window(button)?.button.is_none() {
            return Err(Error::InvalidWindow);
        }
        self.send_message(button, BM_SETCHECK, state, 0)?;
        Ok(())
    }

    pub fn is_dlg_button_checked(
        &mut self,
        window: WindowHandle,
        id: u32,
    ) -> Result<u32, Error> {
        let button = self.required_dlg_item(window, id)?;
        if self.window(button)?.button.is_none() {
            return Err(Error::InvalidWindow);
        }
        Ok(self.send_message(button, BM_GETCHECK, 0, 0)? as u32)
    }

    pub fn check_radio_button(
        &mut self,
        dialog: WindowHandle,
        first: u32,
        last: u32,
        checked: u32,
    ) -> Result<(), Error> {
        if !(first..=last).contains(&checked) {
            return Err(Error::InvalidParameter);
        }
        let target = self.required_dlg_item(dialog, checked)?;
        if !self
            .window(target)?
            .button
            .is_some_and(|button| button.kind == ButtonKind::Radio)
        {
            return Err(Error::InvalidClass);
        }
        for child in self.order.into_iter().flatten() {
            let radio = self.window(child).is_ok_and(|node| {
                node.parent == dialog
                    && !node.destroying
                    && node
                        .control_id
                        .is_some_and(|id| (first..=last).contains(&id))
                    && node
                        .button
                        .is_some_and(|button| button.kind == ButtonKind::Radio)
            });
            if radio {
                self.send_message(child, BM_SETCHECK, u32::from(child == target), 0)?;
            }
        }
        Ok(())
    }

    fn required_dlg_item(&self, window: WindowHandle, id: u32) -> Result<WindowHandle, Error> {
        self.get_dlg_item(window, id)?.ok_or(Error::InvalidWindow)
    }

    pub fn is_dialog_message(
        &mut self,
        dialog: WindowHandle,
        message: Message,
    ) -> Result<bool, Error> {
        if self.window(dialog)?.class.is_none() {
            return Err(Error::InvalidWindow);
        }
        let Some(target) = message
            .window
            .filter(|&window| window == dialog || self.is_child(dialog, window))
        else {
            return Ok(false);
        };
        if message.id != WM_KEYDOWN {
            self.dispatch_message(message)?;
            return Ok(true);
        }
        let code = self.send_message(target, WM_GETDLGCODE, 0, 0)?;
        if !self.is_window(dialog) || !self.is_window(target) {
            return Ok(true);
        }
        if code & DLG_WANTALLKEYS == 0 {
            match message.wparam {
                VK_RETURN | VK_EXECUTE => {
                    let command =
                        self.window(dialog)?
                            .message_box
                            .as_ref()
                            .map_or(IDOK, |box_| {
                                self.get_focus()
                                    .filter(|&focus| self.is_child(dialog, focus))
                                    .and_then(|focus| self.window(focus).ok())
                                    .filter(|node| node.button.is_some())
                                    .and_then(|node| node.control_id)
                                    .unwrap_or(box_.default_button)
                            });
                    self.send_message(dialog, WM_COMMAND, command, 0)?;
                    return Ok(true);
                }
                VK_ESCAPE | VK_CANCEL => {
                    self.send_message(dialog, WM_COMMAND, IDCANCEL, 0)?;
                    return Ok(true);
                }
                VK_TAB if code & DLG_WANTTAB == 0 => {
                    self.navigate_dialog(dialog, target, true, message.modifiers.shift)?;
                    return Ok(true);
                }
                key @ 0x25..=0x28 if code & DLG_WANTARROWS == 0 => {
                    self.navigate_dialog(dialog, target, false, key <= 0x26)?;
                    return Ok(true);
                }
                _ => {}
            }
        }
        self.dispatch_message(message)?;
        Ok(true)
    }

    fn focus_dialog_control(&mut self, window: WindowHandle) -> Result<(), Error> {
        if self.send_message(window, WM_GETDLGCODE, 0, 0)? & DLG_HASSETSEL != 0
            && self.is_window(window)
        {
            self.send_message(window, EM_SETSEL, 0, 0x7fff_0000)?;
        }
        if self.is_window_visible(window)
            && self.is_window_enabled(window)
            && self
                .window(window)
                .is_ok_and(|node| !node.destroying && !node.is_input_transparent())
        {
            self.set_focus(Some(window))?;
        }
        Ok(())
    }

    fn navigate_dialog(
        &mut self,
        dialog: WindowHandle,
        target: WindowHandle,
        tab_only: bool,
        backwards: bool,
    ) -> Result<(), Error> {
        if !self.is_window_enabled(dialog) || !self.is_window_visible(dialog) {
            return Ok(());
        }
        let mut original = target;
        while original != dialog && self.get_parent(original)? != Some(dialog) {
            let Some(parent) = self.get_parent(original)? else {
                return Ok(());
            };
            original = parent;
        }
        let mut order = [WindowHandle::DESKTOP; MAX_WINDOWS];
        let mut count = 0;
        for child in self.children(dialog) {
            order[count] = child;
            count += 1;
        }
        let all = &order[..count];
        let index = all.iter().position(|&handle| handle == original);
        let (start, end) = if tab_only || all.is_empty() {
            (0, all.len())
        } else {
            let at = index.unwrap_or(0);
            let is_group_start =
                |&handle| self.window(handle).is_ok_and(|node| node.dialog_group);
            let start = all[..=at].iter().rposition(is_group_start).unwrap_or(0);
            let end = all[at + 1..]
                .iter()
                .position(is_group_start)
                .map_or(all.len(), |next| at + 1 + next);
            (start, end)
        };
        let group = &all[start..end];
        let len = group.len();
        let current = index.map_or(if backwards { 0 } else { len.saturating_sub(1) }, |i| {
            i - start
        });
        for step in 1..=len {
            let next = if backwards {
                current + len - step
            } else {
                current + step
            };
            let handle = group[next % len];
            if self.is_window_enabled(handle)
                && self.is_window_visible(handle)
                && self.window(handle).is_ok_and(|node| {
                    !node.destroying
                        && !node.is_input_transparent()
                        && (!tab_only || node.dialog_tab)
                })
            {
                return self.focus_dialog_control(handle);
            }
        }
        Ok(())
    }
}

fn dialog_window_proc(user: &mut User, message: Message) -> i32 {
    let callback = message
        .window
        .and_then(|handle| user.window(handle).ok())
        .and_then(|window| window.dialog)
        .and_then(|dialog| dialog.procedure);
    if let Some(callback) = callback {
        let reply = callback(user, message);
        if reply != 0 || message.id == WM_INITDIALOG {
            return reply;
        }
    }
    match message.id {
        WM_INITDIALOG => 1,
        WM_CLOSE
            if message
                .window
                .is_some_and(|window| user.is_modal_dialog(window)) =>
        {
            let window = message.window.unwrap();
            let _ = user.send_message(window, WM_COMMAND, IDCANCEL, 0);
            if user.is_window(window) && user.modal_result(window).is_none() {
                let _ = user.end_dialog(window, IDCANCEL as i32);
            }
            0
        }
        _ => user.def_window_proc(message),
    }
}

fn button_kind(style: u32) -> Result<ButtonKind, Error> {
    Ok(match style {
        0 => ButtonKind::Push,
        1 => ButtonKind::DefaultPush,
        2 => ButtonKind::Check,
        3 => ButtonKind::AutoCheck,
        4 => ButtonKind::Radio,
        5 => ButtonKind::ThreeState,
        6 => ButtonKind::AutoThreeState,
        7 => ButtonKind::GroupBox,
        8 => ButtonKind::UserDefined,
        _ => return Err(Error::Unsupported),
    })
}

fn static_kind(style: u32) -> Result<StaticKind, Error> {
    Ok(match style {
        0 => StaticKind::Text(TextAlignment::Left),
        1 => StaticKind::Text(TextAlignment::Center),
        2 => StaticKind::Text(TextAlignment::Right),
        4 => StaticKind::Filled(StaticColor::Black),
        5 => StaticKind::Filled(StaticColor::Gray),
        6 => StaticKind::Filled(StaticColor::White),
        7 => StaticKind::Frame(StaticColor::Black),
        8 => StaticKind::Frame(StaticColor::Gray),
        9 => StaticKind::Frame(StaticColor::White),
        _ => return Err(Error::Unsupported),
    })
}

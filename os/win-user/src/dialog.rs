use dcpu32_gdi::{DcHandle, Gdi};

use crate::{
    load_dialog_template,
    resources::{ResourceId, Resources},
    windows::{translate_rect, WS_CHILD, WS_POPUP, WS_VISIBLE},
    ButtonKind, ButtonSpec, Class, ClassHandle, DialogControl, DialogControlClass,
    DialogTemplate, EditSpec, Error, Message, Name, Rect, StaticKind, StaticSpec,
    User, WindowHandle, WindowProc, BM_GETCHECK, BM_SETCHECK, EM_SETSEL,
    MAX_CLASS_NAME_BYTES, MAX_WINDOWS, WM_CLOSE, WM_COMMAND, WM_GETDLGCODE, WM_INITDIALOG,
    WM_KEYDOWN,
};

const VK_CANCEL: u32 = 0x03;
const VK_TAB: u32 = 0x09;
const VK_RETURN: u32 = 0x0d;
const VK_ESCAPE: u32 = 0x1b;
const VK_EXECUTE: u32 = 0x2b;
pub const IDOK: u32 = 1;
pub const IDCANCEL: u32 = 2;
pub const DWL_MSGRESULT: i32 = 0;
pub const DWL_DLGPROC: i32 = 4;
pub const DWL_USER: i32 = 8;
pub const DS_ABSALIGN: u32 = 0x0001;
pub const DLG_WANTARROWS: i32 = 1;
pub const DLG_WANTTAB: i32 = 2;
pub const DLG_WANTALLKEYS: i32 = 4;
pub const DLG_HASSETSEL: i32 = 8;

pub(crate) const DIALOG_CLASS_NAME: &[u8] = b"#32770";

pub(crate) const DIALOG_CLASS: (Name<MAX_CLASS_NAME_BYTES>, Class) = (
    Name::literal(DIALOG_CLASS_NAME),
    Class {
        procedure: |user, message| user.dispatch_builtin_class(ClassHandle::DIALOG, User::def_dialog_proc, message),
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
    /// Return nonzero if the callback handled the message. Use
    /// [User::set_dialog_message_result] to supply its result. For
    /// WM_INITDIALOG the return value controls the initial focus.
    pub procedure: Option<WindowProc>,
}

#[derive(Clone, Copy)]
pub(crate) struct Dialog {
    pub(crate) units: DialogUnits,
    pub(crate) procedure: Option<WindowProc>,
    saved_focus: Option<WindowHandle>,
    pub(crate) message_result: i32,
}

impl Dialog {
    pub(crate) fn new(units: DialogUnits, procedure: Option<WindowProc>) -> Self {
        Self { units, procedure, saved_focus: None, message_result: 0 }
    }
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
        let dialog = self.build_dialog(resources, template, spec, None)?;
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
        session_owner: Option<crate::SessionDialogOwner>,
    ) -> Result<WindowHandle, Error> {
        let child = template.style & (WS_CHILD | WS_POPUP) == WS_CHILD;
        let parent = spec.owner.filter(|_| child);
        let session_parent = if child && parent.is_none() {
            let owner = session_owner.ok_or(Error::InvalidWindow)?;
            Some(crate::SessionParent {
                window: owner.window,
                client: (owner.client_bounds)(self, owner.window)?,
            })
        } else {
            None
        };
        if let Some(owner) = spec.owner {
            let window = self.window(owner)?;
            if window.class.is_none() || window.destroying {
                return Err(Error::InvalidWindow);
            }
        }
        let class = if template.class.is_empty() {
            ClassHandle::DIALOG
        } else {
            self.find_class(template.class)
                .filter(|&class| class == ClassHandle::DIALOG || self.is_application_class(class))
                .ok_or(Error::InvalidClass)?
        };
        let mut bounds = spec.units.map_window(template.rect)?;
        if template.style & (WS_POPUP | WS_CHILD) != 0 && template.style & DS_ABSALIGN == 0 {
            let origin = match spec.owner {
                Some(owner) => Some(self.client_to_screen(owner, crate::Point::default())?),
                None => session_parent.map(|parent| crate::Point::new(parent.client.left, parent.client.top))
                    .or_else(|| session_owner.map(|owner| owner.client_origin)),
            };
            if let Some(origin) = origin {
                bounds = translate_rect(bounds, i64::from(origin.x), i64::from(origin.y))?;
            }
        }
        let desktop = self.get_client_rect(WindowHandle::DESKTOP)?;
        let caption = Name::new(template.title)?;
        let menu = if child {
            if template.menu != ResourceId::Name(b"") {
                return Err(Error::Unsupported);
            }
            None
        } else if template.menu == ResourceId::Name(b"") {
            self.create_class_menu(class)?
        } else {
            Some(self.load_menu(resources, template.menu)?.ok_or(Error::InvalidResource)?)
        };
        let dialog = match self.adjust_window_rect(&mut bounds, template.style, menu.is_some())
            .and_then(|()| {
                const SCREEN_MARGIN: i64 = 8;
                let x = (i64::from(desktop.right) - SCREEN_MARGIN - i64::from(bounds.right)).min(0);
                let y = (i64::from(desktop.bottom) - SCREEN_MARGIN - i64::from(bounds.bottom)).min(0);
                translate_rect(bounds, x, y)
            })
            .and_then(|bounds| {
                self.insert_window(Some(class), parent.unwrap_or(WindowHandle::DESKTOP), bounds, caption)
            })
        {
            Ok(dialog) => dialog,
            Err(error) => {
                if let Some(menu) = menu {
                    self.destroy_menu(menu)?;
                }
                return Err(error);
            }
        };
        let node = self.window_mut(dialog)?;
        node.owner = if child { None } else { spec.owner };
        node.session_popup_owner = session_owner.filter(|_| !child).map(|owner| owner.window);
        node.control_id = child.then_some(0);
        node.session_parent = session_parent;
        node.menu = menu;
        node.apply_creation_style(template.style);
        let result = (|| {
            if let Some(owner) = session_owner.filter(|_| session_parent.is_some()) {
                self.session_window(dialog)?;
                // A move before the structural link was published could not notify this child.
                let current = (owner.client_bounds)(self, owner.window)?;
                self.update_session_parent_client(dialog, owner.window, current)?;
            }
            self.initialize_window_creation(
                dialog, parent, template.title, template.style & WS_VISIBLE != 0, 0,
            )?;
            self.populate_dialog(dialog, &template, resources, spec)
        })();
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
            self.create_dialog_control(dialog, control, spec.units, resources)?;
        }
        let node = self.window_mut(dialog)?;
        node.extra.reserve_dialog_user_data();
        node.dialog = Some(Dialog::new(spec.units, spec.procedure));
        Ok(())
    }

    pub(crate) fn initialize_dialog(
        &mut self,
        dialog: WindowHandle,
        visible: bool,
    ) -> Result<(), Error> {
        let candidate = self.dialog_tabs(dialog).next();
        let previous = self.initializing_dialog;
        if visible || self.is_modal_dialog(dialog) {
            self.initializing_dialog = Some(dialog);
        }
        let result = (|| {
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
            if initialized != 0 && self.check_focus_target(Some(dialog)).is_ok() {
                let focus = candidate.filter(|&window| self.check_focus_target(Some(window)).is_ok())
                    .or_else(|| {
                        self.dialog_tabs(dialog)
                            .find(|&window| self.check_focus_target(Some(window)).is_ok())
                    });
                self.focus_dialog_control(focus.unwrap_or(dialog))?;
            }
            Ok(())
        })();
        self.initializing_dialog = previous;
        if result.is_err() || self.modal_result(dialog).is_some() {
            if self.check_focus_target(self.get_focus()).is_err() {
                let _ = self.set_focus(None);
            }
            return result;
        }
        self.present_initialized_dialog(dialog, visible)
    }

    pub(crate) fn present_initialized_dialog(
        &mut self,
        dialog: WindowHandle,
        show: bool,
    ) -> Result<(), Error> {
        let child = self.window(dialog)?.is_child_window();
        if show {
            if child || self.window(dialog)?.popup {
                self.show_window(dialog, true)?;
                if self.modal_result(dialog).is_some() {
                    return Ok(());
                }
            } else {
                self.update_window_visibility(dialog, true)?;
            }
        }
        if !child && self.is_input_enabled(dialog) && self.is_window_content_displayed(dialog) {
            self.set_active_window(Some(dialog))?;
        }
        self.finish_session_window(dialog)
    }

    fn create_dialog_control(
        &mut self,
        dialog: WindowHandle,
        control: DialogControl<'_>,
        units: DialogUnits,
        resources: &Resources<'_>,
    ) -> Result<(), Error> {
        let class = match control.class {
            DialogControlClass::Builtin(0x80) => Some(ClassHandle::BUTTON),
            DialogControlClass::Builtin(0x81) => Some(ClassHandle::EDIT),
            DialogControlClass::Builtin(0x82) => Some(ClassHandle::STATIC),
            DialogControlClass::Builtin(0x83) => Some(ClassHandle::LISTBOX),
            DialogControlClass::Builtin(0x84) => Some(ClassHandle::SCROLLBAR),
            DialogControlClass::Builtin(_) => None,
            DialogControlClass::Named(name) => self.find_class(name),
        };
        let is_icon = class == Some(ClassHandle::STATIC) && control.style & 0x001f == 3;
        let text = match control.title {
            _ if is_icon => &[][..],
            ResourceId::Name(text) => text,
            ResourceId::Number(0) => &[],
            ResourceId::Number(_) => return Err(Error::Unsupported),
        };
        let bounds = control.rect;
        let (rect, icon) = if is_icon {
            let profile = dcpu32_gdi::DeviceProfile::Hercules;
            let size = crate::icon_size(profile);
            let origin = units.map_window(Rect::new(bounds.left, bounds.top, bounds.left, bounds.top))?;
            let right = origin.left.checked_add(size.x).ok_or(Error::InvalidParameter)?;
            let bottom = origin.top.checked_add(size.y).ok_or(Error::InvalidParameter)?;
            (Rect::new(origin.left, origin.top, right, bottom),
                self.load_icon(Some(resources), None, control.title, profile)?)
        } else {
            (units.map_window(bounds)?, None)
        };
        let visible = control.style & WS_VISIBLE != 0;
        if let Some(class) = class.filter(|&class| self.is_application_class(class)) {
            self.create_child_window_with_data(
                crate::WindowSpec {
                    class,
                    parent: Some(dialog),
                    rect,
                    title: text,
                    visible,
                },
                control.id,
                control.style & crate::windows::CREATION_STYLES,
                control.creation_data,
            )?;
            return Ok(());
        }
        let child = match class {
            Some(ClassHandle::BUTTON) => self.insert_button(ButtonSpec {
                parent: dialog,
                rect,
                text,
                visible,
                id: control.id,
                kind: ButtonKind::from_style(control.style)?,
            })?,
            Some(ClassHandle::EDIT) if control.style & (0xff7f & !(crate::edit::ES_ALIGNMENT | crate::ES_NOHIDESEL | crate::ES_AUTOVSCROLL | crate::ES_MULTILINE)) == 0 => {
                self.insert_edit(EditSpec {
                    parent: dialog,
                    rect,
                    text,
                    visible,
                    id: control.id,
                }, control.style)?
            }
            Some(ClassHandle::STATIC) => self.insert_static(StaticSpec {
                parent: dialog,
                rect,
                text,
                visible,
                kind: StaticKind::from_style(control.style, icon)?,
            }, Some(control.id))?,
            Some(ClassHandle::LISTBOX) if control.style & 0xfff0 == 0 => {
                self.insert_listbox(crate::ListBoxSpec {
                    parent: dialog,
                    rect,
                    visible,
                    id: control.id,
                    style: crate::ListBoxStyle::from_bits(control.style),
                }, control.style & crate::WS_BORDER != 0)?
            }
            Some(ClassHandle::SCROLLBAR) => self.insert_styled_scrollbar(
                dialog, rect, control.id, control.style & 0xffff, visible,
            )?,
            _ => return Err(Error::Unsupported),
        };
        let title = match class {
            Some(ClassHandle::LISTBOX | ClassHandle::SCROLLBAR) => b"",
            _ => text,
        };
        let node = self.window_mut(child)?;
        // LISTBOX manages its vertical scrollbar as control state.
        let control_frame = if class == Some(ClassHandle::LISTBOX) { !crate::WS_VSCROLL } else { u32::MAX };
        node.apply_creation_style(control.style & !0xffff & !WS_POPUP & control_frame);
        if class == Some(ClassHandle::SCROLLBAR) {
            // Alignment affects the initial rectangle and is independent of the current extent.
            node.style_metadata |= control.style & crate::scrollbar::SBS_ALIGN;
        }
        self.finish_control_creation(child, title, visible, control.creation_data)?;
        Ok(())
    }

    /// Set tab-stop and group-start styles for an application-created child.
    pub fn set_dialog_navigation(
        &mut self,
        window: WindowHandle,
        tab_stop: bool,
        group_start: bool,
    ) -> Result<(), Error> {
        if !self.window(window)?.is_child_window() {
            return Err(Error::InvalidWindow);
        }
        let node = self.window_mut(window)?;
        node.dialog_tab = tab_stop;
        node.dialog_group = group_start;
        Ok(())
    }

    fn dialog_tabs(
        &self,
        dialog: WindowHandle,
    ) -> impl DoubleEndedIterator<Item = WindowHandle> + '_ {
        self.children(dialog).filter(|&handle| {
            self.window(handle).is_ok_and(|node| {
                node.dialog_tab && node.visible && node.enabled && !node.destroying && !node.is_input_transparent()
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
            return self.dispatch_dialog_message(message);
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
        self.dispatch_dialog_message(message)
    }

    fn dispatch_dialog_message(&mut self, message: Message) -> Result<bool, Error> {
        self.translate_queued_key(&message);
        self.dispatch_message(message)?;
        Ok(true)
    }

    fn focus_dialog_control(&mut self, window: WindowHandle) -> Result<(), Error> {
        if self.send_message(window, WM_GETDLGCODE, 0, 0)? & DLG_HASSETSEL != 0
            && self.is_window(window)
        {
            self.send_message(window, EM_SETSEL, 0, 0x7fff_0000)?;
        }
        if self.check_focus_target(Some(window)).is_ok() {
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
        if !self.is_input_enabled(dialog) || !self.is_window_content_displayed(dialog) {
            return Ok(());
        }
        let mut original = target;
        while original != dialog {
            let Some(parent) = self.child_parent(original)? else {
                return Ok(());
            };
            if parent == dialog {
                break;
            }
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
            if self.is_input_enabled(handle)
                && self.is_window_content_displayed(handle)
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

    fn save_dialog_focus(&mut self, dialog: WindowHandle) -> bool {
        let focus = self.get_focus().filter(|&focus| focus == dialog || self.is_child(dialog, focus));
        if let Ok(window) = self.window_mut(dialog) {
            if let Some(state) = window.dialog.as_mut().filter(|state| state.saved_focus.is_none()) {
                state.saved_focus = focus;
                return true;
            }
        }
        false
    }

    /// Set the result returned by the dialog window procedure.
    pub fn set_dialog_message_result(
        &mut self,
        dialog: WindowHandle,
        result: i32,
    ) -> Result<i32, Error> {
        let state = self.window_mut(dialog)?.dialog.as_mut().ok_or(Error::InvalidParameter)?;
        Ok(core::mem::replace(&mut state.message_result, result))
    }

    fn dialog_message_result(&self, window: Option<WindowHandle>) -> i32 {
        window
            .and_then(|handle| self.window(handle).ok())
            .and_then(|window| window.dialog)
            .map_or(0, |dialog| dialog.message_result)
    }

    /// Run the default dialog procedure from an application dialog class.
    pub fn def_dialog_proc(&mut self, message: Message) -> i32 {
        let callback = message.window
            .and_then(|handle| self.window_mut(handle).ok())
            .and_then(|window| window.dialog.as_mut())
            .and_then(|dialog| {
                dialog.message_result = 0;
                dialog.procedure
            });
        if let Some(callback) = callback {
            let reply = callback(self, message);
            if message.id == WM_INITDIALOG {
                return reply;
            }
            if reply != 0 {
                return self.dialog_message_result(message.window);
            }
        }
        match message.id {
            WM_INITDIALOG => 1,
            crate::WM_ERASEBKGND if message.window.is_some_and(|window| {
                self.window(window).is_ok_and(|node| node.dialog.is_some() && node.message_box.is_none())
            }) => {
                self.defer_dialog_erase(message.window.unwrap(), message.wparam);
                0
            }
            crate::WM_ACTIVATE => {
                if let Some(dialog) = message.window {
                    if message.wparam == 0 {
                        self.save_dialog_focus(dialog);
                    } else {
                        let focus = self.window_mut(dialog).ok().and_then(|window| window.dialog.as_mut())
                            .and_then(|state| state.saved_focus.take());
                        let focus_already_inside = self.get_focus().is_some_and(|focus| focus == dialog || self.is_child(dialog, focus));
                        if let Some(focus) = focus.filter(|&focus| !focus_already_inside && self.check_focus_target(Some(focus)).is_ok()) {
                            let _ = self.restore_focus(focus);
                        }
                    }
                }
                self.dialog_message_result(message.window)
            }
            crate::WM_SHOWWINDOW => {
                if let Some(dialog) = message.window {
                    let saving_focus = message.wparam == 0 && self.save_dialog_focus(dialog);
                    if !saving_focus && message.lparam != 0 && self.modal_result(dialog).is_some() {
                        return self.dialog_message_result(Some(dialog));
                    }
                }
                self.def_window_proc(message)
            }
            WM_CLOSE => {
                let Some(window) = message.window.filter(|&window| self.is_window(window)) else {
                    return 0;
                };
                let modal = self.is_modal_dialog(window);
                if let Some(callback) = self.get_dialog_procedure(window).ok().flatten() {
                    let cancel = self.stamp(Message::window(window, WM_COMMAND, IDCANCEL, 0));
                    callback(self, cancel);
                } else if !modal {
                    return self.def_window_proc(message);
                }
                if modal && self.is_window(window) && self.modal_result(window).is_none() {
                    let _ = self.end_dialog(window, IDCANCEL as i32);
                }
                self.dialog_message_result(Some(window))
            }
            _ => self.def_window_proc(message),
        }
    }
}

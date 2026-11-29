use dcpu32_gdi::Region;

use crate::{
    ButtonKind, ButtonSpec, ClassHandle, EditSpec, Error, Message, Name, Point, Rect, StaticKind,
    StaticSpec, TextAlignment, User, Window, WindowHandle, WindowProc, MAX_WINDOWS, SC_CLOSE,
    SC_MOUSEMENU, WM_ACTIVATE, WM_CLOSE, WM_CREATE, WM_DESTROY, WM_ENABLE, WM_GETTEXTLENGTH,
    WM_KILLFOCUS, WM_LBUTTONDOWN, WM_MOVE, WM_PAINT, WM_SETFOCUS, WM_SHOWWINDOW, WM_SIZE,
    WM_SYSCOMMAND,
};

#[derive(Clone, Copy)]
pub struct Class {
    pub procedure: WindowProc,
}

#[derive(Clone, Copy)]
pub struct WindowSpec<'a> {
    pub class: ClassHandle,
    pub parent: Option<WindowHandle>,
    /// Bounds in the parent's client coordinates, or in desktop coordinates.
    pub rect: Rect,
    pub title: &'a [u8],
    pub visible: bool,
}

const BUILTIN_CLASSES: [(ClassHandle, &(Name<{ crate::MAX_CLASS_NAME_BYTES }>, Class)); 6] = [
    (ClassHandle::EDIT, &crate::edit::EDIT_CLASS),
    (ClassHandle::BUTTON, &crate::button::BUTTON_CLASS),
    (ClassHandle::STATIC, &crate::static_control::STATIC_CLASS),
    (ClassHandle::DIALOG, &crate::dialog::DIALOG_CLASS),
    (ClassHandle::LISTBOX, &crate::listbox::LISTBOX_CLASS),
    (ClassHandle::SCROLLBAR, &crate::scrollbar::SCROLLBAR_CLASS),
];

impl User {
    fn class(
        &self,
        class: ClassHandle,
    ) -> Result<&(Name<{ crate::MAX_CLASS_NAME_BYTES }>, Class), Error> {
        if let Some((_, entry)) = BUILTIN_CLASSES.iter().find(|(handle, _)| *handle == class) {
            return Ok(entry);
        }
        self.classes
            .get(class.0 as usize - 1)
            .and_then(Option::as_ref)
            .ok_or(Error::InvalidClass)
    }

    pub fn register_class(&mut self, name: &[u8], class: Class) -> Result<ClassHandle, Error> {
        if name.is_empty() {
            return Err(Error::InvalidParameter);
        }
        if self.find_class(name).is_some() {
            return Err(Error::NameInUse);
        }
        let name = Name::new(name)?;
        let index = self
            .classes
            .iter()
            .position(Option::is_none)
            .ok_or(Error::Capacity)?;
        self.classes[index] = Some((name, class));
        Ok(ClassHandle(index as u32 + 1))
    }

    pub fn find_class(&self, name: &[u8]) -> Option<ClassHandle> {
        if let Some((handle, _)) = BUILTIN_CLASSES
            .iter()
            .find(|(_, (stored, _))| stored.as_bytes().eq_ignore_ascii_case(name))
        {
            return Some(*handle);
        }
        self.classes
            .iter()
            .position(|entry| {
                entry
                    .as_ref()
                    .is_some_and(|(stored, _)| stored.as_bytes().eq_ignore_ascii_case(name))
            })
            .map(|index| ClassHandle(index as u32 + 1))
    }

    pub fn get_class_name(&self, window: WindowHandle) -> Result<&[u8], Error> {
        match self.window(window)?.class {
            Some(class) => Ok(self.class(class)?.0.as_bytes()),
            None if window == WindowHandle::DESKTOP => Ok(b"Desktop"),
            None => Ok(b"Menu"),
        }
    }

    pub fn create_window(&mut self, spec: WindowSpec<'_>) -> Result<WindowHandle, Error> {
        if spec.class == ClassHandle::EDIT {
            return self.create_edit(EditSpec {
                parent: spec.parent.ok_or(Error::InvalidWindow)?,
                rect: spec.rect,
                text: spec.title,
                visible: spec.visible,
                id: 0,
            });
        }
        if spec.class == ClassHandle::BUTTON {
            return self.create_button(ButtonSpec {
                parent: spec.parent.ok_or(Error::InvalidWindow)?,
                rect: spec.rect,
                text: spec.title,
                visible: spec.visible,
                id: 0,
                kind: ButtonKind::Push,
            });
        }
        if spec.class == ClassHandle::STATIC {
            return self.create_static(StaticSpec {
                parent: spec.parent.ok_or(Error::InvalidWindow)?,
                rect: spec.rect,
                text: spec.title,
                visible: spec.visible,
                kind: StaticKind::Text(TextAlignment::Left),
            });
        }
        if spec.class == ClassHandle::LISTBOX {
            return self.create_listbox(crate::ListBoxSpec {
                parent: spec.parent.ok_or(Error::InvalidWindow)?,
                rect: spec.rect,
                visible: spec.visible,
                id: 0,
                style: crate::ListBoxStyle::default(),
            });
        }
        if spec.class == ClassHandle::SCROLLBAR {
            return self.create_scrollbar(crate::ScrollBarSpec {
                parent: spec.parent.ok_or(Error::InvalidWindow)?,
                rect: spec.rect,
                visible: spec.visible,
                id: 0,
                orientation: crate::ScrollOrientation::Horizontal,
            });
        }
        let procedure = self.class(spec.class)?.1.procedure;
        let title = Name::new(spec.title)?;
        let parent = spec.parent.unwrap_or(WindowHandle::DESKTOP);
        let handle = self.insert_window(Some(spec.class), parent, spec.rect, title)?;
        let created = procedure(self, Message::window(handle, WM_CREATE, 0, 0));
        self.window(handle)?;
        if created == -1 {
            self.destroy_window(handle)?;
            return Err(Error::InvalidParameter);
        }
        if spec.visible {
            self.show_window(handle, true)?;
        }
        self.window(handle)?;
        Ok(handle)
    }

    pub(crate) fn insert_window(
        &mut self,
        class: Option<ClassHandle>,
        parent: WindowHandle,
        rect: Rect,
        title: Name<{ crate::MAX_TITLE_BYTES }>,
    ) -> Result<WindowHandle, Error> {
        let parent_window = self.window(parent)?;
        if parent_window.destroying || parent_window.static_kind.is_some() {
            return Err(Error::InvalidWindow);
        }
        check_rect(rect)?;
        let offset = origin(self.client_screen_rect(parent)?);
        translate_rect(rect, i64::from(offset.x), i64::from(offset.y))?;
        let slot = self
            .windows
            .iter()
            .position(Option::is_none)
            .ok_or(Error::Capacity)?;
        let handle = WindowHandle(self.next_handle);
        self.next_handle = self.next_handle.checked_add(1).ok_or(Error::Capacity)?;
        self.windows[slot] = Some(Window {
            handle,
            class,
            parent,
            rect,
            title,
            damage: Region::EMPTY,
            erase: false,
            visible: false,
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
        // Every occupied entry in the ordering has a live non-desktop window.
        let end = self.order.iter().position(Option::is_none).unwrap();
        let index = end - usize::from(self.menu_popup.is_some());
        self.order.copy_within(index..end, index + 1);
        self.order[index] = Some(handle);
        Ok(handle)
    }

    pub fn destroy_window(&mut self, handle: WindowHandle) -> Result<(), Error> {
        if handle == WindowHandle::DESKTOP || self.window(handle)?.destroying {
            return Err(Error::InvalidWindow);
        }
        self.window_mut(handle)?.destroying = true;
        self.release_window_caret(handle);
        if self.menu_popup.is_some_and(|popup| popup.window == handle) {
            self.menu_popup = None;
        }
        self.release_unavailable_input();
        self.notify(handle, WM_DESTROY, 0);
        let order = self.order;
        for child in order.into_iter().flatten().rev() {
            if self.window(child).is_ok_and(|window| {
                !window.destroying
                    && (window.parent == handle
                        || window
                            .dialog
                            .is_some_and(|dialog| dialog.owner == Some(handle)))
            }) {
                self.destroy_window(child)?;
            }
        }
        self.destroy_window_menu(handle)?;
        self.release_listbox(handle);
        let slot = self
            .windows
            .iter_mut()
            .find(|entry| entry.as_ref().is_some_and(|window| window.handle == handle))
            .unwrap();
        *slot = None;
        let index = self
            .order
            .iter()
            .position(|entry| *entry == Some(handle))
            .unwrap();
        self.order.copy_within(index + 1.., index);
        self.order[MAX_WINDOWS - 1] = None;
        self.discard_window_messages(handle);
        self.invalidate_desktop();
        Ok(())
    }

    pub fn is_window(&self, handle: WindowHandle) -> bool {
        self.window(handle).is_ok()
    }

    pub fn get_parent(&self, handle: WindowHandle) -> Result<Option<WindowHandle>, Error> {
        let parent = self.window(handle)?.parent;
        Ok((parent != WindowHandle::DESKTOP).then_some(parent))
    }

    pub fn is_child(&self, parent: WindowHandle, mut child: WindowHandle) -> bool {
        while child != WindowHandle::DESKTOP {
            let Ok(window) = self.window(child) else {
                return false;
            };
            child = window.parent;
            if child == parent {
                return true;
            }
        }
        false
    }

    pub(crate) fn validate_child_geometry(&self, parent: WindowHandle) -> Result<(), Error> {
        for window in self.windows.iter().flatten() {
            if self.is_child(parent, window.handle) {
                self.get_window_rect(window.handle)?;
            }
        }
        Ok(())
    }

    pub fn get_window_rect(&self, handle: WindowHandle) -> Result<Rect, Error> {
        self.window_rect_with_move(handle, None)
    }

    fn window_rect_with_move(
        &self,
        mut handle: WindowHandle,
        replacement: Option<(WindowHandle, Rect)>,
    ) -> Result<Rect, Error> {
        let position = |window: &Window| match replacement {
            Some((handle, rect)) if handle == window.handle => rect,
            _ => window.rect,
        };
        let window = self.window(handle)?;
        let rect = position(window);
        let (mut x, mut y) = (0i64, 0i64);
        while handle != WindowHandle::DESKTOP {
            handle = self.window(handle)?.parent;
            let parent = self.window(handle)?;
            let parent_rect = position(parent);
            x += i64::from(parent_rect.left);
            y += i64::from(parent_rect.top) + i64::from(parent.menu_bar_height_at(parent_rect));
        }
        translate_rect(rect, x, y)
    }

    pub fn get_client_rect(&self, handle: WindowHandle) -> Result<Rect, Error> {
        Ok(self.window(handle)?.client_rect())
    }

    pub(crate) fn client_screen_rect(&self, handle: WindowHandle) -> Result<Rect, Error> {
        let mut bounds = self.get_window_rect(handle)?;
        let window = self.window(handle)?;
        bounds.top += window.menu_bar_height_at(window.rect);
        Ok(bounds)
    }

    pub fn client_to_screen(&self, handle: WindowHandle, point: Point) -> Result<Point, Error> {
        let offset = origin(self.client_screen_rect(handle)?);
        Ok(Point::new(add(point.x, offset.x)?, add(point.y, offset.y)?))
    }

    pub fn screen_to_client(&self, handle: WindowHandle, point: Point) -> Result<Point, Error> {
        let offset = origin(self.client_screen_rect(handle)?);
        let sub =
            |value: i32, offset: i32| value.checked_sub(offset).ok_or(Error::InvalidParameter);
        Ok(Point::new(sub(point.x, offset.x)?, sub(point.y, offset.y)?))
    }

    pub fn move_window(&mut self, handle: WindowHandle, rect: Rect) -> Result<(), Error> {
        self.check_application_window(handle)?;
        check_rect(rect)?;
        for window in self.windows.iter().flatten() {
            if window.handle == handle || self.is_child(handle, window.handle) {
                self.window_rect_with_move(window.handle, Some((handle, rect)))?;
            }
        }
        let window = self.window_mut(handle)?;
        let previous_client = window.client_rect();
        let previous = core::mem::replace(&mut window.rect, rect);
        let client = window.client_rect();
        if previous != rect {
            if self.menu_popup.is_some_and(|popup| popup.owner == handle) {
                self.end_menu();
            }
            self.invalidate_desktop();
            if origin(previous) != origin(rect) {
                self.notify_point(handle, WM_MOVE, origin(rect));
            }
            if previous_client != client {
                self.notify_point(handle, WM_SIZE, Point::new(client.right, client.bottom));
            }
        }
        Ok(())
    }

    pub fn show_window(&mut self, handle: WindowHandle, show: bool) -> Result<bool, Error> {
        self.check_application_window(handle)?;
        let previous = core::mem::replace(&mut self.window_mut(handle)?.visible, show);
        if show != previous {
            self.invalidate_desktop();
            self.release_unavailable_input();
            self.notify(handle, WM_SHOWWINDOW, u32::from(show));
        }
        Ok(previous)
    }

    pub fn enable_window(&mut self, handle: WindowHandle, enable: bool) -> Result<bool, Error> {
        self.check_application_window(handle)?;
        let previous = core::mem::replace(&mut self.window_mut(handle)?.enabled, enable);
        if enable != previous {
            self.release_unavailable_input();
            self.notify(handle, WM_ENABLE, u32::from(enable));
            if self.is_window(handle) {
                self.invalidate_rect(handle, None, true)?;
            }
        }
        Ok(previous)
    }

    pub fn is_window_visible(&self, handle: WindowHandle) -> bool {
        self.ancestry_all(handle, |window| window.visible && !window.destroying)
    }

    pub fn is_window_enabled(&self, handle: WindowHandle) -> bool {
        self.ancestry_all(handle, |window| window.enabled && !window.destroying)
    }

    fn ancestry_all(&self, mut handle: WindowHandle, test: impl Fn(&Window) -> bool) -> bool {
        while let Ok(window) = self.window(handle) {
            if !test(window) {
                return false;
            }
            if handle == WindowHandle::DESKTOP {
                return true;
            }
            handle = window.parent;
        }
        false
    }

    pub fn bring_window_to_top(&mut self, handle: WindowHandle) -> Result<(), Error> {
        self.check_application_window(handle)?;
        let index = self
            .order
            .iter()
            .position(|item| *item == Some(handle))
            .unwrap();
        let mut end = self.order.iter().position(Option::is_none).unwrap();
        if self.menu_popup.is_some_and(|popup| popup.window != handle) {
            end -= 1;
        }
        self.order.copy_within(index + 1..end, index);
        self.order[end - 1] = Some(handle);
        self.invalidate_desktop();
        Ok(())
    }

    pub fn children(
        &self,
        parent: WindowHandle,
    ) -> impl DoubleEndedIterator<Item = WindowHandle> + '_ {
        self.order.iter().copied().flatten().filter(move |&child| {
            self.window(child)
                .is_ok_and(|window| window.parent == parent)
        })
    }

    pub fn window_from_point(&self, point: Point) -> Option<WindowHandle> {
        let mut parent = WindowHandle::DESKTOP;
        if !self.get_window_rect(parent).ok()?.contains(point) {
            return None;
        }
        loop {
            if !self.client_screen_rect(parent).ok()?.contains(point) {
                return Some(parent);
            }
            let child = self.children(parent).rev().find(|&child| {
                self.window(child)
                    .is_ok_and(|window| window.static_kind.is_none())
                    && self.is_window_visible(child)
                    && self
                        .get_window_rect(child)
                        .is_ok_and(|rect| rect.contains(point))
            });
            match child {
                Some(child) => parent = child,
                None => return Some(parent),
            }
        }
    }

    pub fn get_window_text(&self, handle: WindowHandle) -> Result<&[u8], Error> {
        let window = self.window(handle)?;
        Ok(window
            .edit
            .as_ref()
            .map_or_else(|| window.title.as_bytes(), |edit| edit.text.as_bytes()))
    }

    pub fn set_window_text(&mut self, handle: WindowHandle, title: &[u8]) -> Result<(), Error> {
        if self.window(handle)?.edit.is_some() {
            return self.set_edit_text(handle, title);
        }
        self.window_mut(handle)?.title = Name::new(title)?;
        self.invalidate_rect(handle, None, true)
    }

    pub fn get_window_text_length(&self, handle: WindowHandle) -> Result<u32, Error> {
        Ok(self.get_window_text(handle)?.len() as u32)
    }

    pub fn window_data(&self, handle: WindowHandle) -> Result<u32, Error> {
        Ok(self.window(handle)?.data)
    }

    pub fn set_window_data(&mut self, handle: WindowHandle, value: u32) -> Result<u32, Error> {
        Ok(core::mem::replace(
            &mut self.window_mut(handle)?.data,
            value,
        ))
    }

    pub fn get_focus(&self) -> Option<WindowHandle> {
        self.focus
    }

    pub fn set_focus(
        &mut self,
        handle: Option<WindowHandle>,
    ) -> Result<Option<WindowHandle>, Error> {
        self.check_input_target(handle)?;
        let previous = core::mem::replace(&mut self.focus, handle);
        if previous != handle {
            if let Some(previous) = previous {
                self.notify(previous, WM_KILLFOCUS, raw_handle(handle));
            }
            if let Some(handle) = handle.filter(|handle| Some(*handle) == self.focus) {
                self.notify(handle, WM_SETFOCUS, raw_handle(previous));
            }
        }
        Ok(previous)
    }

    pub fn get_active_window(&self) -> Option<WindowHandle> {
        self.active
    }

    pub fn set_active_window(
        &mut self,
        handle: Option<WindowHandle>,
    ) -> Result<Option<WindowHandle>, Error> {
        self.check_input_target(handle)?;
        if let Some(handle) = handle {
            if self.get_parent(handle)?.is_some() {
                return Err(Error::InvalidWindow);
            }
        }
        let previous = core::mem::replace(&mut self.active, handle);
        if previous != handle {
            if let Some(previous) = previous {
                let _ = self.send_message(previous, WM_ACTIVATE, 0, raw_handle(handle) as i32);
            }
            if let Some(handle) = handle.filter(|handle| Some(*handle) == self.active) {
                let _ = self.send_message(handle, WM_ACTIVATE, 1, raw_handle(previous) as i32);
            }
        }
        Ok(previous)
    }

    pub fn get_capture(&self) -> Option<WindowHandle> {
        self.capture
    }

    pub fn set_capture(&mut self, handle: WindowHandle) -> Result<Option<WindowHandle>, Error> {
        self.check_input_target(Some(handle))?;
        let previous = self.capture.replace(handle);
        if let Some(previous) = previous.filter(|previous| *previous != handle) {
            self.button_capture_lost(previous);
            self.listbox_capture_lost(previous);
            self.scrollbar_capture_lost(previous);
        }
        self.cancel_unavailable_menu();
        Ok(previous)
    }

    pub fn release_capture(&mut self) -> Option<WindowHandle> {
        let previous = self.capture.take();
        if let Some(previous) = previous {
            self.button_capture_lost(previous);
            self.listbox_capture_lost(previous);
            self.scrollbar_capture_lost(previous);
        }
        self.cancel_unavailable_menu();
        previous
    }

    fn check_input_target(&self, handle: Option<WindowHandle>) -> Result<(), Error> {
        if let Some(handle) = handle {
            self.check_application_window(handle)?;
            if self.window(handle)?.static_kind.is_some()
                || !self.is_window_visible(handle)
                || !self.is_window_enabled(handle)
            {
                return Err(Error::InvalidWindow);
            }
        }
        Ok(())
    }

    fn release_unavailable_input(&mut self) {
        self.cancel_unavailable_menu();
        if self.check_input_target(self.focus).is_err() {
            let _ = self.set_focus(None);
        }
        if self.check_input_target(self.capture).is_err() {
            self.release_capture();
        }
        if self.check_input_target(self.active).is_err() {
            let _ = self.set_active_window(None);
        }
    }

    fn check_application_window(&self, handle: WindowHandle) -> Result<(), Error> {
        if handle == WindowHandle::DESKTOP {
            return Err(Error::InvalidWindow);
        }
        self.window(handle).map(|_| ())
    }

    pub fn dispatch_message(&mut self, message: Message) -> Result<i32, Error> {
        let Some(handle) = message.window else {
            return Ok(0);
        };
        if self.menu_popup.is_some_and(|popup| popup.window == handle)
            && self.dispatch_menu_popup(message)?
        {
            return Ok(0);
        }
        match self.window(handle)?.class {
            Some(class) => Ok((self.class(class)?.1.procedure)(self, message)),
            None => Ok(self.def_window_proc(message)),
        }
    }

    pub fn def_window_proc(&mut self, message: Message) -> i32 {
        if let Some(handle) = message.window {
            match message.id {
                WM_GETTEXTLENGTH => return self.get_window_text_length(handle).unwrap_or(0) as i32,
                WM_CLOSE => {
                    let _ = self.destroy_window(handle);
                }
                WM_PAINT => {
                    let _ = self.validate_rect(handle, None);
                    if let Ok(window) = self.window_mut(handle) {
                        window.menu_dirty = false;
                    }
                }
                WM_LBUTTONDOWN => {
                    if self.system_menu_at(handle, message.screen_point) {
                        let _ = self.send_message(handle, WM_SYSCOMMAND, SC_MOUSEMENU, 0);
                    } else {
                        let _ = self.activate_menu_bar_at(handle, message.screen_point);
                    }
                }
                WM_SYSCOMMAND => match message.wparam & !0xf {
                    SC_CLOSE => {
                        let _ = self.send_message(handle, WM_CLOSE, 0, 0);
                    }
                    SC_MOUSEMENU => {
                        let _ = self.open_system_menu(handle);
                    }
                    _ => {}
                },
                _ => {}
            }
        }
        0
    }

    fn notify(&mut self, handle: WindowHandle, id: u32, wparam: u32) {
        let _ = self.send_message(handle, id, wparam, 0);
    }

    fn notify_point(&mut self, handle: WindowHandle, id: u32, point: Point) {
        let mut message = Message::window(handle, id, 0, 0);
        message.client_point = point;
        let _ = self.dispatch_message(message);
    }
}

fn raw_handle(handle: Option<WindowHandle>) -> u32 {
    handle.map_or(0, WindowHandle::raw)
}

pub(crate) const fn origin(rect: Rect) -> Point {
    Point::new(rect.left, rect.top)
}

impl Window {
    pub(crate) fn client_rect(&self) -> Rect {
        Rect::new(
            0,
            0,
            self.rect.right - self.rect.left,
            self.rect.bottom - self.rect.top - self.menu_bar_height_at(self.rect),
        )
    }
}

fn add(a: i32, b: i32) -> Result<i32, Error> {
    a.checked_add(b).ok_or(Error::InvalidParameter)
}

fn check_rect(rect: Rect) -> Result<(), Error> {
    if rect.is_empty()
        || rect.right.checked_sub(rect.left).is_none()
        || rect.bottom.checked_sub(rect.top).is_none()
    {
        return Err(Error::InvalidParameter);
    }
    Ok(())
}

fn translate_rect(rect: Rect, x: i64, y: i64) -> Result<Rect, Error> {
    let offset = |coordinate, delta| {
        i32::try_from(i64::from(coordinate) + delta).map_err(|_| Error::InvalidParameter)
    };
    Ok(Rect::new(
        offset(rect.left, x)?,
        offset(rect.top, y)?,
        offset(rect.right, x)?,
        offset(rect.bottom, y)?,
    ))
}

use dcpu32_gdi::{BrushHandle, Gdi, Object, Region};

use crate::{
    ButtonKind, ButtonSpec, ClassDcStyle, ClassHandle, CursorHandle, EditSpec, Error,
    IconHandle, Message, Name, Point, Rect, StaticKind, StaticSpec, TextAlignment, User,
    Window, WindowHandle, WindowProc, MAX_WINDOWS, SC_CLOSE, SC_ICON, SC_MOUSEMENU, SC_ZOOM,
    WM_ACTIVATE, WM_CLOSE, WM_CREATE, WM_DESTROY, WM_ENABLE, WM_GETTEXTLENGTH, WM_KILLFOCUS,
    WM_LBUTTONDOWN, WM_MOVE, WM_PAINT, WM_SETFOCUS, WM_SHOWWINDOW, WM_SIZE, WM_SYSCOMMAND,
};

mod metadata;

pub(crate) use metadata::{
    ExtraBytes, WS_DISABLED, WS_GROUP, WS_POPUP, WS_TABSTOP, WS_VISIBLE,
};
pub use metadata::{
    GCW_CBCLSEXTRA, GCW_CBWNDEXTRA, GCW_HBRBACKGROUND, GCW_HCURSOR, GCW_HICON, GCW_STYLE,
    GWL_STYLE, GWW_HWNDPARENT, GWW_ID, MAX_EXTRA_BYTES,
};

pub const WS_BORDER: u32 = 0x0080_0000;
pub const WS_DLGFRAME: u32 = 0x0040_0000;
pub const WS_CAPTION: u32 = WS_BORDER | WS_DLGFRAME;
pub const WS_SIZEBOX: u32 = 0x0004_0000;
pub const WS_HSCROLL: u32 = 0x0010_0000;
pub const WS_VSCROLL: u32 = 0x0020_0000;
const FRAME_STYLES: u32 = WS_CAPTION | WS_SIZEBOX | WS_HSCROLL | WS_VSCROLL;

struct FrameInsets {
    side: i32,
    top: i32,
    bottom: i32,
}

impl FrameInsets {
    fn for_style(style: u32) -> Self {
        use crate::{
            rects::FRAME_STROKE,
            system_metrics::{CAPTION_HEIGHT, DIALOG_FRAME_STROKE},
        };
        let frame = style & WS_CAPTION;
        let side = match frame {
            WS_CAPTION | WS_BORDER => FRAME_STROKE,
            WS_DLGFRAME => DIALOG_FRAME_STROKE,
            _ => 0,
        };
        Self {
            side,
            top: if frame == WS_CAPTION {
                CAPTION_HEIGHT
            } else {
                side
            },
            bottom: side,
        }
    }

    fn content(self, rect: Rect) -> Rect {
        // Clamp each inset to the available extent before adding it to a
        // coordinate. Very small windows can have an empty client area.
        let left = rect.left + self.side.min(rect.right - rect.left);
        let top = rect.top + self.top.min(rect.bottom - rect.top);
        Rect::new(
            left,
            top,
            rect.right - self.side.min(rect.right - left),
            rect.bottom - self.bottom.min(rect.bottom - top),
        )
    }
}

#[derive(Clone, Copy)]
pub struct Class {
    pub procedure: WindowProc,
}

#[derive(Clone, Copy, Default)]
pub struct WindowTextHandlers {
    /// Return the control's text without a terminating NUL.
    pub read: Option<fn(&User, WindowHandle) -> Result<&[u8], Error>>,
    /// Store the text and request any repaint needed by the control.
    pub write: Option<fn(&mut User, WindowHandle, &[u8]) -> Result<(), Error>>,
}

#[derive(Clone, Copy)]
pub(crate) struct RegisteredClass {
    definition: (Name<{ crate::MAX_CLASS_NAME_BYTES }>, Class),
    dc_style: ClassDcStyle,
    background: Option<BrushHandle>,
    icon: Option<IconHandle>,
    cursor: Option<CursorHandle>,
    text: WindowTextHandlers,
    double_clicks: bool,
    extra: ExtraBytes,
    window_extra_bytes: u32,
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

#[derive(Clone, Copy, Eq, PartialEq)]
enum TopLevelGroup {
    Tiled,
    Iconic,
    Popup,
    HiddenPopup,
}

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
            .map(|entry| &entry.definition)
            .ok_or(Error::InvalidClass)
    }

    pub fn register_class(&mut self, name: &[u8], class: Class) -> Result<ClassHandle, Error> {
        self.register_class_with_dc_style(name, class, ClassDcStyle::Common)
    }

    pub fn register_class_with_dc_style(
        &mut self,
        name: &[u8],
        class: Class,
        dc_style: ClassDcStyle,
    ) -> Result<ClassHandle, Error> {
        self.register_class_with_extra(
            name,
            class,
            dc_style,
            0,
            ExtraBytes::DEFAULT_WINDOW.len(),
        )
    }

    /// Reserve zero-initialized class bytes and separate bytes in each window.
    pub fn register_class_with_extra(
        &mut self,
        name: &[u8],
        class: Class,
        dc_style: ClassDcStyle,
        class_bytes: u32,
        window_bytes: u32,
    ) -> Result<ClassHandle, Error> {
        if name.is_empty() {
            return Err(Error::InvalidParameter);
        }
        let extra = ExtraBytes::new(class_bytes)?;
        let window_extra_bytes = ExtraBytes::new(window_bytes)?.len();
        if self.find_class(name).is_some() {
            return Err(Error::NameInUse);
        }
        let name = Name::new(name)?;
        let index = self
            .classes
            .iter()
            .position(Option::is_none)
            .ok_or(Error::Capacity)?;
        self.classes[index] = Some(RegisteredClass {
            definition: (name, class),
            dc_style,
            background: None,
            icon: None,
            cursor: None,
            text: WindowTextHandlers::default(),
            double_clicks: false,
            extra,
            window_extra_bytes,
        });
        Ok(ClassHandle(index as u32 + 1))
    }

    pub(crate) fn class_dc_style(&self, class: ClassHandle) -> ClassDcStyle {
        self.classes
            .get(class.0 as usize - 1)
            .and_then(|entry| entry.as_ref())
            .map_or(ClassDcStyle::Common, |entry| entry.dc_style)
    }

    /// Install native typed handlers for this class's text operations.
    /// Missing handlers use the default window or EDIT storage.
    pub fn set_class_text_handlers(
        &mut self,
        class: ClassHandle,
        handlers: WindowTextHandlers,
    ) -> Result<(), Error> {
        self.classes
            .get_mut(class.0 as usize - 1)
            .and_then(Option::as_mut)
            .ok_or(Error::InvalidClass)?
            .text = handlers;
        Ok(())
    }

    fn text_handlers(&self, window: WindowHandle) -> Result<WindowTextHandlers, Error> {
        Ok(self
            .window(window)?
            .class
            .and_then(|class| {
                self.classes
                    .get(class.0 as usize - 1)?
                    .as_ref()
                    .map(|registered| registered.text)
            })
            .unwrap_or_default())
    }

    pub(crate) fn is_application_class(&self, class: ClassHandle) -> bool {
        self.classes
            .get(class.0 as usize - 1)
            .is_some_and(Option::is_some)
    }

    /// Enable automatic client double-click messages for an application class.
    pub fn set_class_double_clicks(
        &mut self,
        class: ClassHandle,
        enabled: bool,
    ) -> Result<(), Error> {
        self.application_class_mut(class)?.double_clicks = enabled;
        Ok(())
    }

    pub(crate) fn receives_double_clicks(&self, window: WindowHandle) -> bool {
        self.is_iconic(window)
            || self
                .window(window)
                .ok()
                .and_then(|node| node.class)
                .is_some_and(|class| {
                    matches!(class, ClassHandle::LISTBOX | ClassHandle::SCROLLBAR)
                        || self
                            .classes
                            .get(class.0 as usize - 1)
                            .and_then(Option::as_ref)
                            .is_some_and(|registered| registered.double_clicks)
                })
    }

    /// Set the brush used by DefWindowProc to erase this class's background.
    /// Keep the selected brush alive while it is installed in the class.
    pub fn set_class_background_brush(
        &mut self,
        class: ClassHandle,
        brush: Option<BrushHandle>,
        gdi: &Gdi<'_>,
    ) -> Result<Option<BrushHandle>, Error> {
        let class = self.application_class_mut(class)?;
        if let Some(brush) = brush {
            gdi.get_object(Object::Brush(brush))?;
        }
        Ok(core::mem::replace(&mut class.background, brush))
    }

    pub(crate) fn class_background_brush(&self, window: WindowHandle) -> Option<BrushHandle> {
        let class = self.window(window).ok()?.class?;
        self.classes.get(class.0 as usize - 1)?.as_ref()?.background
    }

    /// Set the icon used by the class when its windows are minimized.
    pub fn set_class_icon(
        &mut self,
        class: ClassHandle,
        icon: Option<IconHandle>,
    ) -> Result<Option<IconHandle>, Error> {
        if let Some(icon) = icon {
            self.icon(icon)?;
        }
        let previous = core::mem::replace(&mut self.application_class_mut(class)?.icon, icon);
        if previous != icon {
            self.invalidate_desktop();
        }
        Ok(previous)
    }

    pub(crate) fn class_icon(
        &self,
        window: WindowHandle,
    ) -> Option<&crate::masked_image::MaskedImage> {
        let class = self.window(window).ok()?.class?;
        let icon = self.classes.get(class.0 as usize - 1)?.as_ref()?.icon?;
        self.icon(icon).ok()
    }

    /// Set the shape selected when mouse input reaches this class's client area.
    pub fn set_class_cursor(
        &mut self,
        class: ClassHandle,
        cursor: Option<CursorHandle>,
    ) -> Result<Option<CursorHandle>, Error> {
        if let Some(cursor) = cursor {
            self.cursor_shape(cursor)?;
        }
        Ok(core::mem::replace(
            &mut self.application_class_mut(class)?.cursor,
            cursor,
        ))
    }

    pub(crate) fn class_cursor(&self, window: WindowHandle) -> Option<CursorHandle> {
        let class = self.window(window).ok()?.class?;
        self.classes.get(class.0 as usize - 1)?.as_ref()?.cursor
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
                entry.as_ref().is_some_and(|entry| {
                    entry.definition.0.as_bytes().eq_ignore_ascii_case(name)
                })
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
        self.create_application_window(spec, false, None, None, 0)
    }

    /// Create an application window whose outer bounds include the requested frame.
    pub fn create_window_with_frame(
        &mut self,
        spec: WindowSpec<'_>,
        frame_style: u32,
    ) -> Result<WindowHandle, Error> {
        check_frame_style(frame_style)?;
        if frame_style == 0 {
            return self.create_window(spec);
        }
        if BUILTIN_CLASSES
            .iter()
            .any(|(class, _)| *class == spec.class)
        {
            return Err(Error::InvalidClass);
        }
        self.create_application_window(spec, false, None, None, frame_style)
    }

    /// Create a top-level popup with an optional owner. The popup has its own
    /// desktop coordinates and is not a child of its owner.
    pub fn create_popup_window(
        &mut self,
        spec: WindowSpec<'_>,
        owner: Option<WindowHandle>,
    ) -> Result<WindowHandle, Error> {
        if spec.parent.is_some() {
            return Err(Error::InvalidParameter);
        }
        if let Some(owner) = owner {
            let node = self.window(owner)?;
            if node.class.is_none() || node.destroying {
                return Err(Error::InvalidWindow);
            }
        }
        if BUILTIN_CLASSES
            .iter()
            .any(|(class, _)| *class == spec.class)
        {
            return Err(Error::InvalidClass);
        }
        self.create_application_window(spec, true, owner, None, 0)
    }

    pub(crate) fn create_dialog_child(
        &mut self,
        spec: WindowSpec<'_>,
        id: u32,
    ) -> Result<WindowHandle, Error> {
        self.create_application_window(spec, false, None, Some(id), 0)
    }

    fn create_application_window(
        &mut self,
        spec: WindowSpec<'_>,
        popup: bool,
        owner: Option<WindowHandle>,
        control_id: Option<u32>,
        frame_style: u32,
    ) -> Result<WindowHandle, Error> {
        let title = Name::new(spec.title)?;
        let parent = spec.parent.unwrap_or(WindowHandle::DESKTOP);
        let handle = self.insert_window(Some(spec.class), parent, spec.rect, title)?;
        let node = self.window_mut(handle)?;
        node.popup = popup;
        node.owner = owner;
        node.control_id = control_id;
        node.frame_style = frame_style;
        node.sync_frame_scrollbars();
        let created = self.dispatch_message(Message::window(handle, WM_CREATE, 0, 0))?;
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
        let (procedure, extra) = match class {
            Some(class) => {
                let procedure = self.class(class)?.1.procedure;
                let extra = self
                    .classes
                    .get(class.0 as usize - 1)
                    .and_then(Option::as_ref)
                    .map_or(Ok(ExtraBytes::DEFAULT_WINDOW), |class| {
                        ExtraBytes::new(class.window_extra_bytes)
                    })?;
                (procedure, extra)
            }
            None => (
                Self::def_window_proc as WindowProc,
                ExtraBytes::DEFAULT_WINDOW,
            ),
        };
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
            session_window: None,
            class,
            procedure,
            parent,
            owner: None,
            popup: false,
            tiled: false,
            icon_rect: None,
            rect,
            frame_style: 0,
            title,
            damage: Region::EMPTY,
            erase: false,
            paint_session: None,
            visible: false,
            enabled: true,
            preparing_destroy: false,
            destroying: false,
            extra,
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
        // Every occupied entry in the ordering has a live non-desktop window.
        let end = self.order.iter().position(Option::is_none).unwrap();
        let index = self.z_order_insertion(class.is_none());
        self.order.copy_within(index..end, index + 1);
        self.order[index] = Some(handle);
        Ok(handle)
    }

    pub fn destroy_window(&mut self, handle: WindowHandle) -> Result<(), Error> {
        let window = self.window(handle)?;
        if handle == WindowHandle::DESKTOP || window.preparing_destroy || window.destroying {
            return Err(Error::InvalidWindow);
        }
        if let Some(identity) = window.session_window {
            let session = self.window_session.ok_or(Error::Unsupported)?;
            self.window_mut(handle)?.preparing_destroy = true;
            let result = (|| {
                (session.prepare_release)(self, handle, identity)?;
                self.tiled_removal(handle)?;
                (session.release)(Some(self), identity)
            })();
            self.window_mut(handle)?.preparing_destroy = false;
            result?;
            self.window_mut(handle)?.session_window = None;
        }
        let mut layout = self.tiled_removal(handle)?;
        let previous_zoom = self
            .visible_fullscreen_window()
            .filter(|&owner| owner == handle);
        let window = self.window_mut(handle)?;
        window.destroying = true;
        if self.system_modal == Some(handle) {
            self.system_modal = None;
        }
        if let Some(layout) = &mut layout {
            layout.commit(self);
        }
        self.release_window_caret(handle);
        if self.menu_popup.is_some_and(|popup| popup.window == handle) {
            self.menu_popup = None;
        }
        self.release_unavailable_input();
        self.notify(handle, WM_DESTROY, 0);
        let order = self.order;
        for child in order.into_iter().flatten().rev() {
            if self.window(child).is_ok_and(|window| {
                !window.preparing_destroy && !window.destroying && (window.parent == handle || window.owner == Some(handle))
            }) {
                self.destroy_window(child)?;
            }
        }
        self.destroy_window_menu(handle)?;
        self.release_listbox(handle);
        self.clear_window_properties(handle);
        if let Some(paint) = self.window(handle)?.paint_session {
            self.retire_paint(handle, paint.dc, paint.serial);
        }
        if self.is_fullscreen(handle) {
            self.zoom = None;
        }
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
        if previous_zoom.is_some() {
            self.notify_zoom_change(previous_zoom);
        }
        if let Some(layout) = &layout {
            layout.notify(self);
        }
        Ok(())
    }

    pub fn is_window(&self, handle: WindowHandle) -> bool {
        self.window(handle).is_ok()
    }

    pub const fn with_window_session(mut self, session: crate::WindowSession) -> Self {
        assert!(self.window_session.is_none());
        self.window_session = Some(session);
        self
    }

    pub fn session_window(&mut self, handle: WindowHandle) -> Result<crate::SessionWindow, Error> {
        let session = self.window_session.ok_or(Error::Unsupported)?;
        let window = self.window_mut(handle)?;
        if window.destroying {
            return Err(Error::InvalidWindow);
        }
        let identity = (session.acquire)(window.session_window)?;
        window.session_window = Some(identity);
        Ok(identity)
    }

    pub fn get_parent(&self, handle: WindowHandle) -> Result<Option<WindowHandle>, Error> {
        let parent = self.window(handle)?.parent;
        Ok((parent != WindowHandle::DESKTOP).then_some(parent))
    }

    pub fn get_window_owner(
        &self,
        handle: WindowHandle,
    ) -> Result<Option<WindowHandle>, Error> {
        Ok(self.window(handle)?.owner)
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
        if let Some(icon) = self.window(handle)?.icon_rect {
            return Ok(icon);
        }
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
            let client = parent.client_bounds_at(position(parent));
            x += i64::from(client.left);
            y += i64::from(client.top);
        }
        translate_rect(rect, x, y)
    }

    pub fn get_client_rect(&self, handle: WindowHandle) -> Result<Rect, Error> {
        Ok(self.window(handle)?.client_rect())
    }

    /// Expand a client rectangle for the requested frame and one menu row.
    /// If a coordinate overflows, leave the original rectangle intact.
    pub fn adjust_window_rect(
        &self,
        rect: &mut Rect,
        style: u32,
        has_menu: bool,
    ) -> Result<(), Error> {
        let frame = FrameInsets::for_style(style);
        let menu = if has_menu {
            crate::menu_bar::BAR_HEIGHT
        } else {
            0
        };
        let mut adjusted = *rect;
        crate::rects::inflate_rect(&mut adjusted, frame.side, frame.bottom)?;
        adjusted.top = add(adjusted.top, frame.bottom - frame.top - menu)?;
        // The OEM AdjustWindowRect uses the frame and menu bits only.
        *rect = adjusted;
        Ok(())
    }

    pub(crate) fn client_screen_rect(&self, handle: WindowHandle) -> Result<Rect, Error> {
        let bounds = self.get_window_rect(handle)?;
        let window = self.window(handle)?;
        Ok(if window.icon_rect.is_none() {
            window.client_bounds_at(bounds)
        } else {
            bounds
        })
    }

    pub(super) fn set_window_frame(
        &mut self,
        handle: WindowHandle,
        style: u32,
    ) -> Result<(), Error> {
        check_frame_style(style)?;
        self.check_application_window(handle)?;
        let node = self.window_mut(handle)?;
        if node.frame_style == style {
            return Ok(());
        }
        if !node
            .class
            .is_some_and(|class| !BUILTIN_CLASSES.iter().any(|(builtin, _)| *builtin == class))
        {
            return Err(Error::Unsupported);
        }
        let previous_client = node.client_rect();
        let previous_style = core::mem::replace(&mut node.frame_style, style);
        if let Err(error) = self.validate_child_geometry(handle) {
            self.window_mut(handle)?.frame_style = previous_style;
            return Err(error);
        }
        self.window_mut(handle)?.sync_frame_scrollbars();
        if (previous_style ^ style) & WS_DLGFRAME != 0 {
            let active = self.active == Some(handle) && style & WS_DLGFRAME != 0;
            self.set_non_client_active(handle, active);
        }
        if self.get_capture() == Some(handle) && self.window(handle)?.has_hidden_scroll_press()
        {
            self.release_capture();
        }
        if style & (WS_HSCROLL | WS_VSCROLL) == 0 {
            self.window_mut(handle)?.frame_scrollbars = [None; 2];
        }
        let client = self.get_client_rect(handle)?;
        if self.menu_popup.is_some_and(|popup| popup.owner == handle) {
            self.end_menu();
        }
        self.invalidate_desktop();
        if client != previous_client {
            self.notify_point(handle, WM_SIZE, Point::new(client.right, client.bottom));
        }
        Ok(())
    }

    pub fn client_to_screen(
        &self,
        handle: WindowHandle,
        point: Point,
    ) -> Result<Point, Error> {
        let offset = origin(self.client_screen_rect(handle)?);
        Ok(Point::new(add(point.x, offset.x)?, add(point.y, offset.y)?))
    }

    pub fn screen_to_client(
        &self,
        handle: WindowHandle,
        point: Point,
    ) -> Result<Point, Error> {
        let offset = origin(self.client_screen_rect(handle)?);
        let sub =
            |value: i32, offset: i32| value.checked_sub(offset).ok_or(Error::InvalidParameter);
        Ok(Point::new(sub(point.x, offset.x)?, sub(point.y, offset.y)?))
    }

    pub fn move_window(&mut self, handle: WindowHandle, rect: Rect) -> Result<(), Error> {
        self.check_application_window(handle)?;
        if self.window(handle)?.tiled {
            return Err(Error::Unsupported);
        }
        check_rect(rect)?;
        self.validate_window_move(handle, rect)?;
        if let Some(zoom) = self.zoom.as_mut().filter(|zoom| zoom.window == handle) {
            zoom.normal = rect;
            return Ok(());
        }
        let window = self.window_mut(handle)?;
        let previous_client = window.client_rect();
        let previous = core::mem::replace(&mut window.rect, rect);
        let client = window.client_rect();
        if previous != rect && window.icon_rect.is_none() {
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

    pub(crate) fn validate_window_move(
        &self,
        handle: WindowHandle,
        rect: Rect,
    ) -> Result<(), Error> {
        for window in self.windows.iter().flatten() {
            if window.handle == handle || self.is_child(handle, window.handle) {
                self.window_rect_with_move(window.handle, Some((handle, rect)))?;
            }
        }
        Ok(())
    }

    pub fn show_window(&mut self, handle: WindowHandle, show: bool) -> Result<bool, Error> {
        self.check_application_window(handle)?;
        let node = self.window(handle)?;
        let previous_zoom = self.visible_fullscreen_window();
        let mut layout = if node.tiled && node.icon_rect.is_none() && show != node.visible {
            if show {
                Some(self.tiled_insertion(handle, crate::TileColumn::Rightmost)?)
            } else {
                self.tiled_removal(handle)?
            }
        } else {
            None
        };
        if let Some(layout) = &mut layout {
            layout.commit(self);
        }
        let previous = self.set_window_visibility(handle, show, previous_zoom)?;
        if let Some(layout) = &layout {
            layout.notify(self);
        }
        Ok(previous)
    }

    pub(crate) fn set_window_visibility(
        &mut self,
        handle: WindowHandle,
        show: bool,
        previous_zoom: Option<WindowHandle>,
    ) -> Result<bool, Error> {
        let previous = core::mem::replace(&mut self.window_mut(handle)?.visible, show);
        if show != previous {
            self.invalidate_desktop();
        }
        let zoom_changed = previous_zoom != self.visible_fullscreen_window();
        if show != previous || zoom_changed {
            self.release_unavailable_input();
        }
        if zoom_changed {
            self.notify_zoom_change(previous_zoom);
        }
        if show != previous && self.window(handle).is_ok_and(|node| node.visible == show) {
            self.notify(handle, WM_SHOWWINDOW, u32::from(show));
        }
        Ok(previous)
    }

    pub fn enable_window(
        &mut self,
        handle: WindowHandle,
        enable: bool,
    ) -> Result<bool, Error> {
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
        let fullscreen = self.visible_fullscreen_window();
        self.ancestry_all(handle, |window| {
            window.visible
                && !window.destroying
                && (window.handle == handle || window.icon_rect.is_none())
                && !self.has_iconic_owner(window.owner)
                && (window.parent != WindowHandle::DESKTOP
                    || window.class.is_none()
                    || window.popup
                    || fullscreen.is_none_or(|fullscreen| window.handle == fullscreen))
        })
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
        let end = self.order.iter().position(Option::is_none).unwrap();
        self.order.copy_within(index + 1..end, index);
        self.order[end - 1] = None;
        let index =
            self.z_order_insertion(self.is_iconic(handle) || self.is_fullscreen(handle));
        self.order.copy_within(index..end - 1, index + 1);
        self.order[index] = Some(handle);
        self.invalidate_desktop();
        Ok(())
    }

    fn z_order_insertion(&self, above_icons: bool) -> usize {
        self.order
            .iter()
            .position(|entry| match entry {
                None => true,
                Some(window) => {
                    self.menu_popup.is_some_and(|popup| popup.window == *window)
                        || !above_icons && self.is_iconic(*window)
                }
            })
            .unwrap()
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

    fn application_windows(&self) -> impl Iterator<Item = &Window> + '_ {
        self.children(WindowHandle::DESKTOP)
            .rev()
            .filter_map(|handle| {
                self.window(handle)
                    .ok()
                    .filter(|window| window.class.is_some() && !window.destroying)
            })
    }

    /// Enumerate application top-level windows by style group, front to back
    /// within each group. The callback may change the window tree.
    pub fn enum_windows(
        &mut self,
        parameter: i32,
        visit: impl FnMut(&mut Self, WindowHandle, i32) -> bool,
    ) -> bool {
        let mut snapshot = [None; MAX_WINDOWS];
        let mut next = snapshot.iter_mut();
        for group in [
            TopLevelGroup::Tiled,
            TopLevelGroup::Iconic,
            TopLevelGroup::Popup,
            TopLevelGroup::HiddenPopup,
        ] {
            for window in self.application_windows().filter(|window| {
                window.top_level_group(self.is_window_visible(window.handle)) == group
            }) {
                *next.next().unwrap() = Some(window.handle);
            }
        }
        self.enumerate_window_snapshot(snapshot, parameter, visit)
    }

    /// Enumerate child windows and their descendants in depth-first order.
    pub fn enum_child_windows(
        &mut self,
        parent: WindowHandle,
        parameter: i32,
        visit: impl FnMut(&mut Self, WindowHandle, i32) -> bool,
    ) -> Result<bool, Error> {
        self.window(parent)?;
        let mut snapshot = [None; MAX_WINDOWS];
        self.snapshot_children(parent, &mut snapshot.iter_mut());
        Ok(self.enumerate_window_snapshot(snapshot, parameter, visit))
    }

    fn snapshot_children<'a>(
        &self,
        parent: WindowHandle,
        next: &mut impl Iterator<Item = &'a mut Option<WindowHandle>>,
    ) {
        for child in self.children(parent).rev() {
            if self.window(child).is_ok_and(|window| {
                !window.popup && window.class.is_some() && !window.destroying
            }) {
                *next.next().unwrap() = Some(child);
                self.snapshot_children(child, next);
            }
        }
    }

    fn enumerate_window_snapshot(
        &mut self,
        snapshot: [Option<WindowHandle>; MAX_WINDOWS],
        parameter: i32,
        mut visit: impl FnMut(&mut Self, WindowHandle, i32) -> bool,
    ) -> bool {
        for handle in snapshot.into_iter().flatten() {
            if self.window(handle).is_ok_and(|window| !window.destroying)
                && !visit(self, handle, parameter)
            {
                return false;
            }
        }
        true
    }

    pub fn find_window(
        &self,
        class_name: Option<&[u8]>,
        title: Option<&[u8]>,
    ) -> Option<WindowHandle> {
        let class = match class_name {
            Some(name) => Some(self.find_class(name)?),
            None => None,
        };
        self.application_windows()
            .find(|window| {
                class.is_none_or(|class| window.class == Some(class))
                    && title
                        .is_none_or(|title| caption_matches(window.title.as_bytes(), title))
            })
            .map(|window| window.handle)
    }

    pub fn any_popup(&self) -> bool {
        self.application_windows()
            .any(|window| window.popup && self.is_window_visible(window.handle))
    }

    /// Search only direct children, using a point in parent client coordinates.
    pub fn child_window_from_point(
        &self,
        parent: WindowHandle,
        point: Point,
    ) -> Result<Option<WindowHandle>, Error> {
        if !self.get_client_rect(parent)?.contains(point) {
            return Ok(None);
        }
        if self.is_iconic(parent) {
            return Ok(Some(parent));
        }
        let child = self.children(parent).rev().find(|&child| {
            self.window(child).is_ok_and(|node| {
                node.class.is_some()
                    && node.visible
                    && node.enabled
                    && !node.destroying
                    && node.rect.contains(point)
            })
        });
        Ok(Some(child.unwrap_or(parent)))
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
                    .is_ok_and(|window| !window.is_input_transparent())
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

    pub(crate) fn mouse_hit_at(
        &mut self,
        point: Point,
        time: u32,
    ) -> Option<(WindowHandle, i32)> {
        let order = self.order;
        self.mouse_hit_window(WindowHandle::DESKTOP, point, time, &order)
    }

    fn mouse_hit_window(
        &mut self,
        handle: WindowHandle,
        point: Point,
        time: u32,
        order: &[Option<WindowHandle>; MAX_WINDOWS],
    ) -> Option<(WindowHandle, i32)> {
        let node = self.window(handle).ok()?;
        if node.destroying
            || !self.is_window_visible(handle)
            || !self.get_window_rect(handle).ok()?.contains(point)
        {
            return None;
        }
        if !self.is_window_enabled(handle) {
            return Some((handle, crate::HTERROR));
        }
        let framed = node.frame_style != 0;
        if !self.is_iconic(handle) && self.client_screen_rect(handle).ok()?.contains(point) {
            for child in order.iter().rev().copied().flatten() {
                if self.window(child).is_ok_and(|node| node.parent == handle) {
                    if let Some(hit) = self.mouse_hit_window(child, point, time, order) {
                        return Some(hit);
                    }
                }
            }
        }
        if !self.system_modal_allows(handle) {
            return Some((handle, crate::HTERROR));
        }
        let mut hit = Message::window(handle, crate::WM_NCHITTEST, 0, 0);
        hit.screen_point = point;
        hit.time = time;
        let result = self.dispatch_message(hit).ok()?;
        if result == crate::HTTRANSPARENT || !self.is_window_visible(handle) {
            return None;
        }
        // Native procedures on pre-existing unframed windows may leave new
        // messages unhandled by returning zero.
        let result = if result == crate::HTNOWHERE && !framed {
            self.default_mouse_hit(handle, point)
        } else {
            result
        };
        Some((handle, result))
    }

    fn default_mouse_hit(&self, handle: WindowHandle, point: Point) -> i32 {
        let Ok(node) = self.window(handle) else {
            return crate::HTNOWHERE;
        };
        let Ok(bounds) = self.get_window_rect(handle) else {
            return crate::HTNOWHERE;
        };
        if !bounds.contains(point) {
            return crate::HTNOWHERE;
        }
        if self
            .client_screen_rect(handle)
            .is_ok_and(|rect| rect.contains(point))
        {
            return crate::HTCLIENT;
        }
        if self
            .system_menu_cell(handle)
            .ok()
            .flatten()
            .is_some_and(|cell| cell.contains(point))
        {
            return crate::HTSYSMENU;
        }
        if self
            .menu_bar_bounds(handle)
            .is_ok_and(|rect| rect.contains(point))
        {
            return crate::HTMENU;
        }
        if node.frame_style & (WS_HSCROLL | WS_VSCROLL) != 0 {
            let scrollbars = node.scroll_frame(bounds);
            if scrollbars.bars[0].contains(point) {
                return crate::HTHSCROLL;
            }
            if scrollbars.bars[1].contains(point) {
                return crate::HTVSCROLL;
            }
            if node.frame_style & WS_SIZEBOX != 0 && scrollbars.corner.contains(point) {
                return crate::HTGROWBOX;
            }
        }
        if node
            .caption_size_box(bounds)
            .is_some_and(|cell| cell.contains(point))
        {
            return crate::HTGROWBOX;
        }
        if node.frame_style & WS_CAPTION == WS_CAPTION
            && point.y < node.frame_content_bounds(bounds).top
        {
            return crate::HTCAPTION;
        }
        crate::HTNOWHERE
    }

    pub fn get_window_text(&self, handle: WindowHandle) -> Result<&[u8], Error> {
        if let Some(read) = self.text_handlers(handle)?.read {
            let text = read(self, handle)?;
            if text.contains(&0) {
                return Err(Error::InvalidParameter);
            }
            return Ok(text);
        }
        self.default_window_text(handle)
    }

    /// Read the default title or EDIT text, including from inside a text handler.
    pub fn default_window_text(&self, handle: WindowHandle) -> Result<&[u8], Error> {
        let window = self.window(handle)?;
        Ok(window
            .edit
            .as_ref()
            .map_or_else(|| window.title.as_bytes(), |edit| edit.text.as_bytes()))
    }

    pub fn set_window_text(
        &mut self,
        handle: WindowHandle,
        title: &[u8],
    ) -> Result<(), Error> {
        if let Some(write) = self.text_handlers(handle)?.write {
            if title.contains(&0) {
                return Err(Error::InvalidParameter);
            }
            return write(self, handle, title);
        }
        self.set_default_window_text(handle, title)
    }

    /// Store text using the default behavior without calling a custom handler.
    pub fn set_default_window_text(
        &mut self,
        handle: WindowHandle,
        title: &[u8],
    ) -> Result<(), Error> {
        if self.window(handle)?.edit.is_some() {
            return self.set_edit_text(handle, title);
        }
        self.window_mut(handle)?.title = Name::new(title)?;
        self.invalidate_caption(handle);
        self.invalidate_rect(handle, None, true)
    }

    /// Copy at most output.len() - 1 text bytes followed by a NUL if it fits.
    pub fn get_window_text_into(
        &self,
        handle: WindowHandle,
        output: &mut [u8],
    ) -> Result<u32, Error> {
        Ok(crate::resources::copy_c_string(
            self.get_window_text(handle)?,
            output,
        ))
    }

    pub fn get_window_text_length(&mut self, handle: WindowHandle) -> Result<u32, Error> {
        u32::try_from(self.send_message(handle, WM_GETTEXTLENGTH, 0, 0)?)
            .map_err(|_| Error::InvalidParameter)
    }

    pub fn get_focus(&self) -> Option<WindowHandle> {
        self.focus
    }

    pub fn set_focus(
        &mut self,
        handle: Option<WindowHandle>,
    ) -> Result<Option<WindowHandle>, Error> {
        self.check_input_target(handle)?;
        if handle.is_some_and(|window| !self.system_modal_allows(window)) {
            return Err(Error::InvalidWindow);
        }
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

    /// Invert the non-client appearance once, or reset it to actual activation.
    /// Return whether the non-client area was highlighted before the call.
    pub fn flash_window(&mut self, handle: WindowHandle, invert: bool) -> Result<bool, Error> {
        self.check_application_window(handle)?;
        let window = self.window(handle)?;
        let previous = window.can_highlight_frame() && window.non_client_active;
        if self.menu_popup.is_some_and(|popup| popup.owner == handle) {
            return Ok(previous);
        }
        let highlight = if invert {
            !previous
        } else {
            self.active == Some(handle)
        };
        self.send_message(handle, crate::WM_NCACTIVATE, u32::from(highlight), 0)?;
        Ok(previous)
    }

    fn set_non_client_active(&mut self, handle: WindowHandle, active: bool) {
        if let Ok(window) = self.window_mut(handle) {
            let active = active && window.can_highlight_frame();
            if window.non_client_active == active {
                return;
            }
            window.non_client_active = active;
            if window.icon_rect.is_some() {
                let _ = self.invalidate_rect(handle, None, false);
            } else {
                self.invalidate_caption(handle);
            }
        }
    }

    pub fn set_active_window(
        &mut self,
        handle: Option<WindowHandle>,
    ) -> Result<Option<WindowHandle>, Error> {
        self.activate_window(handle, true)
    }

    pub(crate) fn activate_window(
        &mut self,
        handle: Option<WindowHandle>,
        transfer_modality: bool,
    ) -> Result<Option<WindowHandle>, Error> {
        self.check_input_target(handle)?;
        if let Some(handle) = handle {
            if self.get_parent(handle)?.is_some() {
                return Err(Error::InvalidWindow);
            }
        }
        let previous = core::mem::replace(&mut self.active, handle);
        if previous != handle {
            for (window, highlight) in [(previous, false), (handle, true)] {
                if let Some(window) = window {
                    self.set_non_client_active(window, highlight);
                }
            }
            if let Some(previous) = previous {
                let _ = self.send_message(previous, WM_ACTIVATE, 0, raw_handle(handle) as i32);
            }
            if let Some(handle) = handle.filter(|handle| Some(*handle) == self.active) {
                if transfer_modality && self.system_modal.is_some() {
                    self.set_sys_modal_window(Some(handle))?;
                }
                if self.active == Some(handle) {
                    let _ =
                        self.send_message(handle, WM_ACTIVATE, 1, raw_handle(previous) as i32);
                }
            }
        }
        Ok(previous)
    }

    pub fn get_capture(&self) -> Option<WindowHandle> {
        self.capture
    }

    pub fn set_capture(
        &mut self,
        handle: WindowHandle,
    ) -> Result<Option<WindowHandle>, Error> {
        self.set_window_move_capture(handle, false)
    }

    pub(crate) fn set_window_move_capture(
        &mut self,
        handle: WindowHandle,
        allow_iconic: bool,
    ) -> Result<Option<WindowHandle>, Error> {
        self.check_input_target_kind(Some(handle), allow_iconic)?;
        if !self.system_modal_allows(handle) {
            return Err(Error::InvalidWindow);
        }
        let previous = self.capture.replace(handle);
        if let Some(previous) = previous.filter(|previous| *previous != handle) {
            self.cancel_window_move(previous);
            self.button_capture_lost(previous);
            self.listbox_capture_lost(previous);
            self.scrollbar_capture_lost(previous);
        }
        self.cancel_unavailable_menu();
        if self.capture != Some(handle) {
            return Err(Error::InvalidWindow);
        }
        Ok(previous)
    }

    pub fn release_capture(&mut self) -> Option<WindowHandle> {
        let previous = self.capture.take();
        if let Some(previous) = previous {
            self.cancel_window_move(previous);
            self.button_capture_lost(previous);
            self.listbox_capture_lost(previous);
            self.scrollbar_capture_lost(previous);
        }
        self.cancel_unavailable_menu();
        previous
    }

    fn check_input_target(&self, handle: Option<WindowHandle>) -> Result<(), Error> {
        self.check_input_target_kind(handle, false)
    }

    fn check_input_target_kind(
        &self,
        handle: Option<WindowHandle>,
        allow_iconic: bool,
    ) -> Result<(), Error> {
        if let Some(handle) = handle {
            self.check_application_window(handle)?;
            if self.window(handle)?.is_input_transparent()
                || (!allow_iconic && self.is_iconic(handle))
                || !self.is_window_visible(handle)
                || !self.is_window_enabled(handle)
            {
                return Err(Error::InvalidWindow);
            }
        }
        Ok(())
    }

    pub(crate) fn release_unavailable_input(&mut self) {
        self.cancel_unavailable_menu();
        if self.check_input_target(self.focus).is_err()
            || self
                .focus
                .is_some_and(|window| !self.system_modal_allows(window))
        {
            let _ = self.set_focus(None);
        }
        let dragging_icon = self
            .window_move
            .is_some_and(|tracking| tracking.iconic && self.capture == Some(tracking.window));
        if self
            .check_input_target_kind(self.capture, dragging_icon)
            .is_err()
            || self
                .capture
                .is_some_and(|window| !self.system_modal_allows(window))
        {
            self.release_capture();
        }
        if self.check_input_target(self.active).is_err() {
            let _ = self.set_active_window(None);
        }
    }

    pub(crate) fn check_application_window(&self, handle: WindowHandle) -> Result<(), Error> {
        if handle == WindowHandle::DESKTOP {
            return Err(Error::InvalidWindow);
        }
        self.window(handle).map(|_| ())
    }

    pub fn dispatch_message(&mut self, message: Message) -> Result<i32, Error> {
        let previous = self.sent_reply.take();
        let result = self.dispatch_message_inner(message);
        self.sent_reply = previous;
        result
    }

    pub(crate) fn dispatch_message_inner(&mut self, message: Message) -> Result<i32, Error> {
        if matches!(message.id, crate::WM_TIMER | crate::WM_SYSTIMER) {
            if let Some(crate::TimerProc(procedure)) = message.timer_proc {
                return Ok(procedure(self, message));
            }
        }
        let Some(handle) = message.window else {
            return Ok(0);
        };
        if self.dispatch_window_move(handle, message)? {
            return Ok(0);
        }
        if self.dispatch_frame_scrollbar(handle, message)? {
            return Ok(0);
        }
        if self.menu_popup.is_some_and(|popup| popup.window == handle)
            && self.dispatch_menu_popup(message)?
        {
            return Ok(0);
        }
        let procedure = self.get_window_procedure(handle)?;
        Ok(self.call_window_proc(procedure, message))
    }

    pub fn def_window_proc(&mut self, message: Message) -> i32 {
        if let Some(handle) = message.window {
            match message.id {
                crate::WM_NCHITTEST => {
                    return self.default_mouse_hit(handle, message.screen_point)
                }
                crate::WM_NCACTIVATE => {
                    self.set_non_client_active(handle, message.wparam != 0);
                    return 1;
                }
                crate::WM_NCLBUTTONDOWN => match message.wparam as i32 {
                    hit @ (crate::HTCAPTION | crate::HTGROWBOX) => {
                        let mut command = message;
                        command.id = WM_SYSCOMMAND;
                        command.wparam = if hit == crate::HTGROWBOX {
                            crate::SC_SIZE
                        } else {
                            crate::SC_MOVE
                        } | hit as u32;
                        let _ = self.dispatch_message(command);
                    }
                    crate::HTSYSMENU => {
                        let _ = self.send_message(handle, WM_SYSCOMMAND, SC_MOUSEMENU, 0);
                    }
                    crate::HTMENU => {
                        let _ = self.activate_menu_bar_at(handle, message.screen_point);
                    }
                    crate::HTHSCROLL | crate::HTVSCROLL => {
                        let _ = self.press_frame_scrollbar(handle, message);
                    }
                    _ => {}
                },
                crate::WM_NCLBUTTONDBLCLK
                    if matches!(
                        message.wparam as i32,
                        crate::HTHSCROLL | crate::HTVSCROLL
                    ) =>
                {
                    let _ = self.press_frame_scrollbar(handle, message);
                }
                WM_GETTEXTLENGTH => {
                    return self
                        .get_window_text(handle)
                        .ok()
                        .and_then(|text| i32::try_from(text.len()).ok())
                        .unwrap_or(0);
                }
                crate::WM_ERASEBKGND => self.request_default_erase(handle, message.wparam),
                WM_CLOSE => {
                    let _ = self.destroy_window(handle);
                }
                WM_PAINT => {
                    let _ = self.validate_rect(handle, None);
                    if let Ok(window) = self.window_mut(handle) {
                        window.non_client_dirty = false;
                    }
                }
                crate::WM_LBUTTONDBLCLK if self.is_iconic(handle) => {
                    let _ = self.open_icon(handle);
                }
                WM_LBUTTONDOWN if self.is_iconic(handle) => {
                    let mut command = message;
                    command.id = WM_SYSCOMMAND;
                    command.wparam = crate::SC_MOVE | crate::HTCLIENT as u32;
                    let _ = self.dispatch_message(command);
                }
                WM_LBUTTONDOWN => {
                    if self.system_menu_at(handle, message.screen_point) {
                        let _ = self.send_message(handle, WM_SYSCOMMAND, SC_MOUSEMENU, 0);
                    } else if self.window_from_point(message.screen_point) == Some(handle) {
                        let _ = self.activate_menu_bar_at(handle, message.screen_point);
                    }
                }
                WM_SYSCOMMAND => match message.wparam & !0xf {
                    crate::SC_MOVE | crate::SC_SIZE => {
                        let _ = self.begin_window_move(
                            handle,
                            message.screen_point,
                            message.wparam,
                        );
                    }
                    SC_CLOSE => {
                        let _ = self.close_window(handle);
                    }
                    SC_ICON => {
                        let _ = if self.is_iconic(handle) {
                            self.open_icon(handle)
                        } else {
                            self.close_window(handle)
                        };
                    }
                    SC_ZOOM => {
                        let _ = self.toggle_fullscreen(handle);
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

    pub(crate) fn notify_point(&mut self, handle: WindowHandle, id: u32, point: Point) {
        self.notify_point_with_parameter(handle, id, 0, point);
    }

    pub(crate) fn notify_point_with_parameter(
        &mut self,
        handle: WindowHandle,
        id: u32,
        parameter: u32,
        point: Point,
    ) {
        let mut message = Message::window(handle, id, parameter, 0);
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
    fn can_highlight_frame(&self) -> bool {
        self.frame_style & WS_DLGFRAME != 0 || self.icon_rect.is_some()
    }

    pub(crate) fn has_non_client(&self) -> bool {
        self.icon_rect.is_none()
            && (self.frame_style != 0 || self.menu.is_some() || self.system_menu_enabled)
    }

    pub(crate) fn frame_content_bounds(&self, rect: Rect) -> Rect {
        FrameInsets::for_style(self.frame_style).content(rect)
    }

    pub(crate) fn caption_size_box(&self, bounds: Rect) -> Option<Rect> {
        if self.frame_style & WS_SIZEBOX == 0 || self.icon_rect.is_some() {
            return None;
        }
        let inner = self.frame_content_bounds(bounds);
        let border = crate::rects::FRAME_STROKE;
        let top = bounds.top + border.min(inner.top - bounds.top);
        let bottom = inner.top - border.min(inner.top - top);
        let width = (bottom - top).min(inner.right - inner.left);
        (width > 0).then(|| Rect::new(inner.right - width, top, inner.right, bottom))
    }

    pub(crate) fn frame_body(&self, rect: Rect) -> Rect {
        let mut bounds = self.frame_content_bounds(rect);
        bounds.top += self.menu_bar_height_at(bounds);
        bounds
    }

    fn client_bounds_at(&self, rect: Rect) -> Rect {
        self.reserve_scrollbars(self.frame_body(rect))
    }

    fn top_level_group(&self, visible: bool) -> TopLevelGroup {
        if self.icon_rect.is_some() {
            TopLevelGroup::Iconic
        } else if !self.popup {
            TopLevelGroup::Tiled
        } else if visible {
            TopLevelGroup::Popup
        } else {
            TopLevelGroup::HiddenPopup
        }
    }

    pub(crate) fn is_input_transparent(&self) -> bool {
        self.static_kind.is_some()
            || self
                .button
                .is_some_and(|button| button.kind == ButtonKind::GroupBox)
    }

    pub(crate) fn client_rect(&self) -> Rect {
        if let Some(icon) = self.icon_rect {
            return Rect::new(0, 0, icon.right - icon.left, icon.bottom - icon.top);
        }
        let bounds = self.client_bounds_at(self.rect);
        Rect::new(0, 0, bounds.right - bounds.left, bounds.bottom - bounds.top)
    }
}

fn caption_matches(left: &[u8], right: &[u8]) -> bool {
    let lower = |byte| match byte {
        b'A'..=b'Z' | 0xc0..=0xde => byte + 0x20,
        _ => byte,
    };
    left.len() == right.len()
        && left
            .iter()
            .zip(right)
            .all(|(&left, &right)| lower(left) == lower(right))
}

fn add(a: i32, b: i32) -> Result<i32, Error> {
    a.checked_add(b).ok_or(Error::InvalidParameter)
}

fn check_frame_style(style: u32) -> Result<(), Error> {
    if style & !FRAME_STYLES != 0 {
        return Err(Error::InvalidParameter);
    }
    Ok(())
}

pub(crate) fn check_rect(rect: Rect) -> Result<(), Error> {
    if rect.is_empty()
        || rect.right.checked_sub(rect.left).is_none()
        || rect.bottom.checked_sub(rect.top).is_none()
    {
        return Err(Error::InvalidParameter);
    }
    Ok(())
}

pub(crate) fn translate_rect(rect: Rect, x: i64, y: i64) -> Result<Rect, Error> {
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

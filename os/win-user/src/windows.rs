use crate::resources::{ResourceId, Resources};
use dcpu32_gdi::{BrushHandle, DcHandle, Gdi, Object, Region};

use crate::{
    ButtonKind, ButtonSpec, ClassDcStyle, ClassHandle, CursorHandle, EditSpec, Error,
    IconHandle, MenuHandle, Message, Name, Point, Rect, SessionTopLevelWindow, StaticKind, StaticSpec,
    StyleParent, TextAlignment, TopLevelGroup, User,
    Window, WindowHandle, WindowProc, MAX_WINDOWS, SC_CLOSE, SC_ICON, SC_MOUSEMENU, SC_ZOOM,
    SW_PARENTCLOSING, SW_PARENTOPENING,
    WM_ACTIVATE, WM_CLOSE, WM_CREATE, WM_DESTROY, WM_ENABLE, WM_GETTEXTLENGTH, WM_KILLFOCUS,
    WM_LBUTTONDOWN, WM_MOVE, WM_NCCREATE, WM_NCDESTROY, WM_PAINT, WM_SETFOCUS, WM_SHOWWINDOW,
    WM_SETVISIBLE, WM_SIZE, WM_SYSCOMMAND,
};

mod caption;
mod metadata;

pub use caption::CaptionHandle;
pub(crate) use caption::Captions;
pub(crate) use metadata::{ExtraBytes, WS_VISIBLE};
pub use metadata::{
    CS_CLASSDC, CS_DBLCLKS, CS_HREDRAW, CS_KEYCVTWINDOW, CS_OWNDC, CS_VREDRAW,
    ClassLong, GCL_MENUNAME, GCL_WNDPROC, GCW_CBCLSEXTRA, GCW_CBWNDEXTRA, GCW_HBRBACKGROUND, GCW_HCURSOR, GCW_HICON, GCW_HINSTANCE, GCW_STYLE,
    GWL_STYLE, GWL_WNDPROC, GWW_HINSTANCE, GWW_HWNDPARENT, GWW_HWNDTEXT, GWW_ID, MAX_EXTRA_BYTES,
    WindowLong, WS_CHILD, WS_CLIPCHILDREN, WS_CLIPSIBLINGS, WS_DISABLED, WS_GROUP, WS_ICONIC, WS_POPUP, WS_SYSMENU, WS_TABSTOP,
};

pub const WS_BORDER: u32 = 0x0080_0000;
pub const WS_DLGFRAME: u32 = 0x0040_0000;
pub const WS_CAPTION: u32 = WS_BORDER | WS_DLGFRAME;
pub const WS_SIZEBOX: u32 = 0x0004_0000;
pub const WS_HSCROLL: u32 = 0x0010_0000;
pub const WS_VSCROLL: u32 = 0x0020_0000;
const FRAME_STYLES: u32 = WS_CAPTION | WS_SIZEBOX | WS_HSCROLL | WS_VSCROLL;
pub(crate) const WINDOW_CLIP_STYLES: u32 = WS_CLIPCHILDREN | WS_CLIPSIBLINGS;
const CLASS_WINDOW_STYLES: u32 = 0xffff;
pub(crate) const CREATION_STYLES: u32 =
    FRAME_STYLES | WINDOW_CLIP_STYLES | CLASS_WINDOW_STYLES | WS_DISABLED | WS_GROUP | WS_SYSMENU | WS_TABSTOP;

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
pub(crate) enum ClassBackground {
    Brush(u32),
    SystemColor(i32),
}

impl ClassBackground {
    fn from_raw(value: u32) -> Option<Self> {
        match value {
            0 => None,
            value if value <= crate::system_colors::COLOR_COUNT as u32 => {
                Some(Self::SystemColor(value as i32 - 1))
            }
            raw => Some(Self::Brush(raw)),
        }
    }

    fn raw(self) -> u32 {
        match self {
            Self::Brush(raw) => raw,
            Self::SystemColor(index) => index as u32 + 1,
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct RegisteredClass {
    definition: (Name<{ crate::MAX_CLASS_NAME_BYTES }>, Class),
    words: ClassWords,
    menu: Option<ClassMenu>,
    menu_loader: Option<ClassMenuLoader>,
    text: WindowTextHandlers,
}

#[derive(Clone, Copy)]
pub(crate) struct ClassWords {
    instance: u32,
    background: Option<ClassBackground>,
    icon: Option<IconHandle>,
    cursor: Option<CursorHandle>,
    style_flags: u32,
    pub(crate) has_class_dc: bool,
    extra: ExtraBytes,
    window_extra_bytes: u32,
}

#[derive(Clone, Copy)]
struct ClassMenu {
    prototype: Option<MenuHandle>,
    selector: ClassMenuSelector,
}

pub(crate) const BUILTIN_CLASS_COUNT: usize = (u32::MAX - ClassHandle::ICON_NAME.0 + 1) as usize;

#[derive(Clone, Copy)]
pub(crate) struct BuiltinClass {
    procedure: Option<WindowProc>,
    menu: Option<ClassMenu>,
    words: ClassWords,
}

impl BuiltinClass {
    pub(crate) const DEFAULTS: [Self; BUILTIN_CLASS_COUNT] = {
        let mut classes = [Self {
            procedure: None, menu: None,
            words: ClassWords {
                instance: 0, background: None, icon: None, cursor: None, style_flags: 0,
                has_class_dc: false, extra: ExtraBytes::EMPTY, window_extra_bytes: 0,
            },
        }; BUILTIN_CLASS_COUNT];
        let mut index = 0;
        while index < classes.len() {
            classes[index].words.style_flags = metadata::builtin_class_style(ClassHandle(u32::MAX - index as u32));
            if index < BUILTIN_CLASSES.len() {
                classes[index].words.window_extra_bytes = ExtraBytes::DEFAULT_WINDOW.len();
            }
            index += 1;
        }
        classes
    };

    fn index(class: ClassHandle) -> Option<usize> {
        let index = (u32::MAX - class.0) as usize;
        (index < BUILTIN_CLASS_COUNT).then_some(index)
    }
}

impl ClassMenu {
    fn deferred(id: ResourceId<'_>) -> Result<Option<Self>, Error> {
        if id == ResourceId::Number(0) {
            return Ok(None);
        }
        Ok(Some(Self { prototype: None, selector: ClassMenuSelector::new(id)? }))
    }
}

/// Load a fresh, unattached menu from the current class instance. A missing resource yields None.
pub type ClassMenuLoader = fn(&mut User, u32, ResourceId<'_>) -> Result<Option<MenuHandle>, Error>;

#[derive(Clone, Copy)]
enum ClassMenuSelector {
    Number(u32),
    Name(Name<255>),
}

impl ClassMenuSelector {
    fn new(id: ResourceId<'_>) -> Result<Self, Error> {
        Ok(match id {
            ResourceId::Number(number) => Self::Number(number),
            ResourceId::Name(name) => Self::Name(Name::new(name)?),
        })
    }

    fn id(&self) -> ResourceId<'_> {
        match self {
            Self::Number(number) => ResourceId::Number(*number),
            Self::Name(name) => ResourceId::Name(name.as_bytes()),
        }
    }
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

/// Original creation inputs for the window procedure.
pub struct WindowCreation<'a> {
    pub spec: WindowSpec<'a>,
    pub instance: u32,
    pub owner: Option<WindowHandle>,
    pub popup: bool,
    pub frame_style: u32,
    /// Native style bits requested for creation, including requested visibility.
    pub style: u32,
    pub control_id: Option<u32>,
    /// Menu selected at creation, including the inherited class menu.
    pub menu: Option<MenuHandle>,
    /// Opaque bytes from the NE control record, available during creation callbacks.
    pub creation_data: &'a [u8],
    pub parameter: u32,
}

#[derive(Clone, Copy)]
pub(crate) struct CreationRequest {
    window: WindowHandle,
    class: ClassHandle,
    instance: u32,
    parent: Option<WindowHandle>,
    owner: Option<WindowHandle>,
    rect: Rect,
    title: Name<{ crate::MAX_EDIT_BYTES }>,
    visible: bool,
    popup: bool,
    frame_style: u32,
    style: u32,
    control_id: Option<u32>,
    menu: Option<MenuHandle>,
    data: [u8; u8::MAX as usize],
    data_len: u8,
    parameter: u32,
}

#[derive(Clone, Copy)]
struct WindowPlacement {
    window: WindowHandle,
    rect: Rect,
    client: Option<Rect>,
}

#[derive(Clone, Copy)]
struct WindowGeometry {
    rect: Rect,
    pending_menu: Option<crate::menu_bar::PendingMenuLayout>,
    client: Option<Rect>,
}

enum CreationAttachment<'a> {
    Control(u32, &'a [u8]),
    Menu(MenuHandle),
}

enum ParentDestination {
    Local(Option<WindowHandle>),
    Foreign(crate::SessionParent, crate::SessionDialogOwner),
}

const BUILTIN_CLASSES: [(ClassHandle, &(Name<{ crate::MAX_CLASS_NAME_BYTES }>, Class)); 6] = [
    (ClassHandle::EDIT, &crate::edit::EDIT_CLASS),
    (ClassHandle::BUTTON, &crate::button::BUTTON_CLASS),
    (ClassHandle::STATIC, &crate::static_control::STATIC_CLASS),
    (ClassHandle::DIALOG, &crate::dialog::DIALOG_CLASS),
    (ClassHandle::LISTBOX, &crate::listbox::LISTBOX_CLASS),
    (ClassHandle::SCROLLBAR, &crate::scrollbar::SCROLLBAR_CLASS),
];

const SYSTEM_CLASSES: [(ClassHandle, &[u8]); 3] = [
    (ClassHandle::MENU, b"#32768"),
    (ClassHandle::DESKTOP, b"#32769"),
    (ClassHandle::ICON_NAME, b"#32772"),
];

pub(crate) type TopLevelSnapshot = [Option<(WindowHandle, TopLevelGroup)>; MAX_WINDOWS];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ClassSelector<'a> {
    Name(&'a [u8]),
    IntegerAtom(u32),
}

impl<'a> ClassSelector<'a> {
    /// Resolve a FindWindow class filter. KERNEL.FindAtom returns zero for
    /// invalid decimal names, which USER treats as an omitted class.
    pub fn lookup_name<'output>(
        self,
        integer: &'output mut [u8; crate::INTEGER_ATOM_NAME_BYTES],
    ) -> Result<Option<&'output [u8]>, Error>
    where
        'a: 'output,
    {
        match self {
            Self::IntegerAtom(0) => Ok(None),
            Self::IntegerAtom(_) => self.name(integer).map(Some),
            Self::Name(_) => Ok(self.name(integer).ok()),
        }
    }

    /// Resolve both OEM integer forms to a canonical decimal class name.
    pub fn name<'output>(
        self,
        integer: &'output mut [u8; crate::INTEGER_ATOM_NAME_BYTES],
    ) -> Result<&'output [u8], Error>
    where
        'a: 'output,
    {
        let atom = match self {
            Self::Name(name) if name.eq_ignore_ascii_case(b"Dialog") => return Ok(crate::dialog::DIALOG_CLASS_NAME),
            Self::Name(name) => {
                let Some(atom) = crate::oem_text::parse_oem_integer_atom(name) else {
                    return Ok(name);
                };
                atom
            }
            Self::IntegerAtom(atom) => atom,
        };
        crate::oem_text::integer_atom_name(atom, integer)
    }
}

/// Initial fields shared by all windows registered under this class.
#[derive(Clone, Copy, Debug)]
pub struct ClassRegistration<'a> {
    pub menu: Option<(&'a Resources<'a>, ResourceId<'a>)>,
    /// OEM hbrBackground: zero, a system color index plus one, or a GDI brush handle.
    pub background: u32,
    pub icon: Option<IconHandle>,
    pub cursor: Option<CursorHandle>,
    pub instance: u32,
    pub style: u32,
    pub class_bytes: u32,
    pub window_bytes: u32,
}

impl Default for ClassRegistration<'_> {
    fn default() -> Self {
        Self {
            menu: None,
            background: 0,
            icon: None,
            cursor: None,
            instance: 0,
            style: 0,
            class_bytes: 0,
            window_bytes: ExtraBytes::DEFAULT_WINDOW.len(),
        }
    }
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

    pub fn register_class_by_selector(
        &mut self,
        selector: ClassSelector<'_>,
        class: Class,
    ) -> Result<ClassHandle, Error> {
        self.register_class_fields(selector, class, ClassRegistration::default())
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
        let fields = ClassRegistration {
            class_bytes,
            window_bytes,
            style: metadata::dc_style_bits(dc_style),
            ..ClassRegistration::default()
        };
        self.register_class_fields(ClassSelector::Name(name), class, fields)
    }

    pub fn register_class_fields(
        &mut self,
        selector: ClassSelector<'_>,
        class: Class,
        fields: ClassRegistration<'_>,
    ) -> Result<ClassHandle, Error> {
        self.register_class_impl(selector, class, fields, None)
    }

    /// Keep a private copy of the selector and load the resource when an eligible window is created.
    pub fn register_class_with_module_menu(
        &mut self,
        selector: ClassSelector<'_>,
        class: Class,
        fields: ClassRegistration<'_>,
        id: ResourceId<'_>,
        loader: ClassMenuLoader,
    ) -> Result<ClassHandle, Error> {
        if fields.menu.is_some() {
            return Err(Error::InvalidParameter);
        }
        self.register_class_impl(selector, class, fields, Some((loader, id)))
    }

    fn register_class_impl(
        &mut self,
        selector: ClassSelector<'_>,
        class: Class,
        fields: ClassRegistration<'_>,
        module_menu: Option<(ClassMenuLoader, ResourceId<'_>)>,
    ) -> Result<ClassHandle, Error> {
        let mut integer = [0; crate::INTEGER_ATOM_NAME_BYTES];
        let name = selector.name(&mut integer)?;
        if name.is_empty() {
            return Err(Error::InvalidParameter);
        }
        if let Some(icon) = fields.icon {
            self.icon(icon)?;
        }
        if let Some(cursor) = fields.cursor {
            self.cursor_shape(cursor)?;
        }
        let extra = ExtraBytes::new(fields.class_bytes)?;
        let window_extra_bytes = ExtraBytes::new(fields.window_bytes)?.len();
        if self.class_by_name(name).is_some() {
            return Err(Error::NameInUse);
        }
        let name = Name::new(name)?;
        let index = self
            .classes
            .iter()
            .position(Option::is_none)
            .ok_or(Error::Capacity)?;
        let menu = match module_menu {
            Some((_, id)) => ClassMenu::deferred(id)?,
            None => self.load_class_menu(fields.menu)?,
        };
        if let Err(error) = self.publish_session_classes(Some(name.as_bytes())) {
            self.release_class_menu(menu)?;
            return Err(error);
        }
        self.classes[index] = Some(RegisteredClass {
            definition: (name, class),
            words: ClassWords {
                instance: fields.instance,
                background: ClassBackground::from_raw(fields.background),
                icon: fields.icon,
                cursor: fields.cursor,
                style_flags: fields.style,
                has_class_dc: false,
                extra,
                window_extra_bytes,
            },
            menu_loader: module_menu.map(|(loader, _)| loader),
            menu,
            text: WindowTextHandlers::default(),
        });
        Ok(ClassHandle(index as u32 + 1))
    }

    fn publish_session_classes(&mut self, extra: Option<&[u8]>) -> Result<(), Error> {
        let Some(session) = self.window_session else { return Ok(()) };
        let mut names = [&[][..]; crate::MAX_CLASSES];
        let mut count = 0;
        for name in self.classes.iter().flatten().map(|class| class.definition.0.as_bytes()).chain(extra) {
            names[count] = name;
            count += 1;
        }
        if count != 0 {
            self.published_classes_for = Some((session.publish_classes)(&names[..count])?);
        }
        Ok(())
    }

    /// Republish inherited class definitions under the child's session identity.
    pub fn sync_session_class_names(&mut self, process: u32) -> Result<(), Error> {
        if self.published_classes_for == Some(process) {
            return Ok(());
        }
        self.publish_session_classes(None)
    }

    pub(crate) fn class_dc_style(&self, class: ClassHandle) -> ClassDcStyle {
        self.class_words(class)
            .map_or(ClassDcStyle::Common, |entry| metadata::effective_dc_style(entry.style_flags))
    }

    pub(crate) fn class_words(&self, class: ClassHandle) -> Result<&ClassWords, Error> {
        if let Some(index) = BuiltinClass::index(class) {
            return Ok(&self.builtin_classes[index].words);
        }
        self.classes.get(class.0 as usize - 1).and_then(Option::as_ref)
            .map(|entry| &entry.words).ok_or(Error::InvalidClass)
    }

    fn class_words_mut(&mut self, class: ClassHandle) -> Result<&mut ClassWords, Error> {
        if let Some(index) = BuiltinClass::index(class) {
            return Ok(&mut self.builtin_classes[index].words);
        }
        Ok(&mut self.application_class_mut(class)?.words)
    }

    /// Install native typed handlers for this class's text operations.
    /// Missing handlers use the default window or EDIT storage.
    pub fn set_class_text_handlers(
        &mut self,
        class: ClassHandle,
        handlers: WindowTextHandlers,
    ) -> Result<(), Error> {
        let registered = self.classes
            .get_mut(class.0 as usize - 1)
            .and_then(Option::as_mut)
            .ok_or(Error::InvalidClass)?;
        let changed = registered.text.read.is_some() != handlers.read.is_some();
        registered.text = handlers;
        if changed {
            self.published_top_level = None;
            let _ = self.sync_session_top_level();
        }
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
        let registered = self.class_words_mut(class)?;
        if enabled {
            registered.style_flags |= CS_DBLCLKS;
        } else {
            registered.style_flags &= !CS_DBLCLKS;
        }
        Ok(())
    }

    pub(crate) fn receives_double_clicks(&self, window: WindowHandle) -> bool {
        self.is_iconic(window)
            || self.get_class_word(window, GCW_STYLE).is_ok_and(|flags| flags & CS_DBLCLKS != 0)
    }

    /// Set the brush used by DefWindowProc to erase this class's background.
    /// Keep the selected brush alive while it is installed in the class.
    pub fn set_class_background_brush(
        &mut self,
        class: ClassHandle,
        brush: Option<BrushHandle>,
        gdi: &Gdi<'_>,
    ) -> Result<Option<BrushHandle>, Error> {
        let class = self.class_words_mut(class)?;
        if let Some(brush) = brush {
            gdi.get_object(Object::Brush(brush))?;
        }
        let next = brush.map(|brush| ClassBackground::Brush(brush.raw()));
        Ok(match core::mem::replace(&mut class.background, next) {
            Some(ClassBackground::Brush(raw)) => gdi.brush_from_raw(raw).ok(),
            _ => None,
        })
    }

    pub(crate) fn class_background(&self, window: WindowHandle) -> Option<ClassBackground> {
        self.class_words(self.metadata_class(window).ok()?).ok()?.background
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
        let previous = core::mem::replace(&mut self.class_words_mut(class)?.icon, icon);
        if previous != icon {
            self.invalidate_desktop();
        }
        Ok(previous)
    }

    pub(crate) fn class_icon(
        &self,
        window: WindowHandle,
    ) -> Option<&crate::masked_image::MaskedImage> {
        let icon = self.class_words(self.metadata_class(window).ok()?).ok()?.icon?;
        self.icon(icon).ok()
    }

    /// Load a private prototype for the menus of this class's future top-level windows.
    pub fn set_class_menu_resource(
        &mut self,
        class: ClassHandle,
        resource: Option<(&crate::resources::Resources<'_>, crate::resources::ResourceId<'_>)>,
    ) -> Result<(), Error> {
        self.application_class_mut(class)?;
        let menu = self.load_class_menu(resource)?;
        self.replace_class_menu(class, menu).map(|_| ())
    }

    /// Set a selector for future windows using the loader supplied at class registration.
    pub fn set_class_menu_selector(&mut self, class: ClassHandle, id: ResourceId<'_>) -> Result<(), Error> {
        self.replace_class_menu(class, ClassMenu::deferred(id)?).map(|_| ())
    }

    /// Set GCL_MENUNAME and return the previous selector. A previous name is
    /// copied into `previous_name` without a terminator. Number zero clears the selector.
    pub fn replace_class_menu_name<'a>(
        &mut self,
        window: WindowHandle,
        id: ResourceId<'_>,
        previous_name: &'a mut [u8],
    ) -> Result<Option<ResourceId<'a>>, Error> {
        let class = self.metadata_class(window)?;
        let menu = ClassMenu::deferred(id)?;
        if let Some(ResourceId::Name(name)) = self.get_class_menu_name(window)? {
            if previous_name.len() < name.len() {
                return Err(Error::Capacity);
            }
        }
        let previous = self.replace_class_menu(class, menu)?;
        Ok(match previous.as_ref().map(ClassMenuSelector::id) {
            None => None,
            Some(ResourceId::Number(number)) => Some(ResourceId::Number(number)),
            Some(ResourceId::Name(name)) => {
                let output = &mut previous_name[..name.len()];
                output.copy_from_slice(name);
                Some(ResourceId::Name(output))
            }
        })
    }

    fn replace_class_menu(
        &mut self, class: ClassHandle, menu: Option<ClassMenu>,
    ) -> Result<Option<ClassMenuSelector>, Error> {
        let previous = *self.class_menu_slot(class)?;
        self.release_class_menu(previous)?;
        *self.class_menu_slot(class)? = menu;
        Ok(previous.map(|menu| menu.selector))
    }

    fn class_menu_slot(&mut self, class: ClassHandle) -> Result<&mut Option<ClassMenu>, Error> {
        if let Some(index) = BuiltinClass::index(class) {
            Ok(&mut self.builtin_classes[index].menu)
        } else {
            Ok(&mut self.application_class_mut(class)?.menu)
        }
    }

    fn release_class_menu(&mut self, menu: Option<ClassMenu>) -> Result<(), Error> {
        if let Some(handle) = menu.and_then(|menu| menu.prototype) {
            self.destroy_menu(handle)?;
        }
        Ok(())
    }

    fn load_class_menu(
        &mut self,
        resource: Option<(&Resources<'_>, ResourceId<'_>)>,
    ) -> Result<Option<ClassMenu>, Error> {
        let Some((resources, id)) = resource else { return Ok(None) };
        let selector = ClassMenuSelector::new(id)?;
        let prototype = self.load_menu(resources, id)?.ok_or(Error::InvalidResource)?;
        Ok(Some(ClassMenu { prototype: Some(prototype), selector }))
    }

    /// Read the resource selector stored for this window's class.
    pub fn get_class_menu_name(
        &self, window: WindowHandle,
    ) -> Result<Option<crate::resources::ResourceId<'_>>, Error> {
        let class = self.metadata_class(window)?;
        if let Some(index) = BuiltinClass::index(class) {
            return Ok(self.builtin_classes[index].menu.as_ref().map(|menu| menu.selector.id()));
        }
        Ok(self.classes.get(class.0 as usize - 1).and_then(Option::as_ref)
            .and_then(|class| class.menu.as_ref()).map(|menu| menu.selector.id()))
    }

    pub(crate) fn create_class_menu(&mut self, class: ClassHandle) -> Result<Option<MenuHandle>, Error> {
        let Some(class) = self.classes.get(class.0 as usize - 1).and_then(Option::as_ref) else {
            return Ok(None);
        };
        let Some(menu) = class.menu else { return Ok(None) };
        let instance = class.words.instance;
        if let Some(prototype) = menu.prototype {
            return self.copy_menu_tree(prototype).map(Some);
        }
        let Some(load) = class.menu_loader else { return Ok(None) };
        let menu = load(self, instance, menu.selector.id())?;
        if let Some(handle) = menu {
            self.check_menu_attachment(handle)?;
        }
        Ok(menu)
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
            &mut self.class_words_mut(class)?.cursor,
            cursor,
        ))
    }

    pub(crate) fn class_cursor(&self, window: WindowHandle) -> Option<CursorHandle> {
        self.class_words(self.metadata_class(window).ok()?).ok()?.cursor
    }

    pub fn find_class(&self, name: &[u8]) -> Option<ClassHandle> {
        let mut integer = [0; crate::INTEGER_ATOM_NAME_BYTES];
        self.class_by_name(ClassSelector::Name(name).name(&mut integer).ok()?)
    }

    fn class_by_name(&self, name: &[u8]) -> Option<ClassHandle> {
        let matches = |stored: &[u8]| {
            stored.iter().copied().map(crate::fold_window_caption_byte)
                .eq(name.iter().copied().map(crate::fold_window_caption_byte))
        };
        if let Some((handle, _)) = BUILTIN_CLASSES
            .iter()
            .find(|(_, (stored, _))| matches(stored.as_bytes()))
        {
            return Some(*handle);
        }
        if let Some(&(class, _)) = SYSTEM_CLASSES.iter().find(|(_, stored)| matches(stored)) {
            return Some(class);
        }
        self.classes
            .iter()
            .position(|entry| {
                entry.as_ref().is_some_and(|entry| {
                    matches(entry.definition.0.as_bytes())
                })
            })
            .map(|index| ClassHandle(index as u32 + 1))
    }

    fn system_window_class(&self, window: WindowHandle) -> Option<ClassHandle> {
        if window == WindowHandle::DESKTOP {
            Some(ClassHandle::DESKTOP)
        } else if self.icon_name_window == Some(window) {
            Some(ClassHandle::ICON_NAME)
        } else if self.tracked_popup_window(window).is_some() {
            Some(ClassHandle::MENU)
        } else {
            None
        }
    }

    pub(crate) fn metadata_class(&self, window: WindowHandle) -> Result<ClassHandle, Error> {
        self.window(window)?.class.or_else(|| self.system_window_class(window)).ok_or(Error::InvalidClass)
    }

    pub(crate) fn builtin_class_procedure_override(&self, class: ClassHandle) -> Option<WindowProc> {
        BuiltinClass::index(class).and_then(|index| self.builtin_classes[index].procedure)
    }

    fn class_procedure(&self, class: ClassHandle) -> Result<WindowProc, Error> {
        if let Some(procedure) = self.builtin_class_procedure_override(class) {
            return Ok(procedure);
        }
        self.default_class_procedure(class)
    }

    fn default_class_procedure(&self, class: ClassHandle) -> Result<WindowProc, Error> {
        match class {
            ClassHandle::MENU => Ok(Self::menu_class_window_proc),
            ClassHandle::DESKTOP | ClassHandle::ICON_NAME => Ok(Self::def_window_proc),
            _ => Ok(self.class(class)?.1.procedure),
        }
    }

    /// Create an internal system window without publishing it as an application window.
    pub(crate) fn insert_system_window(
        &mut self, class: ClassHandle, rect: Rect, title: Name<{ crate::MAX_WINDOW_CAPTION_BYTES }>,
    ) -> Result<WindowHandle, Error> {
        let procedure = self.builtin_class_procedure_override(class);
        let extra = ExtraBytes::new(self.class_words(class)?.window_extra_bytes)?;
        let dc_style = self.class_dc_style(class);
        let window = self.insert_window(None, WindowHandle::DESKTOP, rect, title)?;
        if dc_style == ClassDcStyle::Class {
            self.class_words_mut(class)?.has_class_dc = true;
        }
        let node = self.window_mut(window)?;
        node.extra = extra;
        node.has_own_dc = dc_style == ClassDcStyle::Own;
        if let Some(procedure) = procedure {
            node.procedure = procedure;
            node.system_class_procedure_overridden = true;
        }
        Ok(window)
    }

    fn menu_class_window_proc(&mut self, message: Message) -> i32 {
        if self.menu_popup.is_some_and(|popup| Some(popup.window) == message.window) {
            match self.dispatch_menu_popup(message, None) {
                Ok(false) => (),
                Ok(true) | Err(_) => return 0,
            }
        }
        self.def_window_proc(message)
    }

    pub fn get_class_name(&self, window: WindowHandle) -> Result<&[u8], Error> {
        if let Some(class) = self.window(window)?.class {
            return Ok(self.class(class)?.0.as_bytes());
        }
        let class = self.system_window_class(window).ok_or(Error::InvalidClass)?;
        SYSTEM_CLASSES.iter().find(|(handle, _)| *handle == class)
            .map(|&(_, name)| name).ok_or(Error::InvalidClass)
    }

    /// Copy the class name into a bounded, NUL-terminated buffer.
    pub fn get_class_name_into(&self, window: WindowHandle, output: &mut [u8]) -> Result<u32, Error> {
        let name = self.get_class_name(window)?;
        let copied = match (name, output) {
            ([b'#', digits @ ..], [hash, tail @ ..])
                if !tail.is_empty() && digits.iter().all(u8::is_ascii_digit) =>
            {
                *hash = b'#';
                let first = digits.len().saturating_sub(tail.len() - 1);
                1 + crate::resources::copy_c_string(&digits[first..], tail)
            }
            (name, output) => crate::resources::copy_c_string(name, output),
        };
        Ok(copied)
    }

    pub fn create_window(&mut self, spec: WindowSpec<'_>) -> Result<WindowHandle, Error> {
        self.create_window_with_control_id(spec, None)
    }

    /// Create an application window with an explicit instance identifier.
    pub fn create_window_with_instance(
        &mut self,
        spec: WindowSpec<'_>,
        instance: u32,
    ) -> Result<WindowHandle, Error> {
        if !self.is_application_class(spec.class) {
            return Err(Error::InvalidClass);
        }
        self.create_application_window(spec, None, None, 0, 0, false, instance)
    }

    /// Create a child with the given ID, available from its first creation callback.
    pub fn create_child_window(&mut self, spec: WindowSpec<'_>, id: u32) -> Result<WindowHandle, Error> {
        if spec.parent.is_none_or(|parent| parent == WindowHandle::DESKTOP) {
            return Err(Error::InvalidWindow);
        }
        self.create_window_with_control_id(spec, Some(id))
    }

    /// Create an application child with its ID and initial window styles.
    pub fn create_child_window_with_styles(
        &mut self,
        spec: WindowSpec<'_>,
        id: u32,
        styles: u32,
    ) -> Result<WindowHandle, Error> {
        self.create_child_window_with_data(spec, id, styles, &[])
    }

    pub(crate) fn create_child_window_with_data(
        &mut self,
        spec: WindowSpec<'_>,
        id: u32,
        styles: u32,
        data: &[u8],
    ) -> Result<WindowHandle, Error> {
        if styles == 0 && data.is_empty() {
            return self.create_child_window(spec, id);
        }
        if spec.parent.is_none_or(|parent| parent == WindowHandle::DESKTOP) {
            return Err(Error::InvalidWindow);
        }
        self.create_styled_application_window(spec, Some(CreationAttachment::Control(id, data)), styles)
    }

    fn create_window_with_control_id(
        &mut self,
        spec: WindowSpec<'_>,
        control_id: Option<u32>,
    ) -> Result<WindowHandle, Error> {
        let id = control_id.unwrap_or(0);
        if spec.class == ClassHandle::EDIT {
            return self.create_edit(EditSpec {
                parent: spec.parent.ok_or(Error::InvalidWindow)?,
                rect: spec.rect,
                text: spec.title,
                visible: spec.visible,
                id,
            });
        }
        if spec.class == ClassHandle::BUTTON {
            return self.create_button(ButtonSpec {
                parent: spec.parent.ok_or(Error::InvalidWindow)?,
                rect: spec.rect,
                text: spec.title,
                visible: spec.visible,
                id,
                kind: ButtonKind::Push,
            });
        }
        if spec.class == ClassHandle::STATIC {
            return self.create_static_with_control_id(StaticSpec {
                parent: spec.parent.ok_or(Error::InvalidWindow)?,
                rect: spec.rect,
                text: spec.title,
                visible: spec.visible,
                kind: StaticKind::Text(TextAlignment::Left),
            }, control_id);
        }
        if spec.class == ClassHandle::LISTBOX {
            return self.create_listbox(crate::ListBoxSpec {
                parent: spec.parent.ok_or(Error::InvalidWindow)?,
                rect: spec.rect,
                visible: spec.visible,
                id,
                style: crate::ListBoxStyle::default(),
            });
        }
        if spec.class == ClassHandle::SCROLLBAR {
            return self.create_scrollbar(crate::ScrollBarSpec {
                parent: spec.parent.ok_or(Error::InvalidWindow)?,
                rect: spec.rect,
                visible: spec.visible,
                id,
                orientation: crate::ScrollOrientation::Horizontal,
            });
        }
        let attachment = control_id.map(|id| CreationAttachment::Control(id, &[]));
        self.create_application_window(spec, None, attachment, 0, 0, false, 0)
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
        self.create_application_window(spec, None, None, frame_style, 0, false, 0)
    }

    /// Create an application window with frame, system menu and input styles.
    pub fn create_window_with_styles(
        &mut self,
        spec: WindowSpec<'_>,
        styles: u32,
    ) -> Result<WindowHandle, Error> {
        if styles == 0 {
            return self.create_window(spec);
        }
        if spec.class == ClassHandle::EDIT && styles & !(crate::edit::EDIT_WINDOW_STYLES | WS_BORDER | WS_HSCROLL | WS_VSCROLL | WS_CHILD | WS_VISIBLE | WINDOW_CLIP_STYLES) == 0 {
            let edit = self.insert_edit(EditSpec {
                parent: spec.parent.ok_or(Error::InvalidWindow)?,
                rect: spec.rect,
                text: spec.title,
                visible: spec.visible,
                id: 0,
            }, styles)?;
            return self.finish_control_creation(edit, spec.title, spec.visible || styles & WS_VISIBLE != 0, &[]);
        }
        if spec.class == ClassHandle::SCROLLBAR
            && styles & !(crate::scrollbar::SBS_STYLES | WS_CHILD | WS_VISIBLE | WS_DISABLED | WS_GROUP | WS_TABSTOP | WINDOW_CLIP_STYLES) == 0
        {
            let visible = spec.visible || styles & WS_VISIBLE != 0;
            let bar = self.insert_styled_scrollbar(spec.parent.ok_or(Error::InvalidWindow)?, spec.rect, 0, styles, visible)?;
            return self.finish_control_creation(bar, b"", visible, &[]);
        }
        self.create_styled_application_window(spec, None, styles)
    }

    /// Create a top-level application window with an explicit menu. Once the
    /// menu is attached, the window owns it, including during creation callbacks.
    pub fn create_window_with_menu(
        &mut self,
        spec: WindowSpec<'_>,
        styles: u32,
        menu: MenuHandle,
    ) -> Result<WindowHandle, Error> {
        self.create_styled_application_window(spec, Some(CreationAttachment::Menu(menu)), styles)
    }

    fn create_styled_application_window(
        &mut self,
        spec: WindowSpec<'_>,
        attachment: Option<CreationAttachment<'_>>,
        styles: u32,
    ) -> Result<WindowHandle, Error> {
        if styles & !CREATION_STYLES != 0 {
            return Err(Error::InvalidParameter);
        }
        if !self.is_application_class(spec.class) {
            return Err(Error::InvalidClass);
        }
        self.create_application_window(spec, None, attachment, styles, 0, false, 0)
    }

    /// Create a top-level popup with an optional owner. The popup has its own
    /// desktop coordinates and is not a child of its owner.
    pub fn create_popup_window(
        &mut self,
        spec: WindowSpec<'_>,
        owner: Option<WindowHandle>,
    ) -> Result<WindowHandle, Error> {
        self.create_popup_window_impl(spec, owner, None)
    }

    /// Create a top-level popup with an explicit menu, owned by the popup.
    pub fn create_popup_window_with_menu(
        &mut self,
        spec: WindowSpec<'_>,
        owner: Option<WindowHandle>,
        menu: MenuHandle,
    ) -> Result<WindowHandle, Error> {
        self.create_popup_window_impl(spec, owner, Some(menu))
    }

    fn create_popup_window_impl(
        &mut self,
        spec: WindowSpec<'_>,
        owner: Option<WindowHandle>,
        menu: Option<MenuHandle>,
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
        self.create_application_window(spec, owner, menu.map(CreationAttachment::Menu), WS_POPUP, 0, false, 0)
    }

    /// Create a hidden conversion popup for the application's registered class.
    pub fn create_convert_window(
        &mut self,
        class: ClassHandle,
        parameter: u32,
    ) -> Result<WindowHandle, Error> {
        let result = if BUILTIN_CLASSES.iter().any(|(builtin, _)| *builtin == class) {
            Err(Error::InvalidClass)
        } else {
            let spec = WindowSpec {
                class,
                parent: None,
                rect: self.convert_window_bounds(self.convert_window_height),
                title: b"",
                visible: false,
            };
            self.create_application_window(
                spec, None, None, WS_POPUP | WS_BORDER | metadata::WS_SYSMENU, parameter, true, 0,
            )
        };
        self.convert_window = result.ok();
        result
    }

    /// Apply an OEM show command only to the current conversion window.
    pub fn show_convert_window(&mut self, window: WindowHandle, command: u32) -> Result<(), Error> {
        self.check_application_window(window)?;
        let visible = self.window(window)?.visible;
        if self.convert_window == Some(window) && visible != (command != 0) {
            let mode = match command {
                0 => crate::ShowWindowMode::Hide,
                4 => crate::ShowWindowMode::OpenWithoutActivation,
                _ => crate::ShowWindowMode::Open,
            };
            self.show_window_mode(window, mode)?;
        }
        Ok(())
    }

    /// Store the requested height and reposition the current popup, if any.
    pub fn set_convert_window_height(&mut self, height: i32) -> Result<(), Error> {
        self.set_convert_window_height_impl(height, None)
    }

    /// Resize the conversion popup with pixel preservation and display DC refresh.
    pub fn set_convert_window_height_on_display(
        &mut self,
        height: i32,
        gdi: &mut Gdi<'_>,
        display: DcHandle,
    ) -> Result<(), Error> {
        self.set_convert_window_height_impl(height, Some((gdi, display)))
    }

    fn set_convert_window_height_impl(
        &mut self,
        height: i32,
        display: Option<(&mut Gdi<'_>, DcHandle)>,
    ) -> Result<(), Error> {
        if height < 0 {
            return Err(Error::InvalidParameter);
        }
        self.convert_window_height = height;
        if let Some(window) = self.convert_window {
            // USER.56 clamps the extent after USER.172 has chosen the origin.
            // CDMAGDA supplies bitmaps 7FFF (26 × 14) and 7FFE (13 × 14),
            // plus one pixel of vertical padding. The System font is 15 pixels.
            const MIN_WIDTH: i32 = 3 * (26 / 2 + 13);
            const MIN_HEIGHT: i32 = 14 + 2 * crate::rects::FRAME_STROKE + 1;
            let mut bounds = self.convert_window_bounds(height);
            bounds.right = bounds.right.max(MIN_WIDTH);
            bounds.bottom = add(bounds.top, height.max(MIN_HEIGHT))?;
            if let Some((gdi, dc)) = display {
                let previous = self.get_window_rect(window)?;
                let was_displayed = self.is_window_content_displayed(window);
                self.apply_window_move(window, bounds, Some((gdi, dc)), true)?;
                if was_displayed && self.get_window_rect(window) == Ok(bounds) {
                    self.paint_moved_popup_frames(window, previous, gdi, dc)?;
                }
            } else {
                self.apply_window_move(window, bounds, None, true)?;
            }
        }
        Ok(())
    }

    fn convert_window_bounds(&self, height: i32) -> Rect {
        let screen = self.get_window_rect(WindowHandle::DESKTOP).unwrap();
        Rect::new(0, screen.bottom - height, screen.right, screen.bottom)
    }

    fn create_application_window(
        &mut self,
        spec: WindowSpec<'_>,
        owner: Option<WindowHandle>,
        attachment: Option<CreationAttachment<'_>>,
        style: u32,
        parameter: u32,
        allow_zero_height: bool,
        instance: u32,
    ) -> Result<WindowHandle, Error> {
        let title = Name::new(spec.title)?;
        let parent = spec.parent.unwrap_or(WindowHandle::DESKTOP);
        let (control_id, explicit_menu, data) = match attachment {
            Some(CreationAttachment::Control(id, data)) => (Some(id), None, data),
            Some(CreationAttachment::Menu(menu)) => (None, Some(menu), &[][..]),
            None => (None, None, &[][..]),
        };
        let menu = if let Some(menu) = explicit_menu {
            if parent != WindowHandle::DESKTOP {
                return Err(Error::InvalidParameter);
            }
            self.check_menu_attachment(menu)?;
            Some(menu)
        } else if parent == WindowHandle::DESKTOP {
            self.create_class_menu(spec.class)?
        } else {
            None
        };
        let handle = self.insert_window_with_bounds(
            Some(spec.class), parent, spec.rect, title, allow_zero_height,
        );
        let handle = match handle {
            Ok(handle) => handle,
            Err(error) => {
                if let Some(menu) = menu.filter(|_| explicit_menu.is_none()) {
                    self.destroy_menu(menu)?;
                }
                return Err(error);
            }
        };
        let node = self.window_mut(handle)?;
        node.instance = instance;
        node.menu = menu;
        node.owner = owner;
        node.control_id = control_id;
        node.apply_creation_style(style);
        let created = (|| {
            self.initialize_window_creation_with_data(handle, spec.parent, spec.title, spec.visible, parameter, data)?;
            if spec.visible {
                self.show_window(handle, true)?;
            }
            self.finish_session_window(handle)?;
            Ok(handle)
        })();
        if created.is_err() && self.is_window(handle) {
            let _ = self.destroy_window_impl(handle, false, None);
        }
        created
    }

    pub(crate) fn finish_control_creation(
        &mut self,
        handle: WindowHandle,
        title: &[u8],
        visible: bool,
        data: &[u8],
    ) -> Result<WindowHandle, Error> {
        let parent = self.window(handle)?.parent;
        self.initialize_window_creation_with_data(handle, Some(parent), title, visible, 0, data)?;
        if visible {
            self.show_window(handle, true)?;
        }
        Ok(handle)
    }

    pub(crate) fn initialize_window_creation(
        &mut self,
        handle: WindowHandle,
        parent: Option<WindowHandle>,
        title: &[u8],
        visible: bool,
        parameter: u32,
    ) -> Result<(), Error> {
        self.initialize_window_creation_with_data(handle, parent, title, visible, parameter, &[])
    }

    fn initialize_window_creation_with_data(
        &mut self,
        handle: WindowHandle,
        parent: Option<WindowHandle>,
        title: &[u8],
        visible: bool,
        parameter: u32,
        data: &[u8],
    ) -> Result<(), Error> {
        let node = self.window(handle)?;
        let early_client = node.popup || node.is_child_window();
        let mut creation = CreationRequest {
            window: handle,
            class: node.class.ok_or(Error::InvalidClass)?,
            instance: node.instance,
            parent,
            owner: node.owner,
            rect: node.rect,
            title: Name::new(title)?,
            visible,
            popup: node.popup,
            frame_style: node.frame_style,
            style: self.get_window_long(handle, GWL_STYLE)? | if visible { WS_VISIBLE } else { 0 },
            control_id: node.control_id,
            menu: node.menu,
            data: [0; u8::MAX as usize],
            data_len: u8::try_from(data.len()).map_err(|_| Error::InvalidParameter)?,
            parameter,
        };
        creation.data[..data.len()].copy_from_slice(data);
        let non_client_created = self.send_creation_message(creation, WM_NCCREATE)?;
        self.window(handle)?;
        if non_client_created == 0 {
            self.destroy_window_impl(handle, false, None)?;
            return Err(Error::InvalidParameter);
        }
        if early_client {
            if let Err(error) = self.calculate_non_client(handle) {
                if self.is_window(handle) {
                    self.destroy_window_impl(handle, false, None)?;
                }
                return Err(error);
            }
        }
        let created = self.send_creation_message(creation, WM_CREATE)?;
        self.window(handle)?;
        if created == -1 {
            self.destroy_window(handle)?;
            return Err(Error::InvalidParameter);
        }
        if !early_client {
            if let Err(error) = self.calculate_non_client(handle) {
                if self.is_window(handle) {
                    self.destroy_window(handle)?;
                }
                return Err(error);
            }
        }
        Ok(())
    }

    /// Read the original inputs during the window's WM_NCCREATE or WM_CREATE.
    pub fn window_creation(&self, handle: WindowHandle) -> Result<WindowCreation<'_>, Error> {
        let request = self.window_creation.as_ref()
            .filter(|request| request.window == handle)
            .ok_or(Error::InvalidParameter)?;
        Ok(WindowCreation {
            spec: WindowSpec {
                class: request.class,
                parent: request.parent,
                rect: request.rect,
                title: request.title.as_bytes(),
                visible: request.visible,
            },
            owner: request.owner,
            instance: request.instance,
            popup: request.popup,
            frame_style: request.frame_style,
            style: request.style,
            control_id: request.control_id,
            menu: request.menu,
            creation_data: &request.data[..usize::from(request.data_len)],
            parameter: request.parameter,
        })
    }

    fn send_creation_message(&mut self, request: CreationRequest, id: u32) -> Result<i32, Error> {
        let previous = self.window_creation.replace(request);
        let result = self.dispatch_message(Message::window(request.window, id, 0, 0));
        self.window_creation = previous;
        result
    }

    pub(crate) fn insert_window(
        &mut self,
        class: Option<ClassHandle>,
        parent: WindowHandle,
        rect: Rect,
        title: Name<{ crate::MAX_WINDOW_CAPTION_BYTES }>,
    ) -> Result<WindowHandle, Error> {
        self.insert_window_with_bounds(class, parent, rect, title, false)
    }

    fn insert_window_with_bounds(
        &mut self,
        class: Option<ClassHandle>,
        parent: WindowHandle,
        rect: Rect,
        title: Name<{ crate::MAX_WINDOW_CAPTION_BYTES }>,
        allow_zero_height: bool,
    ) -> Result<WindowHandle, Error> {
        let (procedure, extra) = match class {
            Some(class) => {
                let procedure = self.class_procedure(class)?;
                let extra = ExtraBytes::new(self.class_words(class)?.window_extra_bytes)?;
                (procedure, extra)
            }
            None => (
                Self::def_window_proc as WindowProc,
                ExtraBytes::EMPTY,
            ),
        };
        let parent_window = self.window(parent)?;
        if parent_window.destroying || parent_window.static_kind.is_some() {
            return Err(Error::InvalidWindow);
        }
        if allow_zero_height && rect.top == rect.bottom {
            if !rect.right.checked_sub(rect.left).is_some_and(|width| width > 0) {
                return Err(Error::InvalidParameter);
            }
        } else {
            check_rect(rect)?;
        }
        let offset = origin(self.client_screen_rect(parent)?);
        translate_rect(rect, i64::from(offset.x), i64::from(offset.y))?;
        let slot = self
            .windows
            .iter()
            .position(Option::is_none)
            .ok_or(Error::Capacity)?;
        let handle = WindowHandle(self.next_handle);
        self.next_handle = self.next_handle.checked_add(1).ok_or(Error::Capacity)?;
        if self.next_handle == WindowHandle::BROADCAST.raw() {
            self.next_handle += 1;
        }
        let dc_style = class.map_or(ClassDcStyle::Common, |handle| self.class_dc_style(handle));
        let caption = if title.as_bytes().is_empty() { None } else {
            Some(self.captions.insert(title, None)?)
        };
        if let Some(handle) = class.filter(|_| dc_style == ClassDcStyle::Class) {
            self.class_words_mut(handle)?.has_class_dc = true;
        }
        self.windows[slot] = Some(Window {
            handle,
            session_window: None,
            session_parent: None,
            track_client_bounds: false,
            published_client_bounds: None,
            published_child_pointer_bounds: Rect::default(),
            session_ready: false,
            session_raise: false,
            class,
            has_own_dc: dc_style == ClassDcStyle::Own,
            instance: 0,
            procedure,
            procedure_on_display: None,
            system_class_procedure_overridden: false,
            parent,
            owner: None,
            session_popup_owner: None,
            dormant_style_parent: None,
            popup: false,
            tiled: false,
            icon_rect: None,
            last_icon_slot: 0,
            rect,
            frame_style: 0,
            style_metadata: 0,
            client_override: None,
            calculating_client: false,
            caption,
            damage: Region::EMPTY,
            erase: false,
            paint_session: None,
            visible: false,
            enabled: true,
            preparing_destroy: false,
            destroying: false,
            querying_icon_open: false,
            notifying_visibility: false,
            extra,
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
        // Every occupied entry in the ordering has a live non-desktop window.
        let end = self.order.iter().position(Option::is_none).unwrap();
        let index = self.z_order_insertion(class.is_none());
        self.order.copy_within(index..end, index + 1);
        self.order[index] = Some(handle);
        Ok(handle)
    }

    pub fn destroy_window(&mut self, handle: WindowHandle) -> Result<(), Error> {
        self.destroy_window_impl(handle, true, None)
    }

    /// Destroy a window and update the surviving layout on the desktop surface.
    pub fn destroy_window_on_display(
        &mut self,
        handle: WindowHandle,
        gdi: &mut Gdi<'_>,
        display: DcHandle,
    ) -> Result<(), Error> {
        self.with_layout_redraw(gdi, display, |user, gdi, dc| {
            user.destroy_window_impl(handle, true, Some((gdi, dc)))
        })
    }

    /// Destroy the task's current top-level windows before a cooperative exit.
    /// Keep processing the snapshot if an individual session release fails.
    pub fn destroy_task_windows(&mut self) -> Result<(), Error> {
        let mut failure = None;
        self.enum_windows(0, |user, window, _| {
            if let Err(error) = user.destroy_window(window) {
                failure.get_or_insert(error);
            }
            true
        });
        failure.map_or(Ok(()), Err)
    }

    /// Use the OEM task-exit order when application procedures are unavailable.
    pub fn terminate_task_windows(&mut self) -> Result<(), Error> {
        for window in self.windows.iter_mut().flatten() {
            if window.handle != WindowHandle::DESKTOP {
                window.procedure = Self::def_window_proc;
                window.procedure_on_display = None;
            }
        }
        self.destroy_task_windows()?;
        self.retire_task_class_dcs();
        if self.classes.iter().any(Option::is_some) {
            if let Some(session) = self.window_session {
                (session.publish_classes)(&[])?;
            }
            self.published_classes_for = None;
            for index in 0..self.classes.len() {
                let menu = self.classes[index].take().and_then(|class| class.menu);
                self.release_class_menu(menu)?;
            }
        }
        for index in 0..BUILTIN_CLASS_COUNT {
            let menu = self.builtin_classes[index].menu;
            self.release_class_menu(menu)?;
            self.builtin_classes[index] = BuiltinClass::DEFAULTS[index];
        }
        self.window_mut(WindowHandle::DESKTOP)?.caption = None;
        self.captions.clear();
        Ok(())
    }

    /// Retire the local USER desktop after the session service revokes registration.
    pub fn detach_window_session(&mut self) -> Result<(), Error> {
        if self.window_session.take().is_none() {
            return Ok(());
        }
        self.published_classes_for = None;
        self.published_top_level = None;
        self.posted_queue_owner = None;
        for window in self.windows.iter_mut().flatten() {
            window.session_window = None;
        }
        let destroyed = self.terminate_task_windows();
        self.queue[..self.queue_len].fill(None);
        self.queue_len = 0;
        self.posted_queue_len = 0;
        self.timers.fill(None);
        self.pending_pointer_motion = None;
        self.reset_oem_input();
        self.oem_layer_suspended = true;
        self.post_quit_message(0);
        destroyed
    }

    fn destroy_window_impl(
        &mut self,
        handle: WindowHandle,
        notify_destroy: bool,
        mut display: Option<(&mut Gdi<'_>, DcHandle)>,
    ) -> Result<(), Error> {
        if self.preparing_client_layout {
            self.check_client_layout_change(handle)?;
        }
        let window = self.window(handle)?;
        if handle == WindowHandle::DESKTOP || window.preparing_destroy || window.destroying {
            return Err(Error::InvalidWindow);
        }
        let popup_bounds = (self.tracked_popup_window(handle).is_some()
            || self.icon_name_window == Some(handle))
            .then(|| self.get_window_rect(handle))
            .transpose()?;
        let session = match window.session_window {
            Some(identity) => Some((self.window_session.ok_or(Error::Unsupported)?, identity)),
            None => None,
        };
        let mut layout = None;
        let mut previous_zoom = None;
        self.window_mut(handle)?.preparing_destroy = true;
        let result = (|| {
            if let Some((session, identity)) = session {
                (session.prepare_release)(self, handle, identity)?;
            }
            layout = self.tiled_removal(handle)?;
            if let Some(layout) = &mut layout {
                layout.prepare(self)?;
            }
            let refresh_system_modal = self.has_dialog_session_modal(handle);
            let mut commit = |user: &mut Self| {
                user.clear_dialog_session_modal(handle);
                previous_zoom = user.visible_fullscreen_window().filter(|&owner| owner == handle);
                if user.active == Some(handle) && user.previous_active.is_none() {
                    user.previous_active = user.activation_after_destroy(handle);
                }
                let remove = |user: &mut Self| {
                    let window = user.window_mut(handle).unwrap();
                    window.preparing_destroy = false;
                    window.destroying = true;
                    window.session_window = None;
                    if user.is_fullscreen(handle) {
                        user.zoom = None;
                    }
                    if user.system_modal == Some(handle) {
                        user.system_modal = None;
                    }
                };
                if let Some(layout) = &mut layout {
                    let display = display.as_mut().map(|(gdi, dc)| (&mut **gdi, *dc));
                    layout.commit_removal(user, display, remove);
                } else {
                    remove(user);
                }
            };
            let release = crate::WindowRelease { user: self, refresh_system_modal, commit: &mut commit };
            if let Some((session, identity)) = session {
                (session.release)(Some(release), identity)?;
            } else {
                release.commit();
            }
            Ok(())
        })();
        if let Err(error) = result {
            self.window_mut(handle)?.preparing_destroy = false;
            let _ = self.sync_session_top_level();
            return Err(error);
        }
        let _ = self.sync_session_top_level();
        self.release_window_caret(handle);
        self.remove_tracked_popup(handle);
        if self.menu_popup.is_some_and(|popup| popup.window == handle) {
            self.menu_popup = None;
            self.popup_metrics = None;
        }
        if self.icon_name_window == Some(handle) {
            self.icon_name_window = None;
        }
        self.release_unavailable_input();
        let order = self.order;
        for owned in order.into_iter().flatten().rev() {
            if self.window(owned).is_ok_and(|window| {
                !window.preparing_destroy && !window.destroying && window.owner == Some(handle)
            }) {
                self.destroy_window(owned)?;
            }
        }
        if notify_destroy {
            self.notify(handle, WM_DESTROY, 0);
        }
        if self.window(handle)?.class.is_some() {
            self.notify(handle, WM_NCDESTROY, 0);
        }
        let order = self.order;
        for child in order.into_iter().flatten().rev() {
            if self.window(child).is_ok_and(|window| {
                !window.preparing_destroy && !window.destroying && window.parent == handle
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
        self.invalidate_cached_dcs(Some(handle));
        let previous_band = self.icon_band_height();
        let compacted = self.release_icon_band_window(handle);
        if self.convert_window == Some(handle) {
            self.convert_window = None;
        }
        let slot = self
            .windows
            .iter_mut()
            .find(|entry| entry.as_ref().is_some_and(|window| window.handle == handle))
            .unwrap();
        let caption = slot.take().and_then(|window| window.caption);
        self.reclaim_caption(caption);
        let index = self
            .order
            .iter()
            .position(|entry| *entry == Some(handle))
            .unwrap();
        self.order.copy_within(index + 1.., index);
        self.order[MAX_WINDOWS - 1] = None;
        self.discard_window_messages(handle);
        let current_band = self.icon_band_height();
        let layout_on_display = display.is_some() && layout.is_some();
        // A refit captures the surviving tiles before its commit invalidates their clients.
        if (current_band < previous_band || previous_zoom.is_some())
            && self.refit_surviving_tiles(layout.as_ref(), display) == Ok(true)
        {
            layout = None;
        } else if let Some(bounds) = popup_bounds {
            self.invalidate_exposed(bounds);
        } else if !layout_on_display || current_band != previous_band || compacted.is_some() {
            self.invalidate_desktop();
        }
        if compacted.is_some() {
            let _ = self.sync_session_top_level();
        }
        if previous_zoom.is_some() {
            self.notify_zoom_change(previous_zoom);
        }
        if let Some(layout) = &layout {
            layout.notify(self);
        }
        if let Some(moves) = compacted {
            self.notify_committed_descendant_moves(&moves);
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

    /// Provide a query for visible popups in the shared graphical session.
    pub const fn with_session_popup_query(
        mut self, query: fn(&mut User) -> Result<bool, Error>,
    ) -> Self {
        self.session_popup_query = Some(query);
        self
    }

    pub fn session_window(&mut self, handle: WindowHandle) -> Result<crate::SessionWindow, Error> {
        let session = self.window_session.ok_or(Error::Unsupported)?;
        let window = self.window(handle)?;
        if window.destroying {
            return Err(Error::InvalidWindow);
        }
        let previous = window.session_window;
        let parent = window.parent;
        let session_parent = window.session_parent;
        let owner = window.owner;
        let session_popup_owner = window.session_popup_owner;
        let identity = (session.acquire)(previous)?;
        if Some(identity) != previous && (session_parent.is_some() || parent != WindowHandle::DESKTOP) {
            let result = match session_parent {
                Some(parent) => Ok(parent.window),
                None => self.session_window(parent),
            }.and_then(|parent| (session.publish_structural_parent)(identity, Some(parent)));
            if let Err(error) = result {
                let _ = (session.release)(None, identity);
                return Err(error);
            }
        }
        if Some(identity) != previous {
            if owner.is_some() || session_popup_owner.is_some() {
                let result = match session_popup_owner {
                    Some(owner) => Ok(Some(owner)),
                    None => owner.map(|owner| self.session_window(owner)).transpose(),
                }.and_then(|owner| (session.publish_popup_owner)(identity, owner));
                if let Err(error) = result {
                    let _ = (session.release)(None, identity);
                    return Err(error);
                }
            }
            if let Err(error) = self.publish_inherited_property_atoms(handle, identity) {
                let _ = (session.release)(None, identity);
                return Err(error);
            }
        }
        let window = self.window_mut(handle)?;
        if Some(identity) != previous {
            window.session_window = Some(identity);
            if previous.is_some() {
                window.track_client_bounds = false;
            }
            window.published_client_bounds = None;
            window.published_child_pointer_bounds = Rect::default();
        }
        Ok(identity)
    }

    pub(crate) fn finish_session_window(&mut self, handle: WindowHandle) -> Result<(), Error> {
        let window = self.window_mut(handle)?;
        if !window.is_child_window() {
            window.session_ready = true;
            let _ = self.sync_session_top_level();
        }
        Ok(())
    }

    /// Publish completed top-level windows in the process's EnumWindows order.
    /// A failed update can be retried without changing the local window tree.
    pub fn sync_session_top_level(&mut self) -> Result<(), Error> {
        let Some(session) = self.window_session else {
            return Ok(());
        };
        let order = self.top_level_snapshot(|window| window.session_ready && !window.preparing_destroy);
        let Some((first, group)) = order[0] else {
            // Releasing each identity removes its record from the server.
            self.published_top_level = None;
            if self.has_session_geometry() && self.window(WindowHandle::DESKTOP)?.session_window.is_some() {
                let desktop = self.session_window(WindowHandle::DESKTOP)?;
                self.sync_session_geometry(session, desktop.process)?;
            }
            return Ok(());
        };
        let anchor = self.session_window(first)?;
        if self.has_session_geometry() {
            self.sync_session_geometry(session, anchor.process)?;
        }
        self.sync_session_class_names(anchor.process)?;
        let bounds = order.map(|entry| {
            let Some((handle, _)) = entry else { return (None, None) };
            let Ok(window) = self.window(handle) else { return (None, None) };
            let tile = window.is_layout_tile().then(|| origin(self.tile_rect(window)));
            let pointer = self.get_window_rect(handle).ok().filter(|rect| {
                self.is_window_displayed(handle) && !window.is_input_transparent()
                    && rect.left < rect.right && rect.top < rect.bottom
            });
            (pointer, tile)
        });
        if self.published_top_level == Some((anchor, order, bounds)) {
            return Ok(());
        }
        let mut records = [SessionTopLevelWindow::EMPTY; MAX_WINDOWS];
        records[0] = self.describe_session_window(first, anchor.id, group)?;
        (records[0].pointer_bounds, records[0].tile_origin) = bounds[0];
        let mut count = 1;
        for &(window, group) in order[1..].iter().flatten() {
            let identity = self.session_window(window)?;
            records[count] = self.describe_session_window(window, identity.id, group)?;
            (records[count].pointer_bounds, records[count].tile_origin) = bounds[count];
            count += 1;
        }
        (session.publish_top_level)(&records[..count])?;
        for (window, _) in order.into_iter().flatten() {
            self.window_mut(window)?.session_raise = false;
        }
        self.published_top_level = Some((anchor, order, bounds));
        Ok(())
    }

    /// Return the current client extent and publish subsequent changes for remote descendants.
    pub fn track_session_client_bounds(&mut self, handle: WindowHandle) -> Result<Rect, Error> {
        let bounds = self.client_screen_rect(handle)?;
        self.window_mut(handle)?.track_client_bounds = true;
        Ok(bounds)
    }

    fn has_session_geometry(&self) -> bool {
        self.windows.iter().flatten().any(|window| {
            window.track_client_bounds || window.session_parent.is_some()
                || window.parent != WindowHandle::DESKTOP && window.session_window.is_some()
        })
    }

    fn sync_session_geometry(&mut self, session: crate::WindowSession, process: u32) -> Result<(), Error> {
        let mut records = [(crate::SessionWindow { process: 0, id: 0 }, Rect::default()); MAX_WINDOWS];
        let mut handles = [WindowHandle::DESKTOP; MAX_WINDOWS];
        let mut count = 0;
        for window in self.windows.iter().flatten().filter(|window| {
            window.track_client_bounds && !window.destroying && !window.preparing_destroy
        }) {
            let Some(identity) = window.session_window.filter(|identity| identity.process == process) else { continue };
            let bounds = self.client_screen_rect(window.handle)?;
            if window.published_client_bounds != Some(bounds) {
                records[count] = (identity, bounds);
                handles[count] = window.handle;
                count += 1;
            }
        }
        if count != 0 {
            (session.publish_client_bounds)(&records[..count])?;
            for (&handle, &(_, bounds)) in handles[..count].iter().zip(&records[..count]) {
                self.window_mut(handle)?.published_client_bounds = Some(bounds);
            }
        }
        self.sync_child_pointer_bounds(session, process)
    }

    fn sync_child_pointer_bounds(
        &mut self, session: crate::WindowSession, process: u32,
    ) -> Result<(), Error> {
        let mut records = [(crate::SessionWindow { process: 0, id: 0 }, Rect::default()); MAX_WINDOWS];
        let mut handles = [WindowHandle::DESKTOP; MAX_WINDOWS];
        let mut count = 0;
        for window in self.windows.iter().flatten() {
            if !window.is_child_window() {
                continue;
            }
            let Some(identity) = window.session_window.filter(|identity| identity.process == process) else { continue };
            let bounds = if self.is_window_displayed(window.handle) && self.is_input_enabled(window.handle) && !window.is_input_transparent() {
                let client = match window.session_parent {
                    Some(parent) => parent.client,
                    None => self.client_screen_rect(window.parent)?,
                };
                let clipped = self.get_window_rect(window.handle)?.intersection(client);
                if clipped.is_empty() { Rect::default() } else { clipped }
            } else {
                Rect::default()
            };
            if window.published_child_pointer_bounds != bounds {
                records[count] = (identity, bounds);
                handles[count] = window.handle;
                count += 1;
            }
        }
        if count != 0 {
            (session.publish_child_pointer_bounds)(&records[..count])?;
            for (&handle, &(_, bounds)) in handles[..count].iter().zip(&records[..count]) {
                self.window_mut(handle)?.published_child_pointer_bounds = bounds;
            }
        }
        Ok(())
    }

    pub(crate) fn collect_descendant_origins(
        &self,
        parent: WindowHandle,
        slots: &mut core::slice::IterMut<'_, Option<(WindowHandle, Point)>>,
    ) {
        for child in self.children(parent).rev() {
            self.collect_descendant_origins(child, slots);
            if let Some(position) = self.descendant_move_origin(child) {
                *slots.next().unwrap() = Some((child, position));
            }
        }
    }

    pub(crate) fn snapshot_descendant_origins(&self, parent: WindowHandle) -> [Option<(WindowHandle, Point)>; MAX_WINDOWS] {
        let mut origins = [None; MAX_WINDOWS];
        self.collect_descendant_origins(parent, &mut origins.iter_mut());
        origins
    }

    pub(crate) fn descendant_move_origin(&self, child: WindowHandle) -> Option<Point> {
        let window = self.window(child).ok()?;
        if window.destroying || window.preparing_destroy {
            return None;
        }
        self.client_screen_rect(child).ok().map(origin)
    }

    pub(crate) fn publish_changed_client_bounds(
        &mut self, window: WindowHandle, previous: Rect,
    ) -> Result<Point, Error> {
        let committed = self.client_screen_rect(window)?;
        if previous != committed {
            let _ = self.sync_session_top_level();
        }
        Ok(origin(committed))
    }

    pub(crate) fn notify_descendant_moves(
        &mut self, snapshot: &[Option<(WindowHandle, Point)>], previous: Point, committed: Point,
    ) {
        if previous == committed {
            return;
        }
        let dx = i64::from(committed.x) - i64::from(previous.x);
        let dy = i64::from(committed.y) - i64::from(previous.y);
        for &(child, old) in snapshot.iter().flatten() {
            if let Some(current) = self.descendant_move_origin(child) {
                if i64::from(current.x) == i64::from(old.x) + dx
                    && i64::from(current.y) == i64::from(old.y) + dy
                {
                    self.notify_point(child, WM_MOVE, current);
                }
            }
        }
    }

    pub(crate) fn notify_committed_descendant_moves(
        &mut self, moves: &[Option<(WindowHandle, Point)>],
    ) {
        for &(child, position) in moves.iter().flatten() {
            if self.descendant_move_origin(child) == Some(position) {
                self.notify_point(child, WM_MOVE, position);
            }
        }
    }

    /// Apply a published client rectangle to a child of that same session parent.
    pub fn update_session_parent_client(
        &mut self, child: WindowHandle, parent: crate::SessionWindow, client: Rect,
    ) -> Result<(), Error> {
        let node = self.window(child)?;
        let Some(previous) = node.session_parent.filter(|existing| existing.window == parent)
        else { return Ok(()) };
        if previous.client == client {
            return Ok(());
        }
        let rect = translate_rect(
            node.rect,
            i64::from(client.left) - i64::from(previous.client.left),
            i64::from(client.top) - i64::from(previous.client.top),
        )?;
        self.validate_window_move(child, rect)?;
        let previous_origin = origin(self.client_screen_rect(child)?);
        let descendants = self.snapshot_descendant_origins(child);
        let node = self.window_mut(child)?;
        node.rect = rect;
        node.session_parent = Some(crate::SessionParent { client, ..previous });
        let committed_origin = origin(self.client_screen_rect(child)?);
        self.invalidate_desktop();
        let _ = self.sync_session_top_level();
        self.notify_descendant_moves(&descendants, previous_origin, committed_origin);
        if previous_origin != committed_origin && self.client_to_screen(child, Point::default()) == Ok(committed_origin) {
            self.notify_point(child, WM_MOVE, committed_origin);
        }
        Ok(())
    }

    /// Return the clipped screen bounds of a child attached to a foreign parent.
    /// Empty bounds withdraw its surface from the session display.
    pub fn foreign_child_bounds(&self, child: WindowHandle) -> Result<Option<Rect>, Error> {
        let Some(parent) = self.window(child)?.session_parent else { return Ok(None) };
        if !self.is_window_content_displayed(child) {
            return Ok(Some(Rect::default()));
        }
        let bounds = self.get_window_rect(child)?.intersection(parent.client);
        Ok(Some(if bounds.is_empty() { Rect::default() } else { bounds }))
    }

    fn describe_session_window(&self, window: WindowHandle, id: u32, group: TopLevelGroup) -> Result<SessionTopLevelWindow, Error> {
        let custom_text = self.text_handlers(window)?.read.is_some();
        let class = Name::new(self.get_class_name(window)?)?;
        let window = self.window(window)?;
        let caption = self.caption_name(window).as_bytes();
        let published_len = caption.len().min(crate::MAX_TITLE_BYTES);
        Ok(SessionTopLevelWindow {
            id,
            group,
            raise: window.session_raise,
            custom_text: custom_text || published_len < caption.len(),
            pointer_bounds: None,
            tile_origin: None,
            class,
            caption: Name::new(&caption[..published_len])?,
        })
    }

    /// Get the structural parent of a child or the owner of a top-level popup.
    pub fn get_parent(&self, handle: WindowHandle) -> Result<Option<WindowHandle>, Error> {
        let window = self.window(handle)?;
        Ok(if window.parent != WindowHandle::DESKTOP {
            Some(window.parent)
        } else {
            window.owner.filter(|_| window.popup)
        })
    }

    /// Exchange the local structural parent, or the owner of a top-level popup.
    /// Keep a normal window's screen position, restoring the saved bounds of
    /// an iconic or fullscreen window before attaching it to a parent.
    pub fn set_window_parent(
        &mut self, handle: WindowHandle, parent: Option<WindowHandle>,
    ) -> Result<Option<WindowHandle>, Error> {
        self.reparent_window(handle, ParentDestination::Local(parent))
    }

    #[inline(never)]
    pub(super) fn set_style_window_type(
        &mut self, handle: WindowHandle, kind: u32, frame: u32, (visible, enabled): (bool, bool),
    ) -> Result<(), Error> {
        self.check_client_layout_change(handle)?;
        let window = self.window(handle)?;
        if window.preparing_destroy || window.destroying {
            return Err(Error::InvalidWindow);
        }
        let related = window.style_parent();
        let structural = kind == WS_CHILD;
        let popup = kind & WS_POPUP != 0;
        let (local, foreign) = match related.filter(|_| kind != 0) {
            Some(StyleParent::Local(parent)) => (Some(parent), None),
            Some(StyleParent::Foreign(parent)) => (None, Some(parent)),
            None => (None, None),
        };
        let session = self.window_session;
        let foreign_parent = if let Some(window) = foreign.filter(|_| structural) {
            let client = (session.ok_or(Error::Unsupported)?.read_parent_client)(self, window)?;
            Some(crate::SessionParent { window, client })
        } else {
            None
        };
        let local_parent = local.filter(|_| structural).unwrap_or(WindowHandle::DESKTOP);
        let mut layout = self.tiled_removal(handle)?;
        if let Some(layout) = &mut layout {
            layout.prepare(self)?;
        }
        if self.window(handle)?.style_parent() != related {
            return Err(Error::InvalidWindow);
        }
        self.check_window_parent_chain(handle, local)?;
        if structural && local.is_some_and(|parent| self.window(parent).is_ok_and(|node| node.static_kind.is_some())) {
            return Err(Error::InvalidWindow);
        }
        let offset = self.style_parent_client_origin(local_parent, layout.as_ref())?;
        let rebase = |screen| translate_rect(screen, -i64::from(offset.x), -i64::from(offset.y));
        let screen = self.window_rect_with_move(handle, None)?;
        let rect = rebase(screen)?;
        let window = self.window(handle)?;
        let previous = window.rect;
        let previous_frame = window.frame_style;
        let old_client = self.client_screen_rect(handle)?;
        let descendants = (previous_frame != frame).then(|| self.snapshot_descendant_origins(handle));
        let geometry = self.prepare_type_change_frame(handle, frame, visible)?;
        let zoom_normal = self.zoom.filter(|zoom| zoom.window == handle).map(|zoom| {
            translate_rect(zoom.normal, i64::from(rect.left) - i64::from(previous.left),
                i64::from(rect.top) - i64::from(previous.top))
        }).transpose()?;
        if let Some(session) = session {
            let identity = self.session_window(handle)?;
            let relation = match foreign {
                Some(relation) => Some(relation),
                None => local.map(|parent| self.session_window(parent)).transpose()?,
            };
            (session.publish_window_relation)(identity, relation, structural)?;
        }
        if let Some(layout) = &mut layout {
            layout.commit(self);
        }
        let creating = self.window_creation.is_some_and(|request| request.window == handle);
        let node = self.window_mut(handle)?;
        node.parent = local_parent;
        node.session_parent = foreign_parent;
        node.owner = local.filter(|_| popup);
        node.session_popup_owner = foreign.filter(|_| popup);
        node.dormant_style_parent = related.filter(|_| kind == 0);
        node.popup = popup;
        node.style_metadata = (node.style_metadata & !WS_CHILD) | (kind & WS_CHILD);
        node.tiled = false;
        node.frame_style = frame;
        node.set_geometry(WindowGeometry { rect, ..geometry });
        node.visible = visible;
        node.enabled = enabled;
        node.published_child_pointer_bounds = Rect::default();
        node.session_ready = !creating && !structural;
        node.session_raise = node.session_ready;
        if let Some(normal) = zoom_normal {
            self.zoom.as_mut().unwrap().normal = normal;
        }
        if previous_frame != frame {
            self.sync_window_frame_state(handle, previous_frame, frame)?;
        }
        self.published_top_level = None;
        self.invalidate_cached_dcs(None);
        self.invalidate_desktop();
        if let (Some(session), Some(parent)) = (session, foreign_parent) {
            // Catch an owner move made before the structural relation was published.
            if let Ok(client) = (session.read_parent_client)(self, parent.window) {
                let _ = self.update_session_parent_client(handle, parent.window, client);
            }
        }
        self.release_unavailable_input();
        let _ = self.sync_session_top_level();
        if let Some(layout) = &layout {
            layout.notify(self);
        }
        if let Some(descendants) = &descendants {
            if let Ok(client) = self.client_screen_rect(handle) {
                if crate::menu_bar::rect_size(client) != crate::menu_bar::rect_size(old_client) {
                    let size = crate::menu_bar::rect_size(client);
                    self.notify_point(handle, WM_SIZE, size);
                }
                self.notify_descendant_moves(descendants, origin(old_client), origin(client));
            }
        }
        Ok(())
    }

    fn style_parent_client_origin(
        &self, handle: WindowHandle, layout: Option<&crate::tiling::Layout>,
    ) -> Result<Point, Error> {
        let Some(layout) = layout else { return self.client_screen_rect(handle).map(origin) };
        let mut ancestor = handle;
        while ancestor != WindowHandle::DESKTOP {
            let node = self.window(ancestor)?;
            if let Some((rect, custom)) = layout.prepared_tile(ancestor).filter(|_| !self.is_fullscreen(ancestor)) {
                let placement = match custom {
                    Some(custom) => self.prepared_window_placement(ancestor, rect, custom)?,
                    None => WindowPlacement { window: ancestor, rect, client: None },
                };
                if ancestor == handle {
                    return Ok(origin(placement.client.unwrap_or_else(|| node.client_bounds_at(rect, &self.menus))));
                }
                let child = self.window(handle)?;
                let outer = self.window_rect_with_move(handle, Some(placement))?;
                let bounds = child.icon_rect.unwrap_or_else(|| child.client_bounds_at(outer, &self.menus));
                return Ok(origin(bounds));
            }
            ancestor = node.parent;
        }
        self.client_screen_rect(handle).map(origin)
    }

    fn prepare_type_change_frame(
        &mut self, handle: WindowHandle, style: u32, visible: bool,
    ) -> Result<WindowGeometry, Error> {
        let window = self.check_window_frame_change(handle, style)?;
        let previous = window.geometry();
        let previous_style = window.frame_style;
        let reframe = previous_style != style;
        let finish_menu = visible && !window.visible && window.icon_rect.is_none() && window.menu_layout_applies_on_show();
        if !reframe && !finish_menu {
            return Ok(previous);
        }
        let window = self.window_mut(handle)?;
        window.frame_style = style;
        if reframe {
            window.pending_menu_layout = None;
        }
        let result = self.with_client_layout_preparation(|user| {
            if finish_menu {
                user.window_mut(handle)?.finish_deferred_menu_layout();
            }
            user.calculate_non_client(handle)?;
            Ok(user.window(handle)?.geometry())
        });
        if let Ok(window) = self.window_mut(handle) {
            window.frame_style = previous_style;
            window.set_geometry(previous);
        }
        result
    }

    /// Attach to a different process's registered window, or replace a popup owner.
    pub fn set_foreign_window_parent(
        &mut self, handle: WindowHandle, owner: crate::SessionDialogOwner, client: Rect,
    ) -> Result<(), Error> {
        let parent = owner.window;
        let session = self.window_session.ok_or(Error::Unsupported)?;
        if parent.process == 0 || parent.id == 0 || parent.process == (session.process)()? {
            return Err(Error::InvalidParameter);
        }
        if client.left > client.right || client.top > client.bottom {
            return Err(Error::InvalidParameter);
        }
        self.reparent_window(handle, ParentDestination::Foreign(crate::SessionParent { window: parent, client }, owner))?;
        Ok(())
    }

    #[inline(never)]
    fn reparent_window(
        &mut self, handle: WindowHandle, destination: ParentDestination,
    ) -> Result<Option<WindowHandle>, Error> {
        self.check_application_window(handle)?;
        self.check_client_layout_change(handle)?;
        let (parent, foreign, adapter) = match destination {
            ParentDestination::Local(parent) => (parent.filter(|parent| *parent != WindowHandle::DESKTOP), None, None),
            ParentDestination::Foreign(parent, adapter) => (None, Some(parent), Some(adapter)),
        };
        let foreign_identity = foreign.map(|parent| parent.window);
        let same_parent = |user: &Self| {
            user.get_parent(handle) == Ok(parent)
                && user.window(handle).is_ok_and(|window| window.session_parent.map(|parent| parent.window) == foreign_identity)
        };
        let window = self.window(handle)?;
        if window.class.is_none() || window.preparing_destroy || window.destroying {
            return Err(Error::InvalidWindow);
        }
        let previous = self.get_parent(handle)?;
        if window.popup && !window.is_child_window() {
            self.check_window_parent_chain(handle, parent)?;
            if let Some(session) = self.window_session {
                let popup = self.session_window(handle)?;
                let owner = match foreign_identity {
                    Some(owner) => Some(owner),
                    None => parent.map(|owner| self.session_window(owner)).transpose()?,
                };
                (session.publish_popup_owner)(popup, owner)?;
            }
            let window = self.window_mut(handle)?;
            window.owner = parent;
            window.session_popup_owner = foreign_identity;
            window.dormant_style_parent = None;
            self.update_modal_parent_adapter(handle, adapter);
            return Ok(previous);
        }
        if same_parent(self) {
            if let Some(parent) = foreign {
                self.update_session_parent_client(handle, parent.window, parent.client)?;
            }
            self.window_mut(handle)?.dormant_style_parent = None;
            return Ok(previous);
        }
        self.check_window_parent_chain(handle, parent)?;
        if parent.is_some_and(|parent| self.window(parent).is_ok_and(|node| node.static_kind.is_some())) {
            return Err(Error::InvalidWindow);
        }
        let zoom = self.zoom.filter(|zoom| zoom.window == handle);
        let previous_zoom = self.visible_fullscreen_window();
        let was_iconic = window.icon_rect.is_some();
        let restore = was_iconic || zoom.is_some();
        let old_origin = origin(self.client_screen_rect(handle)?);
        let descendants = self.snapshot_descendant_origins(handle);
        let screen = match zoom {
            Some(zoom) => zoom.normal,
            None => self.window_rect_with_move(handle, None)?,
        };
        let client = if restore {
            self.prepare_display_client(handle, screen)?
        } else {
            None
        };
        let mut layout = self.tiled_removal(handle)?;
        if let Some(layout) = &mut layout {
            layout.prepare(self)?;
        }
        self.check_window_parent_chain(handle, parent)?;
        let new_parent = parent.unwrap_or(WindowHandle::DESKTOP);
        let origin = origin(self.client_screen_rect(new_parent)?);
        let rect = translate_rect(screen, -i64::from(origin.x), -i64::from(origin.y))?;
        if let Some(session) = self.window_session {
            let child = self.session_window(handle)?;
            let parent = match foreign_identity {
                Some(parent) => Some(parent),
                None => parent.map(|parent| self.session_window(parent)).transpose()?,
            };
            (session.publish_structural_parent)(child, parent)?;
        }
        let old_band = self.icon_band_height();
        let icon_moves = self.release_icon_band_window(handle);
        if zoom.is_some() {
            self.zoom = None;
        }
        let creating = self.window_creation.is_some_and(|request| request.window == handle);
        let window = self.window_mut(handle)?;
        window.parent = new_parent;
        window.session_parent = foreign;
        window.dormant_style_parent = None;
        window.style_metadata &= !WS_CHILD;
        window.replace_rect(rect);
        window.tiled = false;
        window.set_icon_placement(None);
        if restore {
            window.finish_deferred_menu_layout();
            window.client_override = client;
        }
        window.published_child_pointer_bounds = Rect::default();
        window.session_ready = !creating && !window.is_child_window();
        window.session_raise = window.session_ready;
        self.update_modal_parent_adapter(handle, adapter);
        self.raise_in_local_order(handle);
        self.published_top_level = None;
        self.invalidate_cached_dcs(None);
        if let Some(layout) = &mut layout {
            layout.commit(self);
        } else {
            self.invalidate_desktop();
        }
        if (self.icon_band_height() != old_band || zoom.is_some())
            && self.refit_surviving_tiles(layout.as_ref(), None) == Ok(true)
        {
            layout = None;
        }
        let _ = self.sync_session_top_level();
        if let Some(layout) = &layout {
            layout.notify(self);
        }
        if let Some(moves) = icon_moves {
            self.notify_committed_descendant_moves(&moves);
        }
        if zoom.is_some() {
            self.notify_zoom_change(previous_zoom);
        }
        if was_iconic && self.icon_name_window.is_some_and(|label| self.get_window_owner(label) == Ok(Some(handle))) {
            let _ = self.hide_icon_name();
        }
        if was_iconic && self.is_window_content_displayed(handle) {
            self.notify_owned_popups(handle, true);
        }
        if restore && same_parent(self) {
            self.notify_display_size(handle, crate::SIZENORMAL);
            if let Some(position) = self.descendant_move_origin(handle)
                .filter(|_| same_parent(self))
            {
                if position != old_origin {
                    self.notify_point(handle, WM_MOVE, position);
                }
                self.notify_descendant_moves(&descendants, old_origin, position);
            }
        }
        self.release_unavailable_input();
        Ok(previous)
    }

    fn check_window_parent_chain(&self, handle: WindowHandle, mut ancestor: Option<WindowHandle>) -> Result<(), Error> {
        while let Some(candidate) = ancestor {
            if candidate == handle {
                return Err(Error::InvalidParameter);
            }
            let node = self.window(candidate)?;
            if node.preparing_destroy || node.destroying || node.class.is_none() {
                return Err(Error::InvalidWindow);
            }
            ancestor = self.get_parent(candidate)?;
        }
        Ok(())
    }

    pub(crate) fn child_parent(&self, handle: WindowHandle) -> Result<Option<WindowHandle>, Error> {
        let parent = self.window(handle)?.parent;
        Ok((parent != WindowHandle::DESKTOP).then_some(parent))
    }

    pub fn get_window_owner(
        &self,
        handle: WindowHandle,
    ) -> Result<Option<WindowHandle>, Error> {
        Ok(self.window(handle)?.owner)
    }

    /// Return the session identity of a top-level popup's foreign owner.
    pub fn foreign_popup_owner(&self, handle: WindowHandle) -> Result<Option<crate::SessionWindow>, Error> {
        Ok(self.window(handle)?.session_popup_owner)
    }

    pub fn is_child(&self, parent: WindowHandle, child: WindowHandle) -> bool {
        parent != WindowHandle::DESKTOP && self.is_descendant(parent, child)
    }

    pub(crate) fn is_descendant(&self, parent: WindowHandle, mut child: WindowHandle) -> bool {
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
            if self.is_descendant(parent, window.handle) {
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
        replacement: Option<WindowPlacement>,
    ) -> Result<Rect, Error> {
        let position = |window: &Window| match replacement {
            Some(placement) if placement.window == window.handle => placement.rect,
            _ => window.rect,
        };
        let window = self.window(handle)?;
        let rect = position(window);
        let (mut x, mut y) = (0i64, 0i64);
        while handle != WindowHandle::DESKTOP {
            handle = self.window(handle)?.parent;
            let parent = self.window(handle)?;
            let client = match replacement.filter(|placement| placement.window == handle) {
                Some(placement) => placement.client
                    .unwrap_or_else(|| parent.client_bounds_at(placement.rect, &self.menus)),
                None => parent.icon_rect.unwrap_or_else(|| parent.client_bounds_at(parent.rect, &self.menus)),
            };
            x += i64::from(client.left);
            y += i64::from(client.top);
        }
        translate_rect(rect, x, y)
    }

    pub fn get_client_rect(&self, handle: WindowHandle) -> Result<Rect, Error> {
        Ok(self.window(handle)?.client_rect(&self.menus))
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

    /// Current client area in screen coordinates.
    pub fn client_screen_rect(&self, handle: WindowHandle) -> Result<Rect, Error> {
        let bounds = self.get_window_rect(handle)?;
        let window = self.window(handle)?;
        Ok(if window.icon_rect.is_none() {
            window.client_bounds_at(bounds, &self.menus)
        } else {
            bounds
        })
    }

    pub(super) fn set_window_frame(
        &mut self,
        handle: WindowHandle,
        style: u32,
    ) -> Result<(), Error> {
        let node = self.check_window_frame_change(handle, style)?;
        if node.frame_style == style {
            return Ok(());
        }
        let previous_client = node.client_rect(&self.menus);
        let previous_bounds = self.client_screen_rect(handle)?;
        let descendants = self.snapshot_descendant_origins(handle);
        let node = self.window_mut(handle)?;
        let previous_style = core::mem::replace(&mut node.frame_style, style);
        let pending_menu = node.pending_menu_layout.take();
        if let Err(error) = self.calculate_non_client(handle) {
            if let Ok(node) = self.window_mut(handle) {
                node.frame_style = previous_style;
                node.pending_menu_layout = pending_menu;
            }
            return Err(error);
        }
        self.sync_window_frame_state(handle, previous_style, style)?;
        let client = self.get_client_rect(handle)?;
        let committed_origin = self.publish_changed_client_bounds(handle, previous_bounds)?;
        if self.menu_popup.is_some_and(|popup| popup.owner == handle) {
            self.end_menu();
        }
        self.invalidate_desktop();
        if client != previous_client {
            self.notify_point(handle, WM_SIZE, Point::new(client.right, client.bottom));
        }
        self.notify_descendant_moves(&descendants, origin(previous_bounds), committed_origin);
        Ok(())
    }

    #[inline(never)]
    pub(super) fn set_window_frame_visibility(
        &mut self,
        handle: WindowHandle,
        style: u32,
        visibility: (bool, bool),
    ) -> Result<(), Error> {
        let node = self.check_window_frame_change(handle, style)?;
        let (show, enabled) = visibility;
        let changed = node.frame_style ^ style;
        let previous_client = node.client_rect(&self.menus);
        let previous_bounds = self.client_screen_rect(handle)?;
        let descendants = self.snapshot_descendant_origins(handle);
        let node = self.window_mut(handle)?;
        let previous_style = core::mem::replace(&mut node.frame_style, style);
        let previous_client_override = node.client_override;
        let pending_menu = node.pending_menu_layout;
        if changed != 0 {
            node.pending_menu_layout = None;
        }
        let prepare = (|| {
            if changed != 0 {
                self.with_client_layout_preparation(|user| user.calculate_non_client(handle))?;
            }
            let mut layout = self.plan_visibility_layout(handle, show)?;
            if let Some(layout) = &mut layout {
                layout.prepare(self)?;
                self.window_mut(handle)?.visible = show;
                layout.commit(self);
            } else {
                self.update_window_visibility(handle, show)?;
            }
            Ok(layout)
        })();
        let layout = match prepare {
            Ok(layout) => layout,
            Err(error) => {
                if let Ok(node) = self.window_mut(handle) {
                    node.frame_style = previous_style;
                    node.pending_menu_layout = pending_menu;
                    node.client_override = previous_client_override;
                }
                return Err(error);
            }
        };
        self.window_mut(handle)?.enabled = enabled;
        self.release_unavailable_input();
        let _ = self.sync_session_top_level();
        if changed == 0 || !self.is_window(handle) {
            if let Some(layout) = layout {
                layout.notify(self);
            }
            return Ok(());
        }
        self.sync_window_frame_state(handle, previous_style, style)?;
        let client = self.get_client_rect(handle)?;
        let committed_origin = self.publish_changed_client_bounds(handle, previous_bounds)?;
        if self.menu_popup.is_some_and(|popup| popup.owner == handle) {
            self.end_menu();
        }
        self.invalidate_desktop();
        if let Some(layout) = layout {
            layout.notify(self);
        } else {
            if client != previous_client {
                self.notify_point(handle, WM_SIZE, Point::new(client.right, client.bottom));
            }
            self.notify_descendant_moves(&descendants, origin(previous_bounds), committed_origin);
        }
        Ok(())
    }

    fn check_window_frame_change(&self, handle: WindowHandle, style: u32) -> Result<&Window, Error> {
        check_frame_style(style)?;
        self.check_application_window(handle)?;
        self.check_client_layout_change(handle)?;
        let node = self.window(handle)?;
        let changed = node.frame_style ^ style;
        let supported = match node.class {
            Some(ClassHandle::LISTBOX) => changed & !WS_BORDER == 0,
            Some(ClassHandle::EDIT) => changed & !(WS_BORDER | WS_HSCROLL | WS_VSCROLL) == 0,
            Some(class) => self.is_application_class(class) || node.dialog.is_some(),
            None => false,
        };
        if changed != 0 && !supported {
            return Err(Error::Unsupported);
        }
        Ok(node)
    }

    fn sync_window_frame_state(&mut self, handle: WindowHandle, previous_style: u32, style: u32) -> Result<(), Error> {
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
        self.move_window_impl(handle, rect, None)
    }

    /// Move or resize a window and preserve its visible, clean client pixels
    /// where possible on the supplied desktop surface.
    pub fn move_window_on_display(
        &mut self,
        handle: WindowHandle,
        rect: Rect,
        gdi: &mut Gdi<'_>,
        display: DcHandle,
    ) -> Result<(), Error> {
        self.move_window_impl(handle, rect, Some((gdi, display)))
    }

    pub(crate) fn move_window_impl(
        &mut self,
        handle: WindowHandle,
        rect: Rect,
        display: Option<(&mut Gdi<'_>, DcHandle)>,
    ) -> Result<(), Error> {
        self.apply_window_move(handle, rect, display, false)
    }

    fn apply_window_move(
        &mut self,
        handle: WindowHandle,
        rect: Rect,
        display: Option<(&mut Gdi<'_>, DcHandle)>,
        conversion_resize: bool,
    ) -> Result<(), Error> {
        self.check_application_window(handle)?;
        self.check_client_layout_change(handle)?;
        if self.window(handle)?.tiled {
            return Err(Error::Unsupported);
        }
        check_rect(rect)?;
        if self.zoom.is_some_and(|zoom| zoom.window == handle) || self.is_iconic(handle) {
            self.validate_window_move(handle, rect)?;
            if let Some(zoom) = self.zoom.as_mut().filter(|zoom| zoom.window == handle) {
                zoom.normal = rect;
            } else {
                self.window_mut(handle)?.replace_rect(rect);
            }
            return Ok(());
        }
        self.window_rect_with_move(handle, Some(WindowPlacement { window: handle, rect, client: None }))?;
        let previous_client = self.get_client_rect(handle)?;
        let node = self.window(handle)?;
        if node.rect == rect && !conversion_resize {
            return Ok(());
        }
        let previous_origin = origin(self.client_screen_rect(handle)?);
        let hidden_client_origin = (conversion_resize && !node.visible).then_some(previous_origin);
        let descendants = self.snapshot_descendant_origins(handle);
        let node = self.window_mut(handle)?;
        let previous = node.geometry();
        node.replace_rect(rect);
        if let Err(error) = self.calculate_non_client(handle) {
            if let Ok(node) = self.window_mut(handle) {
                node.set_geometry(previous);
            }
            return Err(error);
        }
        if !self.window(handle)?.is_child_window() || self.has_session_geometry() {
            let _ = self.sync_session_top_level();
        }
        let client = self.get_client_rect(handle)?;
        let committed_origin = origin(self.client_screen_rect(handle)?);
        if self.window(handle)?.icon_rect.is_none() {
            if self.menu_popup.is_some_and(|popup| popup.owner == handle) {
                self.end_menu();
            }
            if let Some((gdi, dc)) = display.filter(|_| self.window(handle).is_ok_and(|node| node.rect == rect)) {
                self.preserve_moved_client(handle, previous, gdi, dc)?;
                self.refresh_display_dcs(None, gdi, dc)?;
            } else {
                self.invalidate_desktop();
            }
            if let Some(old_origin) = hidden_client_origin {
                let new_origin = origin(self.client_screen_rect(handle)?);
                if new_origin != old_origin {
                    self.notify_point(handle, WM_MOVE, new_origin);
                }
                self.notify_point(handle, WM_SIZE, Point::new(client.right, client.bottom));
            } else if !conversion_resize {
                if origin(previous.rect) != origin(rect) {
                    self.notify_point(handle, WM_MOVE, origin(rect));
                }
                if previous_client != client {
                    self.notify_point(handle, WM_SIZE, Point::new(client.right, client.bottom));
                }
            }
        }
        self.notify_descendant_moves(&descendants, previous_origin, committed_origin);
        Ok(())
    }

    #[inline(never)]
    fn preserve_moved_client(
        &mut self,
        handle: WindowHandle,
        previous: WindowGeometry,
        gdi: &mut Gdi<'_>,
        display: DcHandle,
    ) -> Result<(), Error> {
        let node = self.window_mut(handle)?;
        let current = node.geometry();
        // Inspect the old visible area using damage recorded by WM_NCCALCSIZE.
        // No callback observes this temporary geometry.
        node.set_geometry(previous);
        let source = self.capture_client_pixels(handle, display);
        self.window_mut(handle)?.set_geometry(current);
        if self.convert_window == Some(handle) {
            self.invalidate_moved_conversion_window(handle, previous.rect, current.rect, display)?;
        } else {
            self.invalidate_desktop();
        }
        if let Ok(mut source) = source {
            let _ = self.preserve_client_pixels(handle, &mut source, gdi, display, None);
        }
        Ok(())
    }

    pub(crate) fn validate_window_move(
        &self,
        handle: WindowHandle,
        rect: Rect,
    ) -> Result<(), Error> {
        self.validate_placement(WindowPlacement { window: handle, rect, client: None })
    }

    pub(crate) fn validate_icon_placement(&self, window: WindowHandle, icon: Rect) -> Result<(), Error> {
        self.validate_placement(WindowPlacement { window, rect: icon, client: Some(icon) })
    }

    pub(crate) fn validate_prepared_client(
        &self, handle: WindowHandle, rect: Rect, custom: Option<Rect>,
    ) -> Result<(), Error> {
        self.validate_placement(self.prepared_window_placement(handle, rect, custom)?)
    }

    fn prepared_window_placement(
        &self, handle: WindowHandle, rect: Rect, custom: Option<Rect>,
    ) -> Result<WindowPlacement, Error> {
        let node = self.window(handle)?;
        let client = if custom.is_none() {
            node.default_display_client_bounds_at(rect, &self.menus)
        } else {
            node.client_bounds_with_override(rect, custom, &self.menus)
        };
        Ok(WindowPlacement { window: handle, rect, client: Some(client) })
    }

    fn validate_placement(&self, placement: WindowPlacement) -> Result<(), Error> {
        let handle = placement.window;
        for window in self.windows.iter().flatten() {
            if window.handle == handle || self.is_descendant(handle, window.handle) {
                self.window_rect_with_move(window.handle, Some(placement))?;
            }
        }
        Ok(())
    }

    pub fn show_window(&mut self, handle: WindowHandle, show: bool) -> Result<bool, Error> {
        self.check_application_window(handle)?;
        if self.preparing_client_layout {
            self.check_client_layout_change(handle)?;
        }
        let previous_zoom = self.visible_fullscreen_window();
        let mut layout = self.plan_visibility_layout(handle, show)?;
        if let Some(layout) = &mut layout {
            layout.prepare(self)?;
            layout.commit(self);
        }
        let previous = self.set_window_visibility(handle, show, previous_zoom)?;
        if let Some(layout) = &layout {
            layout.notify(self);
        }
        Ok(previous)
    }

    fn plan_visibility_layout(&self, handle: WindowHandle, show: bool) -> Result<Option<crate::tiling::Layout>, Error> {
        let node = self.window(handle)?;
        if !node.tiled || node.icon_rect.is_some() || show == node.visible {
            return Ok(None);
        }
        if show {
            self.tiled_insertion(handle, crate::TileColumn::Rightmost).map(Some)
        } else {
            self.tiled_removal(handle)
        }
    }

    pub(crate) fn notify_before_visibility_change(&mut self, handle: WindowHandle, show: bool) -> Result<bool, Error> {
        let node = self.window_mut(handle)?;
        if node.notifying_visibility {
            return Ok(false);
        }
        node.notifying_visibility = true;
        self.notify(handle, WM_SHOWWINDOW, u32::from(show));
        let Ok(node) = self.window_mut(handle) else {
            return Ok(false);
        };
        node.notifying_visibility = false;
        Ok(!node.destroying)
    }

    fn set_window_visibility(
        &mut self,
        handle: WindowHandle,
        show: bool,
        previous_zoom: Option<WindowHandle>,
    ) -> Result<bool, Error> {
        let node = self.window(handle)?;
        if node.popup && node.visible && !show && !self.notify_before_visibility_change(handle, false)? {
            return Ok(true);
        }
        let previous = self.update_window_visibility(handle, show)?;
        self.notify_window_visibility(handle, show, previous, previous_zoom);
        Ok(previous)
    }

    pub(crate) fn update_window_visibility(
        &mut self,
        handle: WindowHandle,
        show: bool,
    ) -> Result<bool, Error> {
        let node = self.window(handle)?;
        let previous = node.visible;
        if show == previous {
            return Ok(previous);
        }
        if show && node.icon_rect.is_none() && node.menu_layout_applies_on_show() {
            self.commit_menu_layout(handle, None)?;
        }
        let node = self.window(handle)?;
        let popup = node.popup.then(|| self.get_window_rect(handle)).transpose()?;
        self.window_mut(handle)?.visible = show;
        if let Some(bounds) = popup {
            self.invalidate_exposed(bounds);
        } else {
            self.invalidate_desktop();
        }
        Ok(previous)
    }

    pub(crate) fn notify_window_visibility(
        &mut self,
        handle: WindowHandle,
        show: bool,
        previous: bool,
        previous_zoom: Option<WindowHandle>,
    ) {
        let zoom_changed = previous_zoom != self.visible_fullscreen_window();
        if show != previous || zoom_changed {
            let _ = self.sync_session_top_level();
            self.release_unavailable_input();
        }
        if zoom_changed {
            self.notify_zoom_change(previous_zoom);
        }
        if show != previous {
            if let Ok(node) = self.window(handle) {
                if node.visible == show && !node.destroying {
                    let message = if node.popup { WM_SETVISIBLE } else { WM_SHOWWINDOW };
                    let notify_owned = !show || !node.popup;
                    self.notify(handle, message, u32::from(show));
                    if notify_owned {
                        self.notify_owned_popups(handle, show);
                    }
                }
            }
        }
    }

    pub(crate) fn notify_owned_popups(&mut self, owner: WindowHandle, show: bool) {
        if self.icon_name_window.is_some_and(|label| {
            self.window(label).is_ok_and(|window| window.owner == Some(owner))
        }) && (!show || !self.is_iconic(owner)) {
            let _ = self.hide_icon_name();
        }
        if let Some((session, identity)) = self.window_session.zip(
            self.window(owner).ok().filter(|node| {
                !node.destroying && (node.visible && node.icon_rect.is_none()) == show
            }).and_then(|node| node.session_window),
        ) {
            let _ = (session.notify_popup_owner_visibility)(identity, show);
        }
        let reason = if show { SW_PARENTOPENING } else { SW_PARENTCLOSING };
        for popup in self.order.into_iter().flatten().rev() {
            if !self.window(owner).is_ok_and(|node| {
                !node.destroying && (node.visible && node.icon_rect.is_none()) == show
            }) {
                break;
            }
            if self.window(popup).is_ok_and(|node| {
                node.popup && node.owner == Some(owner) && !node.destroying && node.visible != show
            }) {
                let _ = self.send_message(popup, WM_SHOWWINDOW, u32::from(show), reason);
            }
        }
    }

    /// Deliver the same owner visibility message used by locally owned popups.
    pub fn notify_foreign_popup_owner(&mut self, popup: WindowHandle, owner: crate::SessionWindow, show: bool) {
        if self.window(popup).is_ok_and(|node| {
            node.popup && node.session_popup_owner == Some(owner) && !node.destroying && node.visible != show
        }) {
            let reason = if show { SW_PARENTOPENING } else { SW_PARENTCLOSING };
            let _ = self.send_message(popup, WM_SHOWWINDOW, u32::from(show), reason);
        }
    }

    pub fn enable_window(
        &mut self,
        handle: WindowHandle,
        enable: bool,
    ) -> Result<bool, Error> {
        self.enable_window_with_display(handle, enable, None)
    }

    pub fn enable_listbox_on_display(
        &mut self, handle: WindowHandle, enable: bool, gdi: &mut dcpu32_gdi::Gdi<'_>, dc: dcpu32_gdi::DcHandle,
    ) -> Result<bool, Error> {
        if self.window(handle)?.class != Some(ClassHandle::LISTBOX) {
            return Err(Error::InvalidClass);
        }
        self.enable_window_with_display(handle, enable, Some((gdi, dc)))
    }

    fn enable_window_with_display(
        &mut self,
        handle: WindowHandle,
        enable: bool,
        display: Option<(&mut dcpu32_gdi::Gdi<'_>, dcpu32_gdi::DcHandle)>,
    ) -> Result<bool, Error> {
        self.check_application_window(handle)?;
        let previous = core::mem::replace(&mut self.window_mut(handle)?.enabled, enable);
        if enable != previous {
            self.release_unavailable_input();
            if let Some((gdi, dc)) = display {
                if self.is_window(handle) {
                    self.invalidate_rect(handle, None, true)?;
                    let _ = self.send_local_message(
                        Message::window(handle, WM_ENABLE, u32::from(enable), 0), Some((gdi, dc)),
                    );
                    self.update_listbox_on_display(handle, gdi, dc);
                }
            } else {
                self.notify(handle, WM_ENABLE, u32::from(enable));
                if self.is_window(handle) {
                    self.invalidate_rect(handle, None, true)?;
                }
            }
            if self.is_window(handle) {
                if self.has_session_geometry() {
                    let _ = self.sync_session_top_level();
                }
            }
        }
        Ok(previous)
    }

    /// Check the window's visibility through its parent chain. Covering it
    /// with a fullscreen window does not change its visibility.
    pub fn is_window_visible(&self, handle: WindowHandle) -> bool {
        self.window_visible(handle, false, None, None)
    }

    pub(crate) fn is_window_displayed(&self, handle: WindowHandle) -> bool {
        self.window_visible(handle, true, None, self.visible_fullscreen_window())
    }

    pub(crate) fn is_window_content_displayed(&self, handle: WindowHandle) -> bool {
        self.window_visible(handle, false, None, self.visible_fullscreen_window())
    }

    fn window_visible(
        &self,
        handle: WindowHandle,
        allow_iconic: bool,
        initializing_dialog: Option<WindowHandle>,
        fullscreen: Option<WindowHandle>,
    ) -> bool {
        self.ancestry_all(handle, |window| {
            (window.visible || Some(window.handle) == initializing_dialog)
                && !window.destroying
                && (!window.is_iconic() || allow_iconic && window.handle == handle)
                && (window.is_child_window()
                    || window.class.is_none()
                    || window.popup
                    || fullscreen.is_none_or(|fullscreen| window.handle == fullscreen))
        })
    }

    /// Read this window's enabled flag.
    pub fn is_window_enabled(&self, handle: WindowHandle) -> bool {
        self.window(handle).is_ok_and(|window| window.enabled)
    }

    pub(crate) fn is_input_enabled(&self, handle: WindowHandle) -> bool {
        let mut child = None;
        self.ancestry_all(handle, |window| {
            let enabled = window.enabled || child.is_some_and(|child| self.modal_accepts_input(child));
            child = Some(window.handle);
            enabled && !window.destroying
        })
    }

    fn ancestry_all(&self, mut handle: WindowHandle, mut test: impl FnMut(&Window) -> bool) -> bool {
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
        self.raise_window(handle)?;
        let _ = self.sync_session_top_level();
        Ok(())
    }

    /// Stage the new order so a display transition can publish its completed geometry.
    pub(crate) fn raise_window(&mut self, handle: WindowHandle) -> Result<(), Error> {
        self.check_application_window(handle)?;
        let window = self.window(handle)?;
        if !window.preparing_destroy && !window.destroying
            && (window.session_parent.is_some() || window.parent != WindowHandle::DESKTOP)
        {
            if let (Some(session), Some(identity)) = (self.window_session, window.session_window) {
                (session.raise_child)(identity)?;
            }
        }
        self.raise_in_local_order(handle);
        self.invalidate_desktop();
        let window = self.window_mut(handle)?;
        if window.session_ready && !window.preparing_destroy && !window.destroying {
            window.session_raise = true;
            self.published_top_level = None;
        }
        Ok(())
    }

    fn raise_in_local_order(&mut self, handle: WindowHandle) {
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
    }

    fn z_order_insertion(&self, above_icons: bool) -> usize {
        self.order
            .iter()
            .position(|entry| match entry {
                None => true,
                Some(window) => {
                    self.tracked_popup_window(*window).is_some()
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

    // USER.54 and USER.416 enter the same OEM walk with different descent flags.
    fn enumeration_roots(&self, include: impl Fn(&Window) -> bool) -> ([WindowHandle; MAX_WINDOWS], usize) {
        let mut pending = [WindowHandle::DESKTOP; MAX_WINDOWS];
        let mut count = 0;
        for group in TopLevelGroup::ENUM_ORDER.into_iter().rev() {
            for root in self.children(WindowHandle::DESKTOP) {
                if self.window(root).is_ok_and(|window| !window.is_layout_tile() && window.top_level_group(self.is_window_visible(root)) == group && include(window)) {
                    pending[count] = root;
                    count += 1;
                }
            }
        }
        for tile in self.ordered_tiles().rev().filter(|tile| include(tile)) {
            pending[count] = tile.handle;
            count += 1;
        }
        (pending, count)
    }

    /// USER.416 checks the desktop, then each sibling chain including its descendants.
    pub(crate) fn paint_window_order(&self) -> impl Iterator<Item = WindowHandle> + '_ {
        let (mut pending, mut count) = self.enumeration_roots(|_| true);
        core::iter::once(WindowHandle::DESKTOP).chain(core::iter::from_fn(move || {
            count = count.checked_sub(1)?;
            let handle = pending[count];
            for child in self.children(handle) {
                pending[count] = child;
                count += 1;
            }
            Some(handle)
        }))
    }

    fn top_level_windows(&self) -> impl Iterator<Item = &Window> + '_ {
        self.children(WindowHandle::DESKTOP)
            .rev()
            .filter_map(|handle| {
                self.window(handle)
                    .ok()
                    .filter(|window| self.enumerable_top_level(window))
            })
    }

    fn enumerable_top_level(&self, window: &Window) -> bool {
        !window.destroying && !window.is_child_window() && (window.class.is_some()
            || self.tracked_popup_window(window.handle).is_some() || self.menu_popup.is_some_and(|popup| popup.window == window.handle))
    }

    /// Visit the initial top-level windows in tile and sibling order.
    pub fn enum_windows(
        &mut self,
        parameter: i32,
        mut visit: impl FnMut(&mut Self, WindowHandle, i32) -> bool,
    ) -> bool {
        let (roots, count) = self.enumeration_roots(|window| self.enumerable_top_level(window));
        for &handle in roots[..count].iter().rev() {
            if self.window(handle).is_ok_and(|window| !window.destroying)
                && !visit(self, handle, parameter)
            {
                return false;
            }
        }
        true
    }

    fn top_level_snapshot(&self, include: impl Fn(&Window) -> bool) -> TopLevelSnapshot {
        let mut snapshot = [None; MAX_WINDOWS];
        let mut next = snapshot.iter_mut();
        for group in TopLevelGroup::ENUM_ORDER {
            for window in self.top_level_windows().filter(|window| {
                include(window) && window.top_level_group(self.is_window_visible(window.handle)) == group
            }) {
                *next.next().unwrap() = Some((window.handle, group));
            }
        }
        snapshot
    }

    /// Registered application children in front-to-back order.
    pub fn direct_child_windows(&self, parent: WindowHandle) -> Result<[Option<WindowHandle>; MAX_WINDOWS], Error> {
        self.window(parent)?;
        let mut result = [None; MAX_WINDOWS];
        let children = self.children(parent).rev().filter(|&child| self.window(child)
            .is_ok_and(|window| !window.popup && window.session_parent.is_none()
                && window.class.is_some() && !window.destroying));
        for (slot, child) in result.iter_mut().zip(children) {
            *slot = Some(child);
        }
        Ok(result)
    }

    /// Enumerate child windows and their descendants in depth-first order.
    pub fn enum_child_windows(
        &mut self,
        parent: WindowHandle,
        parameter: i32,
        mut visit: impl FnMut(&mut Self, WindowHandle, i32) -> bool,
    ) -> Result<bool, Error> {
        self.window(parent)?;
        Ok(self.visit_children(parent, parameter, &mut visit))
    }

    fn visit_children(
        &mut self,
        parent: WindowHandle,
        parameter: i32,
        visit: &mut impl FnMut(&mut Self, WindowHandle, i32) -> bool,
    ) -> bool {
        let mut pending = self.order.into_iter().rev().flatten();
        while let Some(child) = pending.next() {
            if !self.window(child).is_ok_and(|window| {
                window.parent == parent && window.session_parent.is_none()
                    && !window.popup && window.class.is_some() && !window.destroying
            }) {
                continue;
            }
            // Save the current sibling chain before the callback can reorder or remove windows.
            pending = self.order.into_iter().rev().flatten();
            pending.find(|&handle| handle == child);
            if !visit(self, child, parameter) || !self.visit_children(child, parameter, visit) {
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
        self.find_window_by_class(class_name.map(ClassSelector::Name), title)
    }

    pub fn find_window_by_class(
        &self,
        selector: Option<ClassSelector<'_>>,
        title: Option<&[u8]>,
    ) -> Option<WindowHandle> {
        let mut integer = [0; crate::INTEGER_ATOM_NAME_BYTES];
        let class = match selector.map(|selector| selector.lookup_name(&mut integer)).transpose().ok()?.flatten() {
            None => None,
            Some(name) => {
                let class = self.class_by_name(name);
                // FindAtom returns an integer atom even without a registered class.
                let integer = name.strip_prefix(b"#")
                    .is_some_and(|digits| digits.iter().all(u8::is_ascii_digit));
                if class.is_none() && (integer || name.contains(&0) || self.has_property_atom(name)) {
                    return None;
                }
                class
            }
        };
        let (roots, count) = self.enumeration_roots(|window| {
            self.enumerable_top_level(window) && class.is_none_or(|class| {
                window.class.or_else(|| self.system_window_class(window.handle)) == Some(class)
            })
        });
        roots[..count].iter().rev().copied()
            .find(|&window| {
                title.is_none_or(|title| {
                    self.get_window_text(window).is_ok_and(|text| self.find_window_caption_matches(text, title))
                })
            })
    }

    pub fn any_popup(&self) -> bool {
        self.top_level_windows().any(|window| {
            window.top_level_group(self.is_window_visible(window.handle)) == TopLevelGroup::Popup
        })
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
                self.icon_name_window != Some(child) && self.window(child)
                    .is_ok_and(|window| !window.is_input_transparent()
                        && window.session_parent.is_none_or(|parent| parent.client.contains(point)))
                    && self.is_window_displayed(child)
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

    /// Ask the supplied window tree to resolve a screen point through WM_NCHITTEST.
    pub fn query_window_from_point_in(&mut self, root: WindowHandle, point: Point) -> Option<WindowHandle> {
        self.query_session_window_from_point_in(root, point, true)
    }

    /// A process blocked by session modality still contributes its outer hit area.
    pub fn query_session_window_from_point_in(
        &mut self,
        root: WindowHandle,
        point: Point,
        process_accepts_input: bool,
    ) -> Option<WindowHandle> {
        if !self.get_window_rect(WindowHandle::DESKTOP).ok()?.contains(point) {
            return None;
        }
        let order = self.order;
        self.mouse_hit_window(root, point, self.timer_now_us, &order, process_accepts_input)
            .map(|(window, _)| window)
    }

    pub(crate) fn mouse_hit_at(
        &mut self,
        point: Point,
        time_us: u64,
    ) -> Option<(WindowHandle, i32)> {
        self.mouse_hit_at_root(WindowHandle::DESKTOP, point, time_us)
    }

    pub(crate) fn mouse_hit_at_root(
        &mut self, root: WindowHandle, point: Point, time_us: u64,
    ) -> Option<(WindowHandle, i32)> {
        let order = self.order;
        self.mouse_hit_window(root, point, time_us, &order, true)
    }

    pub(crate) fn mouse_hit_at_session_target(
        &mut self, target: WindowHandle, subtree: bool, point: Point, time_us: u64,
    ) -> Option<(WindowHandle, i32)> {
        let order = if subtree || self.window(target).ok()?.is_child_window() { self.order } else { [None; MAX_WINDOWS] };
        self.mouse_hit_window(target, point, time_us, &order, true)
    }

    fn mouse_hit_window(
        &mut self,
        handle: WindowHandle,
        point: Point,
        time_us: u64,
        order: &[Option<WindowHandle>; MAX_WINDOWS],
        process_accepts_input: bool,
    ) -> Option<(WindowHandle, i32)> {
        let node = self.window(handle).ok()?;
        if node.destroying
            || self.icon_name_window == Some(handle)
            || node.session_parent.is_some_and(|parent| !parent.client.contains(point))
            || !self.is_window_displayed(handle)
            || !self.get_window_rect(handle).ok()?.contains(point)
        {
            return None;
        }
        let blocks_when_disabled = !node.is_child_window() || node.popup;
        if !process_accepts_input {
            return blocks_when_disabled.then_some((handle, crate::HTERROR));
        }
        let modal_branch = if handle != WindowHandle::DESKTOP && !self.system_modal_allows(handle) {
            let modal = self.system_modal?;
            if !self.modal_accepts_input(modal) || !self.is_child(handle, modal) {
                return blocks_when_disabled.then_some((handle, crate::HTERROR));
            }
            // A running child dialog can receive input through its disabled ancestors.
            Some(modal)
        } else {
            None
        };
        let input_enabled = self.is_input_enabled(handle);
        let framed = node.frame_style != 0;
        if (!input_enabled || !self.is_iconic(handle)) && self.client_screen_rect(handle).ok()?.contains(point) {
            for child in order.iter().rev().copied().flatten() {
                if self.window(child).is_ok_and(|node| node.parent == handle)
                    && (input_enabled || self.modal_accepts_input(child))
                    && modal_branch.is_none_or(|modal| child == modal || self.is_child(child, modal))
                {
                    if let Some(hit) = self.mouse_hit_window(child, point, time_us, order, true) {
                        return Some(hit);
                    }
                }
            }
        }
        if !input_enabled {
            // A disabled child is transparent. A disabled top-level window
            // still occupies its hit area.
            return blocks_when_disabled.then_some((handle, crate::HTERROR));
        }
        if !self.system_modal_allows(handle) {
            return blocks_when_disabled.then_some((handle, crate::HTERROR));
        }
        let mut hit = Message::window(handle, crate::WM_NCHITTEST, 0, 0);
        hit.screen_point = point;
        hit.set_timestamp(time_us);
        let result = self.dispatch_message(hit).ok()?;
        if result == crate::HTTRANSPARENT || !self.is_window_displayed(handle) {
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
        let Ok(client) = self.client_screen_rect(handle) else {
            return crate::HTNOWHERE;
        };
        // USER.351 classifies the lower band before testing the right edge.
        if point.y >= client.top {
            if point.y >= client.bottom {
                if node.frame_style & WS_HSCROLL == 0 {
                    return crate::HTNOWHERE;
                }
                return if point.x >= client.right { crate::HTGROWBOX } else { crate::HTHSCROLL };
            }
            if point.x >= client.right && node.frame_style & WS_VSCROLL != 0 {
                return crate::HTVSCROLL;
            }
            return if point.x >= client.left { crate::HTCLIENT } else { crate::HTNOWHERE };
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
            .map_or_else(|| self.caption_name(window).as_bytes(), |edit| edit.text.as_bytes()))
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
        self.replace_owned_caption(handle, Name::new(title)?)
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
        self.change_focus(handle, true).map(|(previous, _)| previous)
    }

    /// Change keyboard focus and return the owner displaced by this exchange.
    pub fn set_session_focus(
        &mut self,
        handle: Option<WindowHandle>,
    ) -> Result<Option<crate::SessionWindow>, Error> {
        self.window_session.ok_or(Error::Unsupported)?;
        self.change_focus(handle, true).map(|(_, previous)| previous)
    }

    pub(crate) fn restore_focus(&mut self, handle: WindowHandle) -> Result<(), Error> {
        self.change_focus(Some(handle), false).map(|_| ())
    }

    fn change_focus(
        &mut self,
        handle: Option<WindowHandle>,
        activate: bool,
    ) -> Result<(Option<WindowHandle>, Option<crate::SessionWindow>), Error> {
        self.check_focus_target(handle)?;
        let previous = self.focus;
        if let Some(losing) = previous.filter(|&old| Some(old) != handle && Some(old) != self.losing_focus) {
            let revision = self.focus_revision;
            let enclosing = self.losing_focus.replace(losing);
            self.notify(losing, WM_KILLFOCUS, raw_handle(handle));
            self.losing_focus = enclosing;
            if self.focus_revision != revision {
                return Ok((previous, None));
            }
            self.check_focus_target(handle)?;
        }
        let revision = self.focus_revision;
        let prior_caption = self.active.and_then(|window| {
            self.window(window).ok().map(|node| (window, node.non_client_active))
        });
        let activation = if activate && previous != handle {
            match handle {
                Some(target) => self.prepare_focus_activation(target)?,
                None => None,
            }
        } else {
            None
        };
        if self.focus_revision != revision {
            return Ok((previous, None));
        }
        let previous_owner = match self.publish_focus(handle, previous) {
            Ok(owner) => owner,
            Err(error) => {
                if let Some((window, highlighted)) = prior_caption.filter(|_| activation.is_some()) {
                    self.set_non_client_active(window, highlighted);
                }
                return Err(error);
            }
        };
        if previous != handle {
            self.focus = handle;
            self.focus_revision = self.focus_revision.wrapping_add(1);
            if let Some(handle) = handle {
                let revision = self.focus_revision;
                if let Some(top_level) = activation {
                    self.finish_activation(top_level, revision);
                }
                if self.focus_revision == revision {
                    self.notify(handle, WM_SETFOCUS, raw_handle(previous));
                }
            }
        }
        Ok((previous, previous_owner))
    }

    fn publish_focus(
        &mut self,
        target: Option<WindowHandle>,
        previous: Option<WindowHandle>,
    ) -> Result<Option<crate::SessionWindow>, Error> {
        self.check_focus_target(target)?;
        let Some(session) = self.window_session else {
            return Ok(None);
        };
        if let Some(target) = target {
            // Reasserting local focus can give it back to this session client.
            return (session.update_focus)(self.session_window(target)?, true);
        }
        if let Some(identity) = previous.and_then(|window| self.window(window).ok()?.session_window) {
            return (session.update_focus)(identity, false);
        }
        Ok(None)
    }

    fn prepare_focus_activation(&mut self, target: WindowHandle) -> Result<Option<WindowHandle>, Error> {
        let mut top_level = target;
        while let Some(parent) = self.child_parent(top_level)? {
            top_level = parent;
        }
        let previous = self.active;
        // A dialog can assign focus during initialization before it can activate.
        if previous == Some(top_level) || self.window(top_level)?.session_parent.is_some()
            || self.check_input_target(Some(top_level)).is_err()
        {
            return Ok(None);
        }
        Ok(self.allow_deactivation(Some(top_level), false)?.then_some(top_level))
    }

    fn allow_deactivation(&mut self, next: Option<WindowHandle>, forced: bool) -> Result<bool, Error> {
        let previous = self.active;
        let other = raw_handle(next) as i32;
        let Some(old) = previous.filter(|&old| Some(old) != self.deactivating_for_focus) else {
            return Ok(true);
        };
        let enclosing = self.deactivating_for_focus.replace(old);
        let revision = self.focus_revision;
        let response = self.send_message(old, crate::WM_NCACTIVATE, 0, other);
        if response.is_ok_and(|value| forced || value != 0) && self.active == previous && self.focus_revision == revision {
            let _ = self.send_message(old, WM_ACTIVATE, 0, other);
        }
        self.deactivating_for_focus = enclosing;
        let accepted = response? != 0 || forced;
        Ok(accepted && self.active == previous && self.focus_revision == revision)
    }

    fn replace_active_window(&mut self, next: Option<WindowHandle>) -> Option<WindowHandle> {
        self.previous_active = core::mem::replace(&mut self.active, next);
        self.previous_active
    }

    fn finish_activation(&mut self, top_level: WindowHandle, revision: u32) {
        let previous = self.replace_active_window(Some(top_level));
        let other = raw_handle(previous) as i32;
        let _ = self.send_message(top_level, crate::WM_NCACTIVATE, 1, other);
        if self.active == Some(top_level) && self.focus_revision == revision {
            let _ = self.send_message(top_level, WM_ACTIVATE, 1, other);
        }
    }

    /// USER.415, the per-window callback during an application activation change.
    /// The caller enumerates top-level windows and supplies both session process IDs.
    pub fn notify_app_activation(
        &mut self, window: WindowHandle, previous_process: u32, active_process: u32,
    ) -> Result<bool, Error> {
        let active = self.session_window(window)?.process == active_process;
        let other = if active { previous_process } else { active_process };
        self.send_message(window, crate::WM_ACTIVATEAPP, u32::from(active), other as i32)?;
        Ok(true)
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
            if self.window(handle)?.is_child_window() {
                return Err(Error::InvalidWindow);
            }
        }
        let previous = self.active;
        if previous != handle && self.allow_deactivation(handle, false)? {
            self.check_input_target(handle)?;
            self.replace_active_window(handle);
            if let Some(handle) = handle.filter(|handle| Some(*handle) == self.active) {
                if transfer_modality {
                    self.activate_system_modal(handle)?;
                }
                if self.active == Some(handle) {
                    let other = raw_handle(previous) as i32;
                    let _ = self.send_message(handle, crate::WM_NCACTIVATE, 1, other);
                    if self.active == Some(handle) {
                        let _ = self.send_message(handle, WM_ACTIVATE, 1, other);
                    }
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
        self.set_capture_mode(Some(handle), 2)
    }

    /// USER.358 stores the input routing mode together with the capture owner.
    pub fn set_capture_mode(
        &mut self, window: Option<WindowHandle>, mode: u32,
    ) -> Result<Option<WindowHandle>, Error> {
        match window {
            Some(handle) => self.capture_window(handle, mode, false).map(|(previous, _)| previous),
            None => Ok(self.release_capture_with_mode(mode)),
        }
    }

    /// USER SetCapture with a session identity for the previous owner.
    pub fn set_session_capture(&mut self, handle: WindowHandle) -> Result<Option<crate::SessionWindow>, Error> {
        self.window_session.ok_or(Error::Unsupported)?;
        self.capture_window(handle, 2, false).map(|(_, previous)| previous)
    }

    pub(crate) fn capture_window(
        &mut self,
        handle: WindowHandle,
        mode: u32,
        allow_iconic: bool,
    ) -> Result<(Option<WindowHandle>, Option<crate::SessionWindow>), Error> {
        self.check_input_target_kind(Some(handle), allow_iconic, None)?;
        if !self.system_modal_allows(handle) {
            return Err(Error::InvalidWindow);
        }
        let previous_owner = self.publish_capture(handle)?;
        self.capture_mode = mode;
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
        Ok((previous, previous_owner))
    }

    pub(crate) fn publish_capture(&mut self, handle: WindowHandle) -> Result<Option<crate::SessionWindow>, Error> {
        if let Some(session) = self.window_session {
            return (session.update_capture)(self.session_window(handle)?, true);
        }
        Ok(None)
    }

    pub fn release_capture(&mut self) -> Option<WindowHandle> {
        self.release_capture_with_mode(0)
    }

    fn release_capture_with_mode(&mut self, mode: u32) -> Option<WindowHandle> {
        if let Some((session, identity)) = self.window_session.zip(
            self.capture.and_then(|handle| self.window(handle).ok()?.session_window),
        ) {
            let _ = (session.update_capture)(identity, false);
        }
        self.clear_local_capture(mode)
    }

    pub(crate) fn tracking_owns_capture(&mut self, handle: WindowHandle) -> Result<bool, Error> {
        if self.capture != Some(handle) {
            return Ok(false);
        }
        if let Some(session) = self.window_session {
            let expected = self.session_window(handle)?;
            if (session.capture_owner)()? != Some(expected) {
                self.clear_local_capture(0);
                return Ok(false);
            }
        }
        Ok(true)
    }

    pub(crate) fn release_tracking_capture(&mut self, handle: WindowHandle) -> Result<bool, Error> {
        if self.capture != Some(handle) {
            return Ok(false);
        }
        let released = if let Some(session) = self.window_session {
            let identity = self.session_window(handle)?;
            (session.update_capture)(identity, false)? == Some(identity)
        } else {
            true
        };
        self.clear_local_capture(0);
        Ok(released)
    }

    fn clear_local_capture(&mut self, mode: u32) -> Option<WindowHandle> {
        self.capture_mode = mode;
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
        self.check_input_target_kind(handle, false, None)
    }

    pub(crate) fn check_focus_target(&self, handle: Option<WindowHandle>) -> Result<(), Error> {
        self.check_input_target_kind(handle, false, self.initializing_dialog)?;
        if handle.is_some_and(|window| !self.system_modal_allows(window)) {
            return Err(Error::InvalidWindow);
        }
        Ok(())
    }

    fn check_input_target_kind(
        &self,
        handle: Option<WindowHandle>,
        allow_iconic: bool,
        initializing_dialog: Option<WindowHandle>,
    ) -> Result<(), Error> {
        if let Some(handle) = handle {
            self.check_application_window(handle)?;
            if self.window(handle)?.is_input_transparent()
                || !self.window_visible(
                    handle, allow_iconic, initializing_dialog, self.visible_fullscreen_window(),
                )
                || !self.is_input_enabled(handle)
            {
                return Err(Error::InvalidWindow);
            }
        }
        Ok(())
    }

    fn activation_after_destroy(&self, destroyed: WindowHandle) -> Option<WindowHandle> {
        let mut window = destroyed;
        while let Some(owner) = self.get_window_owner(window).ok().flatten() {
            if let Some(peer) = self.top_level_windows()
                .skip_while(|node| node.handle != window).skip(1)
                .find(|node| node.owner == Some(owner) && self.activation_eligible(node.handle))
            {
                return Some(peer.handle);
            }
            window = owner;
        }
        self.next_activation_candidate(Some(window))
            .or_else(|| (window != destroyed && self.activation_eligible(window)).then_some(window))
    }

    fn activation_eligible(&self, window: WindowHandle) -> bool {
        self.check_input_target(Some(window)).is_ok() && self.system_modal_allows(window)
    }

    fn next_activation_candidate(&self, start: Option<WindowHandle>) -> Option<WindowHandle> {
        let windows = self.top_level_snapshot(|window| {
            window.frame_style & WS_DLGFRAME != 0
                && !(window.popup && window.owner.is_some_and(|owner| self.window(owner).is_ok_and(|node| node.visible)))
                && self.activation_eligible(window.handle)
        });
        let mut first = None;
        let mut past_start = start.is_none();
        for (window, _) in windows.into_iter().flatten() {
            if Some(window) == start {
                past_start = true;
            } else if past_start {
                return Some(window);
            } else {
                first.get_or_insert(window);
            }
        }
        first
    }

    pub(crate) fn release_unavailable_input(&mut self) {
        self.cancel_unavailable_menu();
        if self.check_focus_target(self.focus).is_err() {
            let _ = self.set_focus(None);
        }
        let dragging_icon = self
            .window_move
            .is_some_and(|tracking| tracking.iconic && self.capture == Some(tracking.window));
        if self
            .check_input_target_kind(self.capture, dragging_icon, None)
            .is_err()
            || self
                .capture
                .is_some_and(|window| !self.system_modal_allows(window))
        {
            self.release_capture();
        }
        if let Some(active) = self.active.filter(|&active| self.check_input_target(Some(active)).is_err()) {
            let next = if self.is_window_content_displayed(active) {
                None
            } else {
                [self.previous_active, self.get_window_owner(active).ok().flatten()]
                    .into_iter().flatten().find(|&window| self.activation_eligible(window))
                    .or_else(|| self.next_activation_candidate(None))
            };
            if self.allow_deactivation(next, true) == Ok(true) {
                if let Some(next) = next.filter(|&window| self.activation_eligible(window)) {
                    self.finish_activation(next, self.focus_revision);
                } else {
                    self.replace_active_window(None);
                }
            }
        }
    }

    pub(crate) fn check_application_window(&self, handle: WindowHandle) -> Result<(), Error> {
        if handle == WindowHandle::DESKTOP {
            return Err(Error::InvalidWindow);
        }
        self.window(handle).map(|_| ())
    }

    pub(crate) fn dispatch_builtin_class(
        &mut self,
        class: ClassHandle,
        procedure: crate::WindowProc,
        message: Message,
    ) -> i32 {
        match message.id {
            crate::WM_NCHITTEST if class != ClassHandle::BUTTON => self.def_window_proc(message),
            crate::WM_MOUSEMOVE if self.get_key_state(crate::VK_LBUTTON) >= 0
                && self.get_key_state(0x10) >= 0
                && !message.modifiers.shift
                && self.get_capture() != message.window => self.def_window_proc(message),
            _ => procedure(self, message),
        }
    }

    pub fn dispatch_message(&mut self, message: Message) -> Result<i32, Error> {
        let message = self.filter_dispatch_message(message);
        self.dispatch_local_message(message, None)
    }

    /// Dispatch an event with the desktop surface available to interactive operations.
    pub fn dispatch_message_on_display(
        &mut self,
        message: Message,
        gdi: &mut Gdi<'_>,
        display: DcHandle,
    ) -> Result<i32, Error> {
        self.with_layout_redraw(gdi, display, |user, gdi, dc| {
            let message = user.filter_dispatch_message(message);
            if message.id == crate::WM_ERASEBKGND {
                if let Some(window) = message.window.filter(|&window| {
                    user.window(window).is_ok_and(|node| node.dialog.is_some())
                }) {
                    return user.dispatch_dialog_erase_on_display(window, message, gdi, dc);
                }
            }
            user.dispatch_local_message(message, Some((gdi, dc)))
        })
    }

    fn with_layout_redraw<T>(
        &mut self,
        gdi: &mut Gdi<'_>,
        display: DcHandle,
        apply: impl FnOnce(&mut Self, &mut Gdi<'_>, DcHandle) -> T,
    ) -> T {
        self.with_icon_band_redraw(gdi, display, |user, gdi, dc| {
            let fullscreen = user.visible_fullscreen_window();
            let tile = user.windows.iter().flatten().find(|window| window.is_layout_tile())
                .map(|window| window.handle);
            let result = apply(user, gdi, dc);
            let lost_fullscreen = fullscreen.is_some_and(|window| !user.is_window(window));
            if lost_fullscreen || tile.is_some_and(|window| !user.is_window(window)) {
                user.erase_exposed_layout_background(lost_fullscreen, gdi, dc);
            }
            result
        })
    }

    // Keep the visibility region's workspace out of recursive display dispatch.
    #[inline(never)]
    pub(crate) fn erase_exposed_layout_background(&self, lost_fullscreen: bool, gdi: &mut Gdi<'_>, display: DcHandle) {
        if self.zoom.is_some() {
            return;
        }
        let bounds = if lost_fullscreen {
            let Ok(desktop) = self.get_client_rect(WindowHandle::DESKTOP) else { return };
            desktop
        } else if self.windows.iter().flatten().any(|window| window.is_layout_tile()) {
            return;
        } else {
            self.tiled_area()
        };
        let _ = self.paint_exposed_desktop(gdi, display, bounds);
    }

    pub(crate) fn dispatch_local_message(
        &mut self,
        message: Message,
        display: Option<(&mut Gdi<'_>, DcHandle)>,
    ) -> Result<i32, Error> {
        let previous = self.sent_reply.take();
        let result = self.dispatch_message_inner(message, display);
        self.sent_reply = previous;
        result
    }

    pub(crate) fn dispatch_message_inner(
        &mut self,
        mut message: Message,
        mut display: Option<(&mut Gdi<'_>, DcHandle)>,
    ) -> Result<i32, Error> {
        if self.popup_receives_input(&message)
            && (self.call_msg_filter(&mut message, crate::MSGF_MENU)
                || message.window.is_some_and(|window| !self.is_window(window)))
        {
            return Ok(0);
        }
        if matches!(message.id, crate::WM_TIMER | crate::WM_SYSTIMER) {
            if !self.timer_callback_belongs_to_process(message) {
                return Ok(0);
            }
            if let Some(crate::TimerProc(procedure)) = message.timer_proc {
                if let Some((gdi, dc)) = display {
                    if let Some(result) = self.dispatch_scroll_repeat_on_display(message, gdi, dc) {
                        return Ok(result);
                    }
                }
                return Ok(procedure(self, message));
            }
        }
        let Some(handle) = message.window else {
            return Ok(0);
        };
        let tracking_display = display.as_mut().map(|(gdi, dc)| (&mut **gdi, *dc));
        if self.dispatch_window_move(handle, message, tracking_display)? {
            return Ok(0);
        }
        let scrollbar_display = display.as_mut().map(|(gdi, dc)| (&mut **gdi, *dc));
        if self.dispatch_frame_scrollbar(handle, message, scrollbar_display)? {
            return Ok(0);
        }
        if message.id == WM_PAINT && self.tracked_popup_window(handle).is_some() {
            let window = self.window(handle)?;
            if !window.system_class_procedure_overridden && window.procedure_on_display.is_none() {
                if let Some((gdi, dc)) = display.as_mut() {
                    self.paint(handle, gdi, *dc, |_, _, _| Ok(()))?;
                    return Ok(0);
                }
            }
        }
        if self.menu_popup.is_some_and(|popup| popup.window == handle)
            && !self.window(handle)?.system_class_procedure_overridden
            && self.dispatch_menu_popup(message, display.as_mut().map(|(gdi, dc)| (&mut **gdi, *dc)))?
        {
            return Ok(0);
        }
        if matches!(message.id, crate::WM_MOUSEMOVE | crate::WM_NCMOUSEMOVE | WM_LBUTTONDOWN | crate::WM_NCLBUTTONDOWN) {
            self.track_icon_name(message, display.as_ref().map(|(gdi, dc)| (&**gdi, *dc)));
        }
        let window = self.window(handle)?;
        if message.id == crate::WM_ERASEBKGND && window.is_iconic() {
            if let Some((gdi, _)) = display.as_mut() {
                if let Ok(erase_dc) = gdi.dc_from_raw(message.wparam) {
                    let _ = gdi.set_brush_origin(erase_dc, Point::default());
                }
            }
        }
        if message.id == WM_PAINT && self.icon_name_window == Some(handle)
            && !window.system_class_procedure_overridden
        {
            if let Some((gdi, dc)) = display {
                self.paint(handle, gdi, dc, |_, _, _| Ok(()))?;
                return Ok(1);
            }
            return Ok(0);
        }
        if let (Some(procedure), Some((gdi, dc))) = (window.procedure_on_display, display) {
            return Ok(procedure(self, message, gdi, dc));
        }
        let procedure = window.procedure;
        Ok(self.call_window_proc(procedure, message))
    }

    pub fn def_window_proc(&mut self, message: Message) -> i32 {
        self.def_window_proc_impl(message, None)
    }

    /// Run the default action synchronously on the supplied desktop surface.
    pub fn def_window_proc_on_display(
        &mut self,
        message: Message,
        gdi: &mut Gdi<'_>,
        display: DcHandle,
    ) -> i32 {
        self.def_window_proc_impl(message, Some((gdi, display)))
    }

    fn def_window_proc_impl(
        &mut self,
        message: Message,
        display: Option<(&mut Gdi<'_>, DcHandle)>,
    ) -> i32 {
        if let Some(handle) = message.window {
            match message.id {
                WM_NCCREATE | crate::WM_QUERYOPEN | crate::WM_QUERYENDSESSION => return 1,
                crate::WM_SETREDRAW if handle != WindowHandle::DESKTOP => {
                    let Ok(window) = self.window_mut(handle) else { return 0 };
                    window.visible = message.wparam != 0;
                    self.new_message = true;
                    self.invalidate_cached_dcs(Some(handle));
                    if let Some((gdi, dc)) = display {
                        let _ = self.refresh_display_dcs(Some(handle), gdi, dc);
                    }
                    let _ = self.sync_session_top_level();
                }
                WM_SHOWWINDOW if message.lparam != 0 && self.window(handle).is_ok_and(|node| node.popup) => {
                    let _ = self.show_window(handle, message.wparam != 0);
                }
                crate::WM_NCHITTEST => {
                    return self.default_mouse_hit(handle, message.screen_point)
                }
                crate::WM_NCACTIVATE => {
                    self.set_non_client_active(handle, message.wparam != 0);
                    return 1;
                }
                crate::WM_NCPAINT => self.request_default_non_client_paint(handle),
                crate::WM_NCCALCSIZE => self.request_default_non_client_calc(handle),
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
                        let _ = self.send_local_message(Message::window(handle, WM_SYSCOMMAND, SC_MOUSEMENU, 0), display);
                    }
                    crate::HTMENU => {
                        let _ = self.activate_menu_bar_at(handle, message.screen_point, display.as_ref().map(|(gdi, dc)| (&**gdi, *dc)));
                    }
                    crate::HTHSCROLL | crate::HTVSCROLL => {
                        let _ = self.press_frame_scrollbar(handle, message, display);
                    }
                    _ => {}
                },
                crate::WM_NCLBUTTONDBLCLK
                    if matches!(
                        message.wparam as i32,
                        crate::HTHSCROLL | crate::HTVSCROLL
                    ) =>
                {
                    let _ = self.press_frame_scrollbar(handle, message, display);
                }
                WM_GETTEXTLENGTH => {
                    return self
                        .get_window_text(handle)
                        .ok()
                        .and_then(|text| i32::try_from(text.len()).ok())
                        .unwrap_or(0);
                }
                crate::WM_ERASEBKGND => {
                    return self.default_erase_background(handle, message.wparam, display.map(|(gdi, _)| gdi));
                }
                crate::WM_CTLCOLOR => return self.def_control_color(message),
                WM_CLOSE => {
                    let _ = self.destroy_window_impl(handle, true, display);
                }
                WM_PAINT => {
                    let _ = self.validate_rect(handle, None);
                    if let Ok(window) = self.window_mut(handle) {
                        window.non_client_dirty = false;
                    }
                }
                crate::WM_LBUTTONDBLCLK if self.is_iconic(handle) => {
                    if self.query_icon_open(handle) {
                        if message.modifiers.shift {
                            let _ = self.toggle_fullscreen_impl(handle, display);
                        } else {
                            let _ = self.open_icon_impl(handle, display);
                        }
                    }
                }
                WM_LBUTTONDOWN if self.is_iconic(handle) => {
                    let mut command = message;
                    command.id = WM_SYSCOMMAND;
                    command.wparam = crate::SC_MOVE | crate::HTCLIENT as u32;
                    let _ = self.dispatch_local_message(command, display);
                }
                WM_LBUTTONDOWN => {
                    if self.system_menu_at(handle, message.screen_point) {
                        let _ = self.send_local_message(Message::window(handle, WM_SYSCOMMAND, SC_MOUSEMENU, 0), display);
                    } else if self.window_from_point(message.screen_point) == Some(handle) {
                        let _ = self.activate_menu_bar_at(handle, message.screen_point, display.as_ref().map(|(gdi, dc)| (&**gdi, *dc)));
                    }
                }
                crate::WM_SYSKEYDOWN if message.wparam == 0x0d
                    && message.lparam & crate::messages::ALT_CONTEXT != 0
                    && self.is_iconic(handle) =>
                {
                    let command = Message::window(handle, WM_SYSCOMMAND, SC_ICON, 0);
                    let _ = self.send_local_message(command, display);
                }
                crate::WM_SYSCHAR if message.lparam & crate::messages::ALT_CONTEXT != 0
                    && message.wparam != 0 =>
                {
                    if let Ok(character) = u8::try_from(message.wparam) {
                        let command = Message::window(handle, WM_SYSCOMMAND, crate::SC_KEYMENU, i32::from(character));
                        let _ = self.send_local_message(command, display);
                    }
                }
                WM_SYSCOMMAND => match message.wparam & !0xf {
                    crate::SC_MOVE | crate::SC_SIZE => {
                        let _ = self.begin_window_move(
                            handle,
                            message.screen_point,
                            message.wparam,
                            display,
                        );
                    }
                    SC_CLOSE => {
                        if self.window(handle).is_ok_and(Window::is_child_window) {
                            let _ = self.dispatch_local_message(
                                Message::window(handle, WM_CLOSE, 0, 0),
                                display,
                            );
                        } else {
                            let _ = self.close_window_impl(handle, display);
                        }
                    }
                    SC_ICON => {
                        if self.is_iconic(handle) {
                            if self.query_icon_open(handle) {
                                let _ = self.open_icon_impl(handle, display);
                            }
                        } else {
                            let _ = self.close_window_impl(handle, display);
                        }
                    }
                    SC_ZOOM => {
                        if !self.is_iconic(handle) || self.query_icon_open(handle) {
                            let _ = self.toggle_fullscreen_impl(handle, display);
                        }
                    }
                    SC_MOUSEMENU => {
                        let _ = self.open_system_menu(handle, display.as_ref().map(|(gdi, dc)| (&**gdi, *dc)));
                    }
                    crate::SC_KEYMENU => {
                        let _ = self.open_keyboard_menu(handle, message.lparam as u32, display.as_ref().map(|(gdi, dc)| (&**gdi, *dc)));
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
    pub(crate) fn is_child_window(&self) -> bool {
        self.parent != WindowHandle::DESKTOP || self.session_parent.is_some()
            || !self.popup && self.style_metadata & WS_CHILD != 0
    }

    fn style_parent(&self) -> Option<StyleParent> {
        self.session_parent.map(|parent| parent.window).or(self.session_popup_owner)
            .map(StyleParent::Foreign)
            .or_else(|| (self.parent != WindowHandle::DESKTOP).then_some(self.parent).or(self.owner).map(StyleParent::Local))
            .or(self.dormant_style_parent)
    }

    pub(crate) fn apply_creation_style(&mut self, style: u32) {
        self.popup = style & WS_POPUP != 0;
        self.style_metadata = style & (WINDOW_CLIP_STYLES | CLASS_WINDOW_STYLES);
        self.frame_style = style & FRAME_STYLES;
        self.system_menu_enabled = style & WS_SYSMENU != 0;
        self.enabled = style & WS_DISABLED == 0;
        self.dialog_group = style & WS_GROUP != 0;
        self.dialog_tab = style & WS_TABSTOP != 0;
        self.sync_frame_scrollbars();
    }

    fn geometry(&self) -> WindowGeometry {
        WindowGeometry {
            rect: self.rect,
            pending_menu: self.pending_menu_layout,
            client: self.client_override,
        }
    }

    fn set_geometry(&mut self, geometry: WindowGeometry) {
        self.rect = geometry.rect;
        self.pending_menu_layout = geometry.pending_menu;
        self.client_override = geometry.client;
    }

    pub(crate) fn replace_rect(&mut self, rect: Rect) -> Rect {
        let previous = core::mem::replace(&mut self.rect, rect);
        let frame_size = |rect| crate::menu_bar::rect_size(self.frame_content_bounds(rect));
        if self.pending_menu_layout.is_some() && frame_size(previous) != frame_size(rect) {
            self.pending_menu_layout = None;
        }
        if self.client_override.is_some() && crate::menu_bar::rect_size(previous) != crate::menu_bar::rect_size(rect) {
            self.client_override = None;
        }
        previous
    }

    fn can_highlight_frame(&self) -> bool {
        self.frame_style & WS_DLGFRAME != 0 || self.icon_rect.is_some()
    }

    pub(crate) fn has_non_client(&self) -> bool {
        self.icon_rect.is_none()
            && (self.frame_style != 0 || self.menu.is_some() || self.system_menu_enabled || self.client_override.is_some())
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

    pub(crate) fn frame_body(&self, rect: Rect, menus: &crate::menus::Menus) -> Rect {
        let mut bounds = self.frame_content_bounds(rect);
        bounds.top += self.menu_bar_height_at(bounds, menus);
        bounds
    }

    fn client_bounds_at(&self, rect: Rect, menus: &crate::menus::Menus) -> Rect {
        let custom = self.client_override.filter(|_| crate::menu_bar::rect_size(rect) == crate::menu_bar::rect_size(self.rect));
        self.client_bounds_with_override(rect, custom, menus)
    }

    fn client_bounds_with_override(&self, outer: Rect, custom: Option<Rect>, menus: &crate::menus::Menus) -> Rect {
        custom.map_or_else(|| self.default_client_bounds_at(outer, menus), |client| {
            Rect::new(outer.left + client.left, outer.top + client.top, outer.left + client.right, outer.top + client.bottom)
        })
    }

    pub(crate) fn default_client_bounds_at(&self, rect: Rect, menus: &crate::menus::Menus) -> Rect {
        self.reserve_scrollbars(self.frame_body(rect, menus))
    }

    pub(crate) fn default_display_client_bounds_at(&self, rect: Rect, menus: &crate::menus::Menus) -> Rect {
        if !self.menu_layout_applies_on_show() {
            return self.default_client_bounds_at(rect, menus);
        }
        let mut bounds = self.frame_content_bounds(rect);
        bounds.top += self.current_menu_bar_height_at(bounds, menus);
        self.reserve_scrollbars(bounds)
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

    pub(crate) fn client_rect(&self, menus: &crate::menus::Menus) -> Rect {
        if let Some(icon) = self.icon_rect {
            return Rect::new(0, 0, icon.right - icon.left, icon.bottom - icon.top);
        }
        let bounds = self.client_bounds_at(self.rect, menus);
        Rect::new(0, 0, bounds.right - bounds.left, bounds.bottom - bounds.top)
    }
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

impl TopLevelGroup {
    const ENUM_ORDER: [Self; 4] = [
        Self::Tiled,
        Self::Iconic,
        Self::Popup,
        Self::HiddenPopup,
    ];
}

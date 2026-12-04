mod transfer;

use dcpu32_gdi::{BitmapHandle, DcHandle, Gdi, Object, ObjectInfo};

use crate::{
    menu_bar::{rect_size, PendingMenuLayout},
    resources::{ResourceId, Resources},
    Error, Name, Point, Rect, User, WindowHandle, WM_INITMENU, WM_INITMENUPOPUP,
};

const MAX_MENUS: usize = 24;
pub(crate) const MAX_ITEMS: usize = 24;
pub(crate) struct MenuBarSizes {
    items: [Option<Point>; MAX_ITEMS],
    measured: bool,
}
pub(crate) const LABEL_BYTES: usize = 96;
const RT_MENU: ResourceId<'static> = ResourceId::Number(4);

/// USER.368 returns the offset of the first matching byte or string terminator.
pub fn menu_character_index(label: &[u8], character: u32) -> u32 {
    label.iter().position(|&b| b == 0 || u32::from(b) == character)
        .unwrap_or(label.len()) as u32
}

pub const MF_GRAYED: u32 = 0x0001;
pub const MF_DISABLED: u32 = 0x0002;
pub const MF_CHECKED: u32 = 0x0008;
pub const MF_MENUBARBREAK: u32 = 0x0020;
pub const MF_MENUBREAK: u32 = 0x0040;
pub const MF_HILITE: u32 = 0x0080;
pub const MF_BYPOSITION: u32 = 0x0400;
const AVAILABILITY_BITS: u32 = MF_GRAYED | MF_DISABLED;
const BREAK_BITS: u32 = MF_MENUBREAK | MF_MENUBARBREAK;
pub(crate) const STATE_BITS: u32 = AVAILABILITY_BITS | MF_CHECKED | MF_HILITE | BREAK_BITS;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(transparent)]
pub struct MenuHandle(u32);

impl MenuHandle {
    pub(crate) const DEFAULT_SYSTEM_ROOT: Self = Self(u32::MAX - 2);
    pub(crate) const DEFAULT_SYSTEM_POPUP: Self = Self(u32::MAX - 1);
    pub(crate) const CHILD_SYSTEM: Self = Self(u32::MAX);

    pub const fn raw(self) -> u32 {
        self.0
    }

    /// Decode a menu identifier carried by an OEM message.
    pub const fn from_raw(value: u32) -> Self {
        Self(value)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MenuAvailability {
    Enabled,
    Disabled,
    Grayed,
    GrayedAndDisabled,
}

impl MenuAvailability {
    fn flags(self) -> u32 {
        match self {
            Self::Enabled => 0,
            Self::Disabled => MF_DISABLED,
            Self::Grayed => MF_GRAYED,
            Self::GrayedAndDisabled => AVAILABILITY_BITS,
        }
    }

    fn from_flags(flags: u32) -> Self {
        match flags & AVAILABILITY_BITS {
            0 => Self::Enabled,
            MF_GRAYED => Self::Grayed,
            MF_DISABLED => Self::Disabled,
            _ => Self::GrayedAndDisabled,
        }
    }

    pub(crate) fn is_grayed(self) -> bool {
        self.flags() & MF_GRAYED != 0
    }
}

/// An application-owned GDI bitmap and its layout dimensions.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MenuBitmap {
    pub(crate) handle: BitmapHandle,
    pub(crate) size: Point,
    source: Option<MenuBitmapSource>,
}

impl MenuBitmap {
    pub fn new(gdi: &Gdi<'_>, bitmap: BitmapHandle) -> Result<Self, Error> {
        let ObjectInfo::Bitmap(info) = gdi.get_object(Object::Bitmap(bitmap))? else {
            unreachable!();
        };
        let width = i32::try_from(info.width).map_err(|_| Error::InvalidParameter)?;
        let height = i32::try_from(info.height).map_err(|_| Error::InvalidParameter)?;
        Ok(Self { handle: bitmap, size: Point::new(width, height), source: None })
    }

    pub const fn handle(self) -> BitmapHandle {
        self.handle
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum MenuBitmapSource {
    Local(BitmapHandle),
    Session(crate::SystemMenuBitmap),
    Tree { payload: u32, start: usize, len: usize },
}

impl MenuBitmapSource {
    pub(crate) fn asset(self) -> Option<crate::SystemMenuBitmap> {
        match self {
            Self::Session(asset) => Some(asset),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SharedMenuBitmap {
    pub(crate) source: MenuBitmapSource,
    pub(crate) size: Point,
}

pub(crate) struct MenuImage {
    pub size: Point,
    pub source: MenuBitmapSource,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MenuItemKind {
    Command(u32),
    Popup(MenuHandle),
    BitmapCommand(u32, MenuBitmap),
    BitmapPopup(MenuHandle, MenuBitmap),
    SharedBitmapCommand(u32, SharedMenuBitmap),
    SharedBitmapPopup(MenuHandle, SharedMenuBitmap),
    Separator,
    /// A separator that retains its identifier for by-command lookups.
    SeparatorWithId(u32),
}

impl MenuItemKind {
    pub(crate) fn is_separator(self) -> bool {
        matches!(self, Self::Separator | Self::SeparatorWithId(_))
    }

    pub(crate) fn command(self) -> Option<u32> {
        match self {
            Self::Command(id) | Self::BitmapCommand(id, _) | Self::SharedBitmapCommand(id, _) => Some(id),
            _ => None,
        }
    }

    pub(crate) fn popup(self) -> Option<MenuHandle> {
        match self {
            Self::Popup(popup) | Self::BitmapPopup(popup, _) | Self::SharedBitmapPopup(popup, _) => Some(popup),
            _ => None,
        }
    }

    fn with_bitmap_asset(self, asset: crate::SystemMenuBitmap) -> Self {
        self.with_bitmap_source(MenuBitmapSource::Session(asset))
    }

    fn with_bitmap_source(self, source: MenuBitmapSource) -> Self {
        match self {
            Self::BitmapCommand(id, bitmap) => Self::BitmapCommand(id, MenuBitmap { source: Some(source), ..bitmap }),
            Self::BitmapPopup(menu, bitmap) => Self::BitmapPopup(menu, MenuBitmap { source: Some(source), ..bitmap }),
            Self::SharedBitmapCommand(id, bitmap) => Self::SharedBitmapCommand(id, SharedMenuBitmap { source, ..bitmap }),
            Self::SharedBitmapPopup(menu, bitmap) => Self::SharedBitmapPopup(menu, SharedMenuBitmap { source, ..bitmap }),
            kind => kind,
        }
    }

    fn without_local_bitmap_asset(self) -> Self {
        match self {
            Self::BitmapCommand(id, bitmap) => Self::BitmapCommand(id, MenuBitmap { source: None, ..bitmap }),
            Self::BitmapPopup(menu, bitmap) => Self::BitmapPopup(menu, MenuBitmap { source: None, ..bitmap }),
            kind => kind,
        }
    }

    pub(crate) fn bitmap(self) -> Option<MenuImage> {
        match self {
            Self::BitmapCommand(_, bitmap) | Self::BitmapPopup(_, bitmap) => Some(MenuImage {
                size: bitmap.size, source: bitmap.source.unwrap_or(MenuBitmapSource::Local(bitmap.handle)),
            }),
            Self::SharedBitmapCommand(_, bitmap) | Self::SharedBitmapPopup(_, bitmap) => Some(MenuImage {
                size: bitmap.size, source: bitmap.source,
            }),
            _ => None,
        }
    }

}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MenuItem<'a> {
    pub kind: MenuItemKind,
    pub label: &'a [u8],
    pub availability: MenuAvailability,
    pub checked: bool,
}

impl MenuItem<'_> {
    pub(crate) fn apply_shared_flags(&mut self, flags: u32) {
        self.availability = MenuAvailability::from_flags(flags);
        self.checked = flags & MF_CHECKED != 0;
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MenuSelector {
    Position(u32),
    Command(u32),
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum MenuBreak {
    #[default]
    None,
    Plain,
    Divider,
}

impl MenuBreak {
    fn flags(self) -> u32 {
        match self {
            Self::None => 0,
            Self::Plain => MF_MENUBREAK,
            Self::Divider => MF_MENUBARBREAK,
        }
    }

    fn from_flags(flags: u32) -> Self {
        match flags & BREAK_BITS {
            0 => Self::None,
            MF_MENUBARBREAK => Self::Divider,
            _ => Self::Plain,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MenuChange<'a> {
    Append(MenuItem<'a>),
    Insert(MenuSelector, MenuItem<'a>),
    Replace(MenuSelector, MenuItem<'a>),
    Delete(MenuSelector),
}

#[derive(Clone, Copy)]
struct Item {
    kind: MenuItemKind,
    label: Name<LABEL_BYTES>,
    state: u32,
    bar_size: Option<Point>,
    shared_system_slot: Option<usize>,
    shared_tree: Option<u32>,
}

impl Item {
    fn new(item: MenuItem<'_>) -> Result<Self, Error> {
        if item.kind.bitmap().is_some() && !item.label.is_empty() {
            return Err(Error::InvalidParameter);
        }
        if item.kind.is_separator()
            && (!item.label.is_empty()
                || item.checked
                || item.availability.is_grayed())
        {
            return Err(Error::InvalidParameter);
        }
        Ok(Self {
            kind: item.kind.without_local_bitmap_asset(),
            label: Name::new(item.label)?,
            bar_size: None,
            shared_system_slot: None,
            shared_tree: None,
            state: if item.kind.is_separator() {
                MF_DISABLED
            } else {
                item.availability.flags() | if item.checked { MF_CHECKED } else { 0 }
            },
        })
    }

    fn popup(self) -> Option<MenuHandle> {
        self.kind.popup()
    }

    fn kind_for_shared_entry(self, remote: crate::SystemMenuItem, slot: usize) -> Option<MenuItemKind> {
        if let Some(asset) = remote.bitmap {
            return (self.kind.bitmap().and_then(|bitmap| bitmap.source.asset()) == Some(asset)).then_some(self.kind);
        }
        match remote.tree_id {
            None => Some(remote.item_kind(slot)),
            Some(tree) if self.shared_tree == Some(tree) => Some(self.kind),
            Some(_) => None,
        }
    }

    fn enabled(self) -> bool {
        self.state & AVAILABILITY_BITS == 0
    }

    fn view(&self) -> MenuItem<'_> {
        MenuItem {
            kind: self.kind,
            label: self.label.as_bytes(),
            availability: MenuAvailability::from_flags(self.state),
            checked: self.state & MF_CHECKED != 0,
        }
    }
}

struct Menu {
    handle: MenuHandle,
    items: [Option<Item>; MAX_ITEMS],
    len: usize,
    bar_measured: bool,
    frozen_cells: Option<[Rect; MAX_ITEMS]>,
}

pub(crate) fn edit_cached_menu_slots<T: Copy + Default>(
    slots: &mut [T; MAX_ITEMS],
    len: usize,
    index: usize,
    inserting: bool,
    deleting: bool,
) {
    if inserting {
        if index < len {
            // OEM retains the old slot's coordinates on both items.
            slots.copy_within(index..len, index + 1);
        } else {
            slots[index] = T::default();
        }
    } else if deleting {
        slots.copy_within(index + 1..len, index);
        slots[len - 1] = T::default();
    }
}

impl Menu {
    fn insert(&mut self, index: usize, item: Item) {
        self.items.copy_within(index..self.len, index + 1);
        self.items[index] = Some(item);
        self.len += 1;
    }

    fn remove(&mut self, index: usize) {
        self.items.copy_within(index + 1..self.len, index);
        self.len -= 1;
        self.items[self.len] = None;
    }
}

pub(crate) struct Menus {
    slots: [Option<Menu>; MAX_MENUS],
    next: u32,
    pub(crate) child_system: Option<MenuHandle>,
    pub(crate) default_system: Option<MenuHandle>,
    removed_system_items: u32,
}

#[derive(Clone, Copy)]
struct Match {
    menu: MenuHandle,
    index: usize,
    top: usize,
    enabled: bool,
}

impl Menus {
    pub(crate) const fn new() -> Self {
        Self {
            slots: [const { None }; MAX_MENUS],
            next: 1,
            child_system: None,
            default_system: None,
            removed_system_items: 0,
        }
    }

    fn index(&self, handle: MenuHandle) -> Result<usize, Error> {
        self.slots
            .iter()
            .position(|slot| slot.as_ref().is_some_and(|menu| menu.handle == handle))
            .ok_or(Error::InvalidMenu)
    }

    fn menu(&self, handle: MenuHandle) -> Result<&Menu, Error> {
        Ok(self.slots[self.index(handle)?].as_ref().unwrap())
    }

    pub(crate) fn items(
        &self,
        handle: Option<MenuHandle>,
    ) -> impl Iterator<Item = (MenuItem<'_>, MenuBreak)> + Clone {
        self.menu_items(handle).map(|item| (item.view(), MenuBreak::from_flags(item.state)))
    }

    fn menu_items(&self, handle: Option<MenuHandle>) -> impl Iterator<Item = &Item> + Clone {
        let items = handle
            .and_then(|handle| self.menu(handle).ok())
            .map_or(&[][..], |menu| &menu.items[..menu.len]);
        items.iter().flatten()
    }

    pub(crate) fn menu_bar_items(
        &self,
        handle: Option<MenuHandle>,
    ) -> impl Iterator<Item = (MenuItem<'_>, MenuBreak, Option<Point>)> {
        self.menu_items(handle).map(|item| (item.view(), MenuBreak::from_flags(item.state), item.bar_size))
    }

    pub(crate) fn frozen_menu_cells(&self, handle: Option<MenuHandle>) -> Option<&[Rect; MAX_ITEMS]> {
        self.menu(handle?).ok()?.frozen_cells.as_ref()
    }

    pub(crate) fn set_frozen_menu_cells(
        &mut self, menu: MenuHandle, cells: Option<[Rect; MAX_ITEMS]>,
    ) -> Result<(), Error> {
        self.menu_mut(menu)?.frozen_cells = cells;
        Ok(())
    }

    pub(crate) fn has_measured_menu_bar(&self, handle: Option<MenuHandle>) -> bool {
        handle.and_then(|menu| self.menu(menu).ok()).is_some_and(|menu| menu.bar_measured)
    }

    pub(crate) fn measure_oem_bar_sizes(
        &self, handle: MenuHandle, gdi: &Gdi<'_>, dc: DcHandle,
    ) -> Result<MenuBarSizes, Error> {
        use crate::menu_bar::{MENU_CHECK_HEIGHT, MENU_CHECK_WIDTH};
        let menu = self.menu(handle)?;
        let mut sizes = [None; MAX_ITEMS];
        for (index, item) in menu.items.iter().flatten().enumerate() {
            let item = item.view();
            if item.kind.is_separator() {
                sizes[index] = Some(Point::new(0, MENU_CHECK_HEIGHT));
                continue;
            }
            let extent = if let Some(bitmap) = item.kind.bitmap() {
                bitmap.size
            } else {
                if item.label_parts().0.is_empty()
                    && !gdi.has_system_font() && gdi.selected_font_handle(dc)?.is_none()
                {
                    continue;
                }
                item.content_extent(gdi, dc)?
            };
            sizes[index] = Some(Point::new(extent.x.max(0).saturating_add(MENU_CHECK_WIDTH), extent.y));
        }
        Ok(MenuBarSizes { measured: menu.len == 0 || sizes.iter().any(Option::is_some), items: sizes })
    }

    pub(crate) fn replace_bar_sizes(
        &mut self, handle: MenuHandle, mut sizes: MenuBarSizes,
    ) -> Result<MenuBarSizes, Error> {
        let menu = self.menu_mut(handle)?;
        core::mem::swap(&mut menu.bar_measured, &mut sizes.measured);
        for (item, size) in menu.items.iter_mut().flatten().zip(&mut sizes.items) {
            core::mem::swap(&mut item.bar_size, size);
        }
        Ok(sizes)
    }

    fn menu_mut(&mut self, handle: MenuHandle) -> Result<&mut Menu, Error> {
        let index = self.index(handle)?;
        Ok(self.slots[index].as_mut().unwrap())
    }

    fn parent(&self, popup: MenuHandle) -> Option<MenuHandle> {
        self.slots.iter().flatten().find_map(|menu| {
            menu.items[..menu.len]
                .iter()
                .flatten()
                .any(|item| item.popup() == Some(popup))
                .then_some(menu.handle)
        })
    }

    #[inline(never)]
    fn destroy_tree(&mut self, handle: MenuHandle) {
        let index = self.index(handle).unwrap();
        let len = self.slots[index].as_ref().unwrap().len;
        for position in 0..len {
            if let Some(popup) =
                self.slots[index].as_ref().unwrap().items[position].and_then(Item::popup)
            {
                self.destroy_tree(popup);
            }
        }
        self.slots[index] = None;
    }

    fn find_command(&self, handle: MenuHandle, command: u32) -> Option<Match> {
        let menu = self.menu(handle).ok()?;
        for (index, item) in menu.items[..menu.len].iter().enumerate().rev() {
            let item = item.as_ref().unwrap();
            let kind = item.kind;
            let id = match kind {
                MenuItemKind::Separator => Some(0),
                MenuItemKind::SeparatorWithId(id) => Some(id),
                kind => kind.command(),
            };
            if id == Some(command) {
                return Some(Match {
                    menu: handle,
                    index,
                    top: index,
                    enabled: item.enabled(),
                });
            }
            if let Some(popup) = kind.popup() {
                if let Some(found) = self.find_command(popup, command) {
                    return Some(Match {
                        top: index,
                        enabled: item.enabled() && found.enabled,
                        ..found
                    });
                }
            }
        }
        None
    }

    // USER 03:0531 maps the winning item's owner to an immediate popup handle.
    // A command deeper in the tree has no position in this bar.
    fn find_bar_command(&self, menu: MenuHandle, command: u32) -> Option<Match> {
        let found = self.find_command(menu, command)?;
        if found.menu == menu || self.menu(menu).ok()?.items[found.top]?.popup() == Some(found.menu) {
            Some(found)
        } else {
            None
        }
    }

    fn select(
        &self,
        menu: MenuHandle,
        selector: MenuSelector,
    ) -> Result<(MenuHandle, usize), Error> {
        let root = self.menu(menu)?;
        match selector {
            MenuSelector::Position(index) if (index as usize) < root.len => {
                Ok((menu, index as usize))
            }
            MenuSelector::Command(command) => self
                .find_command(menu, command)
                .map(|item| (item.menu, item.index))
                .ok_or(Error::InvalidParameter),
            _ => Err(Error::InvalidParameter),
        }
    }

    fn select_oem(
        &self,
        menu: MenuHandle,
        selector: MenuSelector,
    ) -> Result<Option<(MenuHandle, usize)>, Error> {
        let root = self.menu(menu)?;
        let command = match selector {
            MenuSelector::Position(index) if (index as usize) < root.len => {
                return Ok(Some((menu, index as usize)));
            }
            MenuSelector::Position(index) if index > i32::MAX as u32 => return Ok(None),
            MenuSelector::Position(index) | MenuSelector::Command(index) => index,
        };
        Ok(self.find_command(menu, command).map(|item| (item.menu, item.index)))
    }
}

struct PublishedMenuTree {
    parent: MenuHandle,
    index: usize,
    payload: u32,
    bitmap: bool,
    tree_start: usize,
    packet_len: usize,
}

impl User {
    #[inline(never)]
    pub fn create_menu(&mut self) -> Result<MenuHandle, Error> {
        let handle = MenuHandle(self.menus.next);
        if handle.raw() >= MenuHandle::DEFAULT_SYSTEM_ROOT.raw() {
            return Err(Error::Capacity);
        }
        self.create_menu_with_handle(handle)?;
        self.menus.next += 1;
        Ok(handle)
    }

    pub(crate) fn create_menu_with_handle(&mut self, handle: MenuHandle) -> Result<MenuHandle, Error> {
        let slot = self
            .menus
            .slots
            .iter_mut()
            .find(|slot| slot.is_none())
            .ok_or(Error::Capacity)?;
        *slot = Some(Menu {
            handle,
            items: [None; MAX_ITEMS],
            len: 0,
            bar_measured: false,
            frozen_cells: None,
        });
        Ok(handle)
    }

    pub fn destroy_menu(&mut self, menu: MenuHandle) -> Result<(), Error> {
        self.menus.index(menu)?;
        if self.menu_is_attached(menu) {
            return Err(Error::InvalidParameter);
        }
        self.menus.destroy_tree(menu);
        Ok(())
    }

    pub fn load_menu(
        &mut self,
        resources: &Resources<'_>,
        id: ResourceId<'_>,
    ) -> Result<Option<MenuHandle>, Error> {
        let Some(mut bytes) = resources
            .find(RT_MENU, id)
            .map_err(|_| Error::InvalidParameter)?
        else {
            return Ok(None);
        };
        self.load_menu_tree(&mut bytes).map(Some)
    }

    pub(crate) fn copy_menu_tree(&mut self, source: MenuHandle) -> Result<MenuHandle, Error> {
        let original = self.menus.menu(source)?;
        let (len, bar_measured) = (original.len, original.bar_measured);
        let copy = self.create_menu()?;
        self.menus.menu_mut(copy)?.bar_measured = bar_measured;
        for position in 0..len {
            let mut item = self.menus.menu(source)?.items[position].unwrap();
            item.shared_system_slot = None;
            item.shared_tree = None;
            if let Some(popup) = item.popup() {
                let popup = match self.copy_menu_tree(popup) {
                    Ok(popup) => popup,
                    Err(error) => {
                        self.menus.destroy_tree(copy);
                        return Err(error);
                    }
                };
                item.kind = match item.kind {
                    MenuItemKind::BitmapPopup(_, bitmap) => MenuItemKind::BitmapPopup(popup, bitmap),
                    MenuItemKind::SharedBitmapPopup(_, bitmap) => MenuItemKind::SharedBitmapPopup(popup, bitmap),
                    _ => MenuItemKind::Popup(popup),
                };
            }
            let node = self.menus.menu_mut(copy)?;
            node.insert(position, item);
        }
        Ok(copy)
    }

    fn load_menu_tree(&mut self, bytes: &mut &[u8]) -> Result<MenuHandle, Error> {
        let menu = self.create_menu()?;
        loop {
            match self.load_menu_item(menu, bytes) {
                Ok(true) => return Ok(menu),
                Ok(false) => (),
                Err(error) => {
                    self.menus.destroy_tree(menu);
                    return Err(error);
                }
            }
        }
    }

    fn load_menu_item(&mut self, menu: MenuHandle, bytes: &mut &[u8]) -> Result<bool, Error> {
        let (flags, rest) = bytes.split_first().ok_or(Error::InvalidParameter)?;
        if self.menus.menu(menu)?.len == MAX_ITEMS {
            return Err(Error::Capacity);
        }
        let (command, label) = if flags & 0x10 == 0 {
            let (id, label) = rest.split_at_checked(2).ok_or(Error::InvalidParameter)?;
            (Some(u32::from(u16::from_le_bytes([id[0], id[1]]))), label)
        } else {
            (None, rest)
        };
        let end = label
            .iter()
            .position(|&b| b == 0)
            .ok_or(Error::InvalidParameter)?;
        let label_name = Name::new(&label[..end])?;
        *bytes = &label[end + 1..];
        let kind = match command {
            Some(0) if end == 0 => MenuItemKind::Separator,
            Some(id) if end == 0 => MenuItemKind::SeparatorWithId(id),
            Some(id) => MenuItemKind::Command(id),
            None => {
                let popup = self.load_menu_tree(bytes)?;
                if end == 0 {
                    // ChangeMenu clears the popup flag but retains the item ID.
                    self.menus.destroy_tree(popup);
                    MenuItemKind::SeparatorWithId(popup.raw())
                } else {
                    MenuItemKind::Popup(popup)
                }
            }
        };
        let node = self.menus.menu_mut(menu)?;
        // OEM LoadMenu masks out the bitmap flag before calling ChangeMenu.
        // ChangeMenu retains the availability bits and disables a NULL label.
        let flags = u32::from(*flags);
        let state = if kind.is_separator() {
            (flags & AVAILABILITY_BITS) | MF_DISABLED
        } else {
            flags & (AVAILABILITY_BITS | MF_CHECKED | BREAK_BITS)
        };
        node.items[node.len] = Some(Item {
            kind,
            label: label_name,
            state,
            bar_size: None,
            shared_system_slot: None,
            shared_tree: None,
        });
        node.len += 1;
        Ok(flags & 0x80 != 0)
    }

    pub fn change_menu(
        &mut self,
        root: MenuHandle,
        change: MenuChange<'_>,
    ) -> Result<(), Error> {
        self.change_menu_with_break(root, change, MenuBreak::None)
    }

    /// Begin a new bar row or popup column at the command or submenu introduced by this operation.
    pub fn change_menu_with_break(
        &mut self,
        root: MenuHandle,
        change: MenuChange<'_>,
        break_before: MenuBreak,
    ) -> Result<(), Error> {
        self.change_menu_impl(root, change, break_before, None)
    }

    /// Edit a menu with access to bitmap pixels in the caller's GDI arena.
    /// The published picture is a snapshot. The bitmap handle stays caller-owned.
    pub fn change_menu_with_graphics(
        &mut self, root: MenuHandle, change: MenuChange<'_>, break_before: MenuBreak, gdi: &Gdi<'_>,
    ) -> Result<(), Error> {
        self.change_menu_impl(root, change, break_before, Some(gdi))
    }

    fn change_menu_impl(
        &mut self, root: MenuHandle, change: MenuChange<'_>, break_before: MenuBreak, gdi: Option<&Gdi<'_>>,
    ) -> Result<(), Error> {
        self.sync_shared_system_menu_structure(root)?;
        let select = |selector| {
            self.menus.select_oem(root, selector)?.ok_or(Error::InvalidParameter)
        };
        let (menu, index, mut item, insert) = match change {
            MenuChange::Append(item) | MenuChange::Insert(MenuSelector::Position(u32::MAX), item) => (
                root,
                self.menus.menu(root)?.len,
                Some(Item::new(item)?),
                true,
            ),
            MenuChange::Insert(selector, item) => {
                let (menu, index) = select(selector)?;
                (menu, index, Some(Item::new(item)?), true)
            }
            MenuChange::Replace(selector, item) => {
                let (menu, index) = select(selector)?;
                (menu, index, Some(Item::new(item)?), false)
            }
            MenuChange::Delete(selector) => {
                let (menu, index) = select(selector)?;
                (menu, index, None, false)
            }
        };
        let node = self.menus.menu(menu)?;
        if insert && node.len == MAX_ITEMS {
            return Err(Error::Capacity);
        }
        let old_item = if insert { None } else { node.items[index] };
        if let Some(item) = item.as_mut().filter(|item| !item.kind.is_separator()) {
            item.state |= break_before.flags() | old_item.map_or(0, |old| old.state & MF_HILITE);
        }
        let old_popup = old_item.and_then(Item::popup);
        let new_popup = item.and_then(Item::popup);
        if let Some(popup) = new_popup.filter(|&popup| Some(popup) != old_popup) {
            self.menus.index(popup)?;
            let mut ancestor = Some(menu);
            while let Some(handle) = ancestor {
                if handle == popup {
                    return Err(Error::InvalidParameter);
                }
                ancestor = self.menus.parent(handle);
            }
            if self.menu_is_attached(popup) {
                return Err(Error::InvalidParameter);
            }
        }
        let builtin_count = crate::SYSTEM_MENU_FLAG_COUNT;
        if let Some(new) = item.filter(|_| insert) {
            let before = node.items[index..].iter().flatten()
                .find_map(|item| item.shared_system_slot).map(|id| id as u32);
            if let Some(command) = crate::SystemMenuCommand::from_item_kind(new.kind) {
                if self.edit_ordered_system_menu(menu,
                    crate::SystemMenuEdit::Insert(before, command, new.state, new.label.as_bytes()),
                )? {
                    return self.sync_shared_system_menu_structure(menu);
                }
            } else if let Some(published) = self.publish_bitmap_menu_item(
                menu, crate::SystemMenuTreeEdit::Insert(before), new, gdi,
            )? {
                return self.edit_menu_item(menu, index, None, Some(published));
            } else if let MenuItemKind::Popup(popup) = new.kind {
                if let Some((slot, tree)) = self.write_shared_system_menu_tree(
                    menu, crate::SystemMenuTreeEdit::Insert(before), popup, new.state, new.label.as_bytes(), gdi,
                )? {
                    let published = Item { shared_system_slot: Some(slot as usize), shared_tree: Some(tree), ..new };
                    return self.edit_menu_item(menu, index, None, Some(published));
                }
            }
        }
        if let Some((old, slot)) = old_item.and_then(|old| old.shared_system_slot.map(|slot| (old, slot))) {
            if item.is_none() {
                if slot < builtin_count {
                    self.remove_shared_system_menu_item(slot)?;
                    return self.remove_system_item_locally(menu, index, old, slot);
                }
                if self.edit_ordered_system_menu(menu, crate::SystemMenuEdit::Remove(slot as u32))? {
                    return self.sync_shared_system_menu_structure(menu);
                }
            }
            if let (Some(new), Some(shared)) = (item, self.shared_system_menu_order(menu)?) {
                let previous = shared.iter().flatten().find(|entry| entry.id as usize == slot)
                    .copied().ok_or(Error::InvalidParameter)?;
                if old.kind_for_shared_entry(previous.item, slot) != Some(old.kind)
                    || previous.item.flags != old.state
                {
                    return Err(Error::InvalidParameter);
                }
                if let Some(command) = crate::SystemMenuCommand::from_item_kind(new.kind) {
                    if self.edit_ordered_system_menu(menu,
                        crate::SystemMenuEdit::Replace(previous, command, new.state, new.label.as_bytes()),
                    )? {
                        return self.sync_shared_system_menu_structure(menu);
                    }
                    return Err(Error::InvalidParameter);
                }
                if let Some(published) = self.publish_bitmap_menu_item(
                    menu, crate::SystemMenuTreeEdit::Replace(previous), new, gdi,
                )? {
                    return self.edit_menu_item(menu, index, Some(old), Some(published));
                }
                if let MenuItemKind::Popup(popup) = new.kind {
                    if let Some((slot, tree)) = self.write_shared_system_menu_tree(
                        menu, crate::SystemMenuTreeEdit::Replace(previous), popup, new.state, new.label.as_bytes(), gdi,
                    )? {
                        let published = Item { shared_system_slot: Some(slot as usize), shared_tree: Some(tree), ..new };
                        return self.edit_menu_item(menu, index, Some(old), Some(published));
                    }
                }
                if slot >= builtin_count {
                    return Err(Error::Unsupported);
                }
            }
        }
        self.with_published_menu_edit(transfer::MenuTreeEdit {
            menu, index, replacing: old_item.is_some(), item,
        }, gdi, |user| user.edit_menu_item(menu, index, old_item, item))
    }

    fn publish_bitmap_menu_item(
        &mut self, menu: MenuHandle, edit: crate::SystemMenuTreeEdit, mut item: Item, gdi: Option<&Gdi<'_>>,
    ) -> Result<Option<Item>, Error> {
        let Some(gdi) = gdi else { return Ok(None) };
        let Some((slot, asset)) = self.write_shared_system_menu_bitmap(menu, edit, item.kind, item.state, gdi)?
        else { return Ok(None) };
        item.kind = item.kind.with_bitmap_asset(asset);
        item.shared_system_slot = Some(slot as usize);
        Ok(Some(item))
    }

    fn with_published_menu_edit(
        &mut self, edit: transfer::MenuTreeEdit, gdi: Option<&Gdi<'_>>,
        apply: impl FnOnce(&mut Self) -> Result<(), Error>,
    ) -> Result<(), Error> {
        let mut root = edit.menu;
        while let Some(parent) = self.menus.parent(root) {
            let node = self.menus.menu(parent)?;
            if let Some((index, old)) = node.items[..node.len].iter().enumerate()
                .find_map(|(index, item)| item.filter(|item| item.popup() == Some(root)).map(|item| (index, item)))
            {
                let asset = old.kind.bitmap().and_then(|bitmap| bitmap.source.asset());
                if let Some(slot) = old.shared_system_slot.filter(|_| old.shared_tree.is_some() || asset.is_some()) {
                    let session = self.system_menu_session.ok_or(Error::InvalidParameter)?;
                    return session.workspace(|packet| {
                        let snapshot = self.shared_system_menu_order(parent)?.ok_or(Error::InvalidParameter)?;
                        let previous = snapshot.into_iter().flatten().find(|entry| {
                            entry.id as usize == slot
                                && entry.item.tree_id == old.shared_tree
                                && entry.item.bitmap == asset
                        }).ok_or(Error::InvalidParameter)?;
                        let (kind, prefix) = match asset {
                            Some(crate::SystemMenuBitmap::Popup(id)) => (
                                crate::SystemMenuPayload::BitmapPopup,
                                self.read_shared_bitmap_popup_prefix(id, packet)?,
                            ),
                            _ => (crate::SystemMenuPayload::Tree, 0),
                        };
                        let len = self.encode_edited_menu_tree(root, Some(edit), gdi, &mut packet[prefix..])?;
                        let (_, payload) = self.write_shared_system_menu_packet(
                            parent, crate::SystemMenuTreeEdit::Replace(previous), kind,
                            previous.item.flags, previous.item.label(slot), &packet[..prefix + len],
                        )?.ok_or(Error::InvalidParameter)?;
                        apply(self)?;
                        self.update_published_menu_tree(PublishedMenuTree {
                            parent, index, payload, bitmap: asset.is_some(), tree_start: prefix,
                            packet_len: prefix + len,
                        }, packet)
                    });
                }
            }
            root = parent;
        }
        apply(self)
    }

    fn update_published_menu_tree(
        &mut self, published: PublishedMenuTree, packet: &[u8],
    ) -> Result<(), Error> {
        let root = self.menus.menu(published.parent)?.items[published.index]
            .and_then(Item::popup).ok_or(Error::InvalidParameter)?;
        self.bind_shared_menu_tree_bitmaps(root, published.payload, published.tree_start,
            &packet[published.tree_start..published.packet_len])?;
        let node = self.menus.menu_mut(published.parent)?;
        let item = node.items[published.index].as_mut().ok_or(Error::InvalidParameter)?;
        if published.bitmap {
            item.kind = item.kind.with_bitmap_asset(crate::SystemMenuBitmap::Popup(published.payload));
        } else {
            item.shared_tree = Some(published.payload);
        }
        Ok(())
    }

    fn edit_menu_item(
        &mut self,
        menu: MenuHandle,
        index: usize,
        old_item: Option<Item>,
        item: Option<Item>,
    ) -> Result<(), Error> {
        let owner = self.windows.iter().flatten().find(|window| window.menu == Some(menu))
            .map(|window| {
                let area = window.frame_content_bounds(window.rect);
                (window.handle, area, window.menu_bar_height_at(area, &self.menus))
            });
        if let Some((window, _, _)) = owner {
            self.check_client_layout_change(window)?;
        }
        let mut cells = owner.map(|(window, area, _)| {
            self.window(window).map(|node| node.snapshot_menu_bar_cells(area, &self.menus))
        }).transpose()?;
        if cells.is_none() {
            cells = self.snapshot_open_popup_cells(menu);
        }
        let detached_popup = old_item.and_then(Item::popup)
            .filter(|&popup| Some(popup) != item.and_then(Item::popup));
        let closing = self.menu_popup.filter(|tracking| {
            tracking.is_dropdown() && Some(tracking.menu) == detached_popup
        });
        let node = self.menus.menu_mut(menu)?;
        let previous_len = node.len;
        match item {
            Some(item) if old_item.is_none() => node.insert(index, item),
            Some(item) => node.items[index] = Some(item),
            None => node.remove(index),
        }
        let pending = owner.map(|(window, _, _)| {
            self.window_mut(window).map(|node| node.pending_menu_layout.take())
        }).transpose()?.flatten();
        let result = owner.map_or(Ok(()), |(window, _, _)| self.validate_child_geometry(window))
            .and_then(|()| closing.map_or(Ok(()), |tracking| self.destroy_window(tracking.window)));
        if let Err(error) = result {
            let node = self.menus.menu_mut(menu)?;
            match (old_item, item) {
                (None, _) => node.remove(index),
                (Some(old), None) => node.insert(index, old),
                (Some(old), Some(_)) => node.items[index] = Some(old),
            }
            if let Some((window, _, _)) = owner {
                self.window_mut(window)?.pending_menu_layout = pending;
            }
            return Err(error);
        }
        if let Some((window, area, previous_height)) = owner {
            self.window_mut(window)?.pending_menu_layout = Some(PendingMenuLayout {
                frame_size: rect_size(area), height: previous_height,
                apply_on_show: pending.is_some_and(|layout| layout.apply_on_show),
                use_cached_cells: true,
            });
        }
        let inserting = old_item.is_none();
        let deleting = item.is_none();
        if let Some(mut cells) = cells {
            edit_cached_menu_slots(&mut cells, previous_len, index, inserting, deleting);
            self.menus.set_frozen_menu_cells(menu, Some(cells))?;
        }
        self.update_edited_menu_tracking(menu, previous_len, index, inserting, deleting);
        if let Some(popup) = detached_popup {
            self.menus.destroy_tree(popup);
        }
        Ok(())
    }

    pub fn menu_item(
        &self,
        menu: MenuHandle,
        selector: MenuSelector,
    ) -> Result<MenuItem<'_>, Error> {
        let (menu, index) = self.menus.select(menu, selector)?;
        self.popup_item_at_index(menu, index as u32)?.ok_or(Error::InvalidParameter)
    }

    pub fn get_menu_string(
        &mut self,
        menu: MenuHandle,
        selector: MenuSelector,
        output: &mut [u8],
    ) -> Result<u32, Error> {
        self.sync_shared_system_menu_structure(menu)?;
        let Some((menu, index)) = self.menus.select_oem(menu, selector)? else {
            return Ok(0);
        };
        let item = self.menus.menu(menu)?.items[index].as_ref().unwrap();
        if item.kind.bitmap().is_some() {
            return Ok(0);
        }
        Ok(crate::resources::copy_c_string(item.label.as_bytes(), output))
    }

    pub fn get_sub_menu(
        &self,
        menu: MenuHandle,
        position: u32,
    ) -> Result<Option<MenuHandle>, Error> {
        let menu = self.menus.menu(menu)?;
        Ok(menu.items[..menu.len]
            .get(position as usize)
            .copied()
            .flatten()
            .and_then(Item::popup))
    }

    pub fn check_menu_item(
        &mut self,
        menu: MenuHandle,
        selector: MenuSelector,
        checked: bool,
    ) -> Result<bool, Error> {
        self.sync_shared_system_menu_structure(menu)?;
        let Some((menu, index)) = self.menus.select_oem(menu, selector)? else {
            return Ok(false);
        };
        let flags = if checked { MF_CHECKED } else { 0 };
        Ok(self.set_menu_state(menu, index, flags, MF_CHECKED)? != 0)
    }

    pub fn enable_menu_item(
        &mut self,
        menu: MenuHandle,
        selector: MenuSelector,
        state: MenuAvailability,
    ) -> Result<MenuAvailability, Error> {
        self.sync_shared_system_menu_structure(menu)?;
        let Some((menu, index)) = self.menus.select_oem(menu, selector)? else {
            return Ok(MenuAvailability::Enabled);
        };
        let previous = self.set_menu_state(menu, index, state.flags(), AVAILABILITY_BITS)?;
        Ok(MenuAvailability::from_flags(previous))
    }

    /// Apply the OEM state mask and return the previous bits covered by it.
    /// A missing item returns zero. Changing the item kind uses ChangeMenu.
    pub fn menu_item_state(
        &mut self,
        menu: MenuHandle,
        item: u32,
        flags: u32,
        mask: u32,
    ) -> Result<u32, Error> {
        self.sync_shared_system_menu_structure(menu)?;
        if item == u32::MAX {
            self.menus.menu(menu)?;
            return Ok(0);
        }
        let selector = if flags & MF_BYPOSITION != 0 {
            MenuSelector::Position(item)
        } else {
            MenuSelector::Command(item)
        };
        let Some((menu, index)) = self.menus.select_oem(menu, selector)? else {
            return Ok(0);
        };
        if mask & !STATE_BITS != 0 {
            return Err(Error::Unsupported);
        }
        self.set_menu_state(menu, index, flags, mask)
    }

    fn set_menu_state(
        &mut self,
        menu: MenuHandle,
        index: usize,
        flags: u32,
        mask: u32,
    ) -> Result<u32, Error> {
        let item = self.menus.menu(menu)?.items[index].unwrap();
        let state = if let Some(slot) = item.shared_system_slot.filter(|&slot| slot >= crate::SYSTEM_MENU_FLAG_COUNT) {
            let previous = item.state;
            let next = (previous & !mask) | (flags & mask);
            if previous != next && !self.edit_ordered_system_menu(menu,
                crate::SystemMenuEdit::Flags(slot as u32, previous, next),
            )? {
                return Err(Error::InvalidParameter);
            }
            previous
        } else {
            match self.update_shared_system_menu_flags(item.shared_system_slot, flags, mask)? {
                Some(shared) => (item.state & !STATE_BITS) | (shared & STATE_BITS),
                None => item.state,
            }
        };
        let previous = state & mask;
        let next = flags & mask;
        let updated = Item { state: (item.state & !mask) | next, ..item };
        if updated.state != item.state {
            self.with_published_menu_edit(transfer::MenuTreeEdit {
                menu, index, replacing: true, item: Some(updated),
            }, None, |user| {
                if (item.state ^ updated.state) & BREAK_BITS != 0 {
                    user.edit_menu_item(menu, index, Some(item), Some(updated))
                } else {
                    user.menus.menu_mut(menu)?.items[index] = Some(updated);
                    Ok(())
                }
            })?;
        }
        if self.menu_popup.is_some_and(|popup| popup.bar_item == Some((menu, index as u32)))
            && mask & AVAILABILITY_BITS != 0
            && !updated.enabled()
        {
            self.end_menu();
        } else if let Some(popup) = self.tracked_popup_for_menu(menu).filter(|_| {
            mask & (AVAILABILITY_BITS | MF_CHECKED) != 0 || (previous ^ next) & MF_HILITE != 0
        }) {
            self.invalidate_rect(popup.window, None, true)?;
        }
        if (previous ^ next) & MF_HILITE != 0 {
            if let Some(owner) = self.windows.iter_mut().flatten().find(|window| window.menu == Some(menu)) {
                owner.non_client_dirty = true;
                self.new_message = true;
            }
        }
        Ok(previous)
    }

    pub fn get_menu(&self, window: WindowHandle) -> Result<Option<MenuHandle>, Error> {
        Ok(self.window(window)?.menu)
    }

    pub(crate) fn set_shared_system_menu_slot(
        &mut self, menu: MenuHandle, position: usize, slot: usize,
    ) -> Result<(), Error> {
        self.menus.menu_mut(menu)?.items[position].as_mut()
            .ok_or(Error::InvalidParameter)?.shared_system_slot = Some(slot);
        Ok(())
    }

    pub(crate) fn shared_system_menu_slot(&self, menu: MenuHandle, position: u32) -> Option<usize> {
        self.menus.menu(menu).ok()?.items.get(position as usize)?.as_ref()?.shared_system_slot
    }

    pub(crate) fn system_popup_item_kind(
        &self, menu: MenuHandle, position: u32, remote: crate::SystemMenuItem, slot: usize,
    ) -> Option<MenuItemKind> {
        self.menus.menu(menu).ok()?.items.get(position as usize)?.as_ref()?
            .kind_for_shared_entry(remote, slot)
    }

    pub(crate) fn popup_item_at_index(
        &self, menu: MenuHandle, position: u32,
    ) -> Result<Option<MenuItem<'_>>, Error> {
        let node = self.menus.menu(menu)?;
        let Some(item) = node.items.get(position as usize).and_then(Option::as_ref) else {
            return Ok(None);
        };
        let mut view = item.view();
        if let Some(slot) = item.shared_system_slot {
            if let Some(items) = self.shared_system_menu_order(menu)? {
                let Some(entry) = items.iter().flatten().find(|entry| entry.id as usize == slot) else {
                    return Ok(None);
                };
                view.apply_shared_flags(entry.item.flags);
                let Some(kind) = item.kind_for_shared_entry(entry.item, slot) else {
                    return Ok(None);
                };
                view.kind = kind;
            }
        }
        Ok(Some(view))
    }

    pub(crate) fn sync_shared_system_menu_layout(&mut self, menu: MenuHandle) -> Result<(), Error> {
        self.sync_shared_system_menu_structure(menu)
    }

    pub(crate) fn sync_shared_system_menu_structure(&mut self, menu: MenuHandle) -> Result<(), Error> {
        let target = if menu == MenuHandle::DEFAULT_SYSTEM_ROOT {
            self.get_sub_menu(menu, 0)?.unwrap_or(menu)
        } else {
            menu
        };
        if let Some(shared) = self.shared_system_menu_order(target)? {
            self.apply_shared_system_menu_structure(target, &shared)?;
        }
        Ok(())
    }

    fn remove_system_item_locally(
        &mut self, menu: MenuHandle, index: usize, item: Item, slot: usize,
    ) -> Result<(), Error> {
        self.edit_menu_item(menu, index, Some(item), None)?;
        if slot < crate::SYSTEM_MENU_FLAG_COUNT {
            self.menus.removed_system_items |= 1 << slot;
        }
        Ok(())
    }

    fn materialize_shared_menu_item(
        &mut self, entry: crate::SystemMenuEntry, previous: Option<Item>,
    ) -> Result<Option<Item>, Error> {
        let slot = entry.id as usize;
        let label = Name::new(entry.item.label(slot))?;
        let kind = if let Some(asset) = entry.item.bitmap {
            match previous.and_then(|item| item.kind_for_shared_entry(entry.item, slot)) {
                Some(kind) => kind,
                None => {
                    let Some(kind) = self.read_shared_system_menu_bitmap(asset)? else { return Ok(None) };
                    kind
                }
            }
        } else if let Some(tree) = entry.item.tree_id {
            let popup = match previous.filter(|old| old.shared_tree == Some(tree)).and_then(Item::popup) {
                Some(popup) => popup,
                None => {
                    let Some(popup) = self.read_shared_system_menu_tree(tree)? else { return Ok(None) };
                    popup
                }
            };
            MenuItemKind::Popup(popup)
        } else {
            entry.item.item_kind(slot)
        };
        let bar_size = previous.and_then(|item| item.bar_size);
        Ok(Some(Item {
            kind, label, state: entry.item.flags, bar_size,
            shared_system_slot: Some(slot), shared_tree: entry.item.tree_id,
        }))
    }

    fn apply_shared_system_menu_structure(
        &mut self, menu: MenuHandle, shared: &crate::SystemMenuOrder,
    ) -> Result<(), Error> {
        let len = self.menus.menu(menu)?.len;
        for index in (0..len).rev() {
            let item = self.menus.menu(menu)?.items[index].unwrap();
            let Some(slot) = item.shared_system_slot else { continue };
            let Some(entry) = shared.iter().flatten().find(|entry| entry.id as usize == slot) else {
                self.remove_system_item_locally(menu, index, item, slot)?;
                continue;
            };
            let Some(updated) = self.materialize_shared_menu_item(*entry, Some(item))? else {
                self.remove_system_item_locally(menu, index, item, slot)?;
                continue;
            };
            if updated.kind != item.kind || (updated.state ^ item.state) & BREAK_BITS != 0 {
                if let Err(error) = self.edit_menu_item(menu, index, Some(item), Some(updated)) {
                    if let Some(popup) = updated.popup().filter(|&popup| Some(popup) != item.popup()) {
                        self.menus.destroy_tree(popup);
                    }
                    return Err(error);
                }
            } else {
                self.menus.menu_mut(menu)?.items[index] = Some(updated);
            }
        }
        for (index, entry) in shared.iter().flatten().enumerate() {
            let slot = entry.id as usize;
            if slot < crate::SYSTEM_MENU_FLAG_COUNT && self.menus.removed_system_items & (1 << slot) == 0 {
                continue;
            }
            let node = self.menus.menu(menu)?;
            if node.items.iter().flatten().any(|item| item.shared_system_slot == Some(slot)) {
                continue;
            }
            if node.len == MAX_ITEMS {
                return Err(Error::Capacity);
            }
            let before = node.items[..node.len].iter().position(|item| {
                item.and_then(|item| item.shared_system_slot).is_some_and(|id| {
                    shared[index + 1..].iter().flatten().any(|later| later.id as usize == id)
                })
            }).unwrap_or(node.len);
            let Some(item) = self.materialize_shared_menu_item(*entry, None)? else { continue };
            if let Err(error) = self.edit_menu_item(menu, before, None, Some(item)) {
                if let Some(popup) = item.popup() {
                    self.menus.destroy_tree(popup);
                }
                return Err(error);
            }
            if slot < crate::SYSTEM_MENU_FLAG_COUNT {
                self.menus.removed_system_items &= !(1 << slot);
            }
        }
        Ok(())
    }

    pub fn set_menu(
        &mut self,
        window: WindowHandle,
        menu: Option<MenuHandle>,
    ) -> Result<Option<MenuHandle>, Error> {
        self.set_menu_with_display(window, menu, None)
    }

    /// Attach the menu and repaint the visible frame before returning.
    pub fn set_menu_on_display(
        &mut self,
        window: WindowHandle,
        menu: Option<MenuHandle>,
        gdi: &mut Gdi<'_>,
        dc: DcHandle,
    ) -> Result<Option<MenuHandle>, Error> {
        self.set_menu_with_display(window, menu, Some((gdi, dc)))
    }

    /// USER.158 returns a Boolean instead of the previous menu handle.
    pub fn set_menu_oem(
        &mut self,
        window: WindowHandle,
        menu: Option<MenuHandle>,
        gdi: &mut Gdi<'_>,
        dc: DcHandle,
    ) -> bool {
        let Ok(node) = self.window(window) else { return false };
        if node.class.is_none() || node.is_child_window() || node.destroying
            || self.check_client_layout_change(window).is_err()
        {
            return false;
        }
        let visible = self.is_window_visible(window);
        if node.menu != menu {
            if menu.is_some_and(|menu| self.check_menu_attachment(menu).is_err())
                || self.freeze_menu_bar_height(window).is_err()
            {
                return false;
            }
            let Ok(node) = self.window_mut(window) else { return false };
            node.menu = menu;
            if let Some(layout) = node.pending_menu_layout.as_mut() {
                layout.apply_on_show = !visible;
            }
            if self.menu_popup.is_some_and(|popup| popup.owner == window) {
                self.end_menu();
            }
        }
        if visible {
            // The common OEM helper reports success once the menu has been stored.
            let _ = self.draw_menu_bar_oem(window, gdi, dc);
        }
        true
    }

    #[inline(never)]
    fn set_menu_with_display(
        &mut self,
        window: WindowHandle,
        menu: Option<MenuHandle>,
        mut display: Option<(&mut Gdi<'_>, DcHandle)>,
    ) -> Result<Option<MenuHandle>, Error> {
        self.check_client_layout_change(window)?;
        let node = self.window(window)?;
        let previous = node.menu;
        if window == WindowHandle::DESKTOP
            || node.class.is_none()
            || node.parent != WindowHandle::DESKTOP
            || node.destroying
        {
            return Err(Error::InvalidWindow);
        }
        if let Some(menu) = menu {
            if Some(menu) != previous {
                self.check_menu_attachment(menu)?;
            }
        }
        if let Some((gdi, dc)) = display.as_ref() {
            if node.non_client_painting {
                return Err(dcpu32_gdi::Error::InUse.into());
            }
            gdi.dc_from_raw(dc.raw())?;
        }
        let previous_bounds = self.client_screen_rect(window)?;
        let descendants = self.snapshot_descendant_origins(window);
        let render = display.as_mut().map(|(gdi, dc)| (&mut **gdi, *dc));
        let committed_origin = if menu != previous {
            self.with_preserved_client_pixels(window, render, |user| {
                let node = user.window_mut(window)?;
                let pending = node.pending_menu_layout.take();
                node.menu = menu;
                if let Err(error) = user.calculate_non_client(window) {
                    if let Ok(node) = user.window_mut(window) {
                        node.menu = previous;
                        node.pending_menu_layout = pending;
                    }
                    return Err(error);
                }
                if user.menu_popup.is_some_and(|popup| popup.owner == window) {
                    user.end_menu();
                }
                user.invalidate_desktop();
                user.publish_changed_client_bounds(window, previous_bounds)
            })?
        } else {
            self.commit_menu_layout(window, render)?;
            self.publish_changed_client_bounds(window, previous_bounds)?
        };
        if let Some((gdi, dc)) = display {
            self.paint_committed_menu_layout(window, gdi, dc, false)?;
        } else {
            self.notify_menu_layout(window)?;
        }
        self.notify_descendant_moves(&descendants, crate::windows::origin(previous_bounds), committed_origin);
        Ok(previous)
    }

    pub(crate) fn destroy_window_menu(&mut self, window: WindowHandle) -> Result<(), Error> {
        if let Some(menu) = self.window_mut(window)?.menu.take() {
            self.menus.destroy_tree(menu);
        }
        self.clear_system_menu(window)
    }

    fn menu_is_attached(&self, menu: MenuHandle) -> bool {
        self.menus.child_system == Some(menu)
            || self.menus.default_system == Some(menu)
            || self.menus.parent(menu).is_some()
            || self
                .windows
                .iter()
                .flatten()
                .any(|window| window.menu == Some(menu) || window.system_menu == Some(menu))
    }

    pub(crate) fn check_menu_attachment(&self, menu: MenuHandle) -> Result<(), Error> {
        self.menus.index(menu)?;
        if self.menu_is_attached(menu) {
            return Err(Error::InvalidParameter);
        }
        Ok(())
    }

    pub fn hilite_menu_item(
        &mut self,
        window: WindowHandle,
        menu: MenuHandle,
        selector: MenuSelector,
        highlight: bool,
    ) -> Result<bool, Error> {
        let index = self.menu_highlight_index(window, menu, selector)?;
        self.set_menu_bar_highlight(menu, index, highlight)?;
        Ok(highlight)
    }

    /// Apply a highlight transition to the visible menu item before returning.
    pub fn hilite_menu_item_on_display(
        &mut self,
        window: WindowHandle,
        menu: MenuHandle,
        selector: MenuSelector,
        highlight: bool,
        gdi: &mut Gdi<'_>,
        display: dcpu32_gdi::DcHandle,
    ) -> Result<bool, Error> {
        let index = self.menu_highlight_index(window, menu, selector)?;
        let position = index as u32;
        let changed = self.menu_item_highlighted(menu, position) != highlight;
        if changed && self.is_window_content_displayed(window) && !self.is_iconic(window) {
            let popup = self.tracked_popup_for_menu(menu).filter(|popup| popup.is_dropdown());
            let cell = if let Some(popup) = popup {
                self.popup_highlight_cell(popup, window, position)?
            } else {
                let item = self.menu_item(menu, MenuSelector::Position(position))?;
                let has_content = item.kind.bitmap().is_some() || !item.label.is_empty();
                let tracked = self.menu_popup.is_some_and(|p| p.bar_item == Some((menu, position)));
                let bounds = self.menu_bar_bounds(window)?;
                self.menu_bar_cell(window, menu, position)?.filter(|_| !tracked && has_content)
                    .map(|mut cell| {
                        // OEM 02:14EB reserves the last pixel when an item spans the bar width.
                        if cell.left == bounds.left && cell.right == bounds.right {
                            cell.right -= 1;
                        }
                        cell.bottom = cell.bottom.min(bounds.bottom - 1);
                        cell
                    })
            };
            if let Some(cell) = cell.filter(|cell| !cell.is_empty()) {
                let visible = if popup.is_some() {
                    self.visible_window_region(window, cell)?
                } else {
                    self.visible_frame_region(window, cell, false)?
                };
                if visible.kind() != dcpu32_gdi::RegionKind::Empty {
                    crate::paint::with_client_dc(gdi, display, Point::default(), &visible, |gdi, dc| {
                        gdi.pat_blt(dc, cell, dcpu32_gdi::Rop3::DSTINVERT)
                    })?;
                }
            }
        }
        self.set_menu_bar_highlight(menu, index, highlight)?;
        Ok(highlight)
    }

    fn menu_highlight_index(
        &mut self, window: WindowHandle, menu: MenuHandle, selector: MenuSelector,
    ) -> Result<usize, Error> {
        // OEM 03:04E3 validates the window, then uses the supplied menu independently.
        self.window(window)?;
        self.sync_shared_system_menu_structure(menu)?;
        Ok(match selector {
            MenuSelector::Position(_) => self.menus.select(menu, selector)?.1,
            MenuSelector::Command(command) => {
                self.menus
                    .find_bar_command(menu, command)
                    .ok_or(Error::InvalidParameter)?
                    .top
            }
        })
    }

    fn set_menu_bar_highlight(&mut self, menu: MenuHandle, index: usize, highlight: bool) -> Result<(), Error> {
        let flags = if highlight { MF_HILITE } else { 0 };
        self.set_menu_state(menu, index, flags, MF_HILITE)?;
        Ok(())
    }

    pub(crate) fn begin_accelerator_menu_highlight(
        &mut self,
        menu: MenuHandle,
        command: u32,
    ) -> Result<Option<MenuItemKind>, Error> {
        let Some(found) = self.menus.find_bar_command(menu, command) else {
            return Ok(None);
        };
        let kind = self.menus.menu(menu)?.items[found.top].unwrap().kind;
        // A retained separator ID participates in lookup without a visual cue.
        if kind.is_separator() {
            return Ok(None);
        }
        self.set_menu_bar_highlight(menu, found.top, true)?;
        Ok(Some(kind))
    }

    pub(crate) fn end_accelerator_menu_highlight(
        &mut self,
        menu: MenuHandle,
        highlighted: MenuItemKind,
    ) -> Result<(), Error> {
        let Ok(node) = self.menus.menu(menu) else {
            return Ok(());
        };
        // The callback may have detached the bar or removed the nested command.
        let index = node.items[..node.len].iter().rposition(|item| item.is_some_and(|item| {
            if let Some(popup) = highlighted.popup() {
                item.kind.popup() == Some(popup)
            } else {
                item.kind.command() == highlighted.command()
            }
        }));
        if let Some(index) = index {
            self.set_menu_bar_highlight(menu, index, false)?;
        }
        Ok(())
    }

    pub(crate) fn menu_item_highlighted(&self, menu: MenuHandle, position: u32) -> bool {
        self.menus.menu(menu).ok()
            .and_then(|menu| menu.items.get(position as usize))
            .and_then(Option::as_ref)
            .is_some_and(|item| item.state & MF_HILITE != 0)
    }

    pub(crate) fn initialize_accelerator_menu(
        &mut self,
        window: WindowHandle,
        command: u32,
    ) -> Result<bool, Error> {
        let Some(menu) = self.get_menu(window)? else {
            return Ok(true);
        };
        if self.menus.find_bar_command(menu, command).is_none() {
            return Ok(true);
        }
        if !self.is_input_enabled(window) || self.get_capture().is_some() {
            return Ok(false);
        }
        self.send_message(window, WM_INITMENU, menu.raw(), 0)?;
        let Some(menu) = self.get_menu(window).ok().flatten() else {
            return Ok(false);
        };
        let Some(found) = self.menus.find_bar_command(menu, command) else {
            return Ok(false);
        };
        if let Some(popup) = self.get_sub_menu(menu, found.top as u32)? {
            self.send_message(window, WM_INITMENUPOPUP, popup.raw(), found.top as i32)?;
        }
        Ok(self.is_input_enabled(window)
            && self.get_capture().is_none()
            && self
                .get_menu(window)
                .ok()
                .flatten()
                .and_then(|menu| self.menus.find_bar_command(menu, command))
                .is_some_and(|found| found.enabled))
    }
}

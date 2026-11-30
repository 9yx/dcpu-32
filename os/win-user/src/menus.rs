use crate::{
    resources::{ResourceId, Resources},
    Error, Name, User, WindowHandle, WM_INITMENU, WM_INITMENUPOPUP,
};

const MAX_MENUS: usize = 24;
const MAX_ITEMS: usize = 24;
const LABEL_BYTES: usize = 96;
const RT_MENU: ResourceId<'static> = ResourceId::Number(4);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(transparent)]
pub struct MenuHandle(u32);

impl MenuHandle {
    pub const fn raw(self) -> u32 {
        self.0
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MenuAvailability {
    Enabled,
    Disabled,
    Grayed,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MenuItemKind {
    Command(u32),
    Popup(MenuHandle),
    Separator,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MenuItem<'a> {
    pub kind: MenuItemKind,
    pub label: &'a [u8],
    pub availability: MenuAvailability,
    pub checked: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MenuSelector {
    Position(u32),
    Command(u32),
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
    availability: MenuAvailability,
    checked: bool,
    highlighted: bool,
}

impl Item {
    fn new(item: MenuItem<'_>) -> Result<Self, Error> {
        if item.kind == MenuItemKind::Separator
            && (!item.label.is_empty()
                || item.checked
                || item.availability != MenuAvailability::Enabled)
        {
            return Err(Error::InvalidParameter);
        }
        Ok(Self {
            kind: item.kind,
            label: Name::new(item.label)?,
            availability: item.availability,
            checked: item.checked,
            highlighted: false,
        })
    }

    fn popup(self) -> Option<MenuHandle> {
        match self.kind {
            MenuItemKind::Popup(popup) => Some(popup),
            _ => None,
        }
    }

    fn enabled(self) -> bool {
        self.availability == MenuAvailability::Enabled
    }
}

struct Menu {
    handle: MenuHandle,
    items: [Option<Item>; MAX_ITEMS],
    len: usize,
}

pub(crate) struct Menus {
    slots: [Option<Menu>; MAX_MENUS],
    next: u32,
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
        for (index, item) in menu.items[..menu.len].iter().flatten().enumerate() {
            if item.kind == MenuItemKind::Command(command) {
                return Some(Match {
                    menu: handle,
                    index,
                    top: index,
                    enabled: item.enabled(),
                });
            }
            if let Some(popup) = item.popup() {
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
}

impl User {
    #[inline(never)]
    pub fn create_menu(&mut self) -> Result<MenuHandle, Error> {
        let slot = self
            .menus
            .slots
            .iter_mut()
            .find(|slot| slot.is_none())
            .ok_or(Error::Capacity)?;
        let handle = MenuHandle(self.menus.next);
        self.menus.next = self.menus.next.checked_add(1).ok_or(Error::Capacity)?;
        *slot = Some(Menu {
            handle,
            items: [None; MAX_ITEMS],
            len: 0,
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
        if flags & !0x9b != 0 {
            return Err(Error::InvalidParameter);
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
            Some(id) => MenuItemKind::Command(id),
            None => MenuItemKind::Popup(self.load_menu_tree(bytes)?),
        };
        let separator = kind == MenuItemKind::Separator;
        let availability = if separator {
            MenuAvailability::Enabled
        } else {
            match flags & 3 {
                0 => MenuAvailability::Enabled,
                2 => MenuAvailability::Disabled,
                _ => MenuAvailability::Grayed,
            }
        };
        let node = self.menus.menu_mut(menu)?;
        node.items[node.len] = Some(Item {
            kind,
            label: label_name,
            availability,
            checked: !separator && flags & 8 != 0,
            highlighted: false,
        });
        node.len += 1;
        Ok(flags & 0x80 != 0)
    }

    pub fn change_menu(
        &mut self,
        root: MenuHandle,
        change: MenuChange<'_>,
    ) -> Result<(), Error> {
        let (menu, index, item, insert) = match change {
            MenuChange::Append(item) => (
                root,
                self.menus.menu(root)?.len,
                Some(Item::new(item)?),
                true,
            ),
            MenuChange::Insert(selector, item) => {
                let (menu, index) = self.menus.select(root, selector)?;
                (menu, index, Some(Item::new(item)?), true)
            }
            MenuChange::Replace(selector, item) => {
                let (menu, index) = self.menus.select(root, selector)?;
                (menu, index, Some(Item::new(item)?), false)
            }
            MenuChange::Delete(selector) => {
                let (menu, index) = self.menus.select(root, selector)?;
                (menu, index, None, false)
            }
        };
        let node = self.menus.menu(menu)?;
        if insert && node.len == MAX_ITEMS {
            return Err(Error::Capacity);
        }
        let old_popup = if insert {
            None
        } else {
            node.items[index].and_then(Item::popup)
        };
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
        let node = self.menus.menu_mut(menu)?;
        if insert {
            node.items.copy_within(index..node.len, index + 1);
            node.len += 1;
        }
        if let Some(item) = item {
            node.items[index] = Some(item);
        } else {
            node.items.copy_within(index + 1..node.len, index);
            node.len -= 1;
            node.items[node.len] = None;
        }
        if let Some(popup) = old_popup.filter(|&popup| Some(popup) != new_popup) {
            self.menus.destroy_tree(popup);
        }
        if self.menu_popup.is_some_and(|popup| {
            popup.bar_item.is_some_and(|(root, _)| root == menu) || popup.menu == menu
        }) {
            self.end_menu();
        }
        Ok(())
    }

    pub fn menu_item(
        &self,
        menu: MenuHandle,
        selector: MenuSelector,
    ) -> Result<MenuItem<'_>, Error> {
        let (menu, index) = self.menus.select(menu, selector)?;
        let item = self.menus.menu(menu)?.items[index].as_ref().unwrap();
        Ok(MenuItem {
            kind: item.kind,
            label: item.label.as_bytes(),
            availability: item.availability,
            checked: item.checked,
        })
    }

    pub fn get_menu_string(
        &self,
        menu: MenuHandle,
        selector: MenuSelector,
        output: &mut [u8],
    ) -> Result<u32, Error> {
        let item = self.menu_item(menu, selector)?;
        Ok(crate::resources::copy_c_string(item.label, output))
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
        let (menu, index) = self.menus.select(menu, selector)?;
        let item = self.menus.menu_mut(menu)?.items[index].as_mut().unwrap();
        if item.kind == MenuItemKind::Separator {
            return Err(Error::InvalidParameter);
        }
        let previous = core::mem::replace(&mut item.checked, checked);
        if let Some(popup) = self.menu_popup.filter(|popup| popup.menu == menu) {
            self.invalidate_rect(popup.window, None, true)?;
        }
        Ok(previous)
    }

    pub fn enable_menu_item(
        &mut self,
        menu: MenuHandle,
        selector: MenuSelector,
        state: MenuAvailability,
    ) -> Result<MenuAvailability, Error> {
        let (menu, index) = self.menus.select(menu, selector)?;
        let item = self.menus.menu_mut(menu)?.items[index].as_mut().unwrap();
        if item.kind == MenuItemKind::Separator {
            return Err(Error::InvalidParameter);
        }
        let previous = core::mem::replace(&mut item.availability, state);
        if let Some(popup) = self.menu_popup {
            if popup.bar_item == Some((menu, index as u32))
                && state != MenuAvailability::Enabled
            {
                self.end_menu();
            } else if popup.menu == menu {
                self.invalidate_rect(popup.window, None, true)?;
            }
        }
        Ok(previous)
    }

    pub fn get_menu(&self, window: WindowHandle) -> Result<Option<MenuHandle>, Error> {
        Ok(self.window(window)?.menu)
    }

    pub fn set_menu(
        &mut self,
        window: WindowHandle,
        menu: Option<MenuHandle>,
    ) -> Result<Option<MenuHandle>, Error> {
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
            self.menus.index(menu)?;
            if Some(menu) != previous && self.menu_is_attached(menu) {
                return Err(Error::InvalidParameter);
            }
        }
        if menu != previous {
            self.window_mut(window)?.menu = menu;
            if let Err(error) = self.validate_child_geometry(window) {
                self.window_mut(window)?.menu = previous;
                return Err(error);
            }
            if self.menu_popup.is_some_and(|popup| popup.owner == window) {
                self.end_menu();
            }
            self.invalidate_desktop();
        }
        Ok(previous)
    }

    pub(crate) fn destroy_window_menu(&mut self, window: WindowHandle) -> Result<(), Error> {
        if let Some(menu) = self.window_mut(window)?.menu.take() {
            self.menus.destroy_tree(menu);
        }
        self.clear_system_menu(window)
    }

    fn menu_is_attached(&self, menu: MenuHandle) -> bool {
        self.menus.parent(menu).is_some()
            || self
                .windows
                .iter()
                .flatten()
                .any(|window| window.menu == Some(menu) || window.system_menu == Some(menu))
    }

    pub fn hilite_menu_item(
        &mut self,
        window: WindowHandle,
        menu: MenuHandle,
        selector: MenuSelector,
        highlight: bool,
    ) -> Result<bool, Error> {
        if self.get_menu(window)? != Some(menu) {
            return Err(Error::InvalidMenu);
        }
        let index = match selector {
            MenuSelector::Position(_) => self.menus.select(menu, selector)?.1,
            MenuSelector::Command(command) => {
                self.menus
                    .find_command(menu, command)
                    .ok_or(Error::InvalidParameter)?
                    .top
            }
        };
        let item = self.menus.menu_mut(menu)?.items[index].as_mut().unwrap();
        if item.kind == MenuItemKind::Separator {
            return Err(Error::InvalidParameter);
        }
        if item.highlighted != highlight {
            item.highlighted = highlight;
            self.window_mut(window)?.non_client_dirty = true;
            self.new_message = true;
        }
        Ok(highlight)
    }

    pub(crate) fn menu_item_highlighted(&self, menu: MenuHandle, position: u32) -> bool {
        self.menus
            .menu(menu)
            .ok()
            .and_then(|menu| menu.items[..menu.len].get(position as usize))
            .and_then(Option::as_ref)
            .is_some_and(|item| item.highlighted)
    }

    pub(crate) fn initialize_accelerator_menu(
        &mut self,
        window: WindowHandle,
        command: u32,
    ) -> Result<bool, Error> {
        let Some(menu) = self.get_menu(window)? else {
            return Ok(true);
        };
        if self.menus.find_command(menu, command).is_none() {
            return Ok(true);
        }
        if !self.is_window_enabled(window) || self.get_capture().is_some() {
            return Ok(false);
        }
        self.send_message(window, WM_INITMENU, menu.raw(), 0)?;
        let Some(menu) = self.get_menu(window).ok().flatten() else {
            return Ok(false);
        };
        let Some(found) = self.menus.find_command(menu, command) else {
            return Ok(false);
        };
        if let Some(popup) = self.get_sub_menu(menu, found.top as u32)? {
            self.send_message(window, WM_INITMENUPOPUP, popup.raw(), found.top as i32)?;
        }
        Ok(self.is_window_enabled(window)
            && self.get_capture().is_none()
            && self
                .get_menu(window)
                .ok()
                .flatten()
                .and_then(|menu| self.menus.find_command(menu, command))
                .is_some_and(|found| found.enabled))
    }
}

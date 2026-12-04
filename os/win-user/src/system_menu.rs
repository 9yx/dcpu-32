use crate::{
    menus::{LABEL_BYTES, STATE_BITS},
    Error, MenuAvailability, MenuChange, MenuHandle, MenuItem, MenuItemKind, MenuSelector, User,
    Name, WindowHandle, WS_SIZEBOX,
};

pub const SC_SIZE: u32 = 0xf000;
pub const SC_MOVE: u32 = 0xf010;
pub const SC_ICON: u32 = 0xf020;
pub const SC_ZOOM: u32 = 0xf030;
pub const SC_CLOSE: u32 = 0xf060;
pub const SC_MOUSEMENU: u32 = 0xf090;
pub const SC_KEYMENU: u32 = 0xf100;

pub(crate) const SYSTEM_COMMANDS: [(u32, &[u8]); 5] = [
    (SC_SIZE, b"Size"),
    (SC_MOVE, b"Move"),
    (SC_ICON, b"Icon"),
    (SC_ZOOM, b"Zoom"),
    (SC_CLOSE, b"Close"),
];

pub const SYSTEM_MENU_FLAG_COUNT: usize = SYSTEM_COMMANDS.len() + 1;
pub const SYSTEM_MENU_LABEL_BYTES: usize = LABEL_BYTES;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SystemMenuCommand {
    Command(u32),
    Separator,
    SeparatorWithId(u32),
}

impl SystemMenuCommand {
    pub(crate) fn from_item_kind(kind: MenuItemKind) -> Option<Self> {
        match kind {
            MenuItemKind::Command(id) => Some(Self::Command(id)),
            MenuItemKind::Separator => Some(Self::Separator),
            MenuItemKind::SeparatorWithId(id) => Some(Self::SeparatorWithId(id)),
            _ => None,
        }
    }

    fn item_kind(self) -> MenuItemKind {
        match self {
            Self::Command(id) => MenuItemKind::Command(id),
            Self::Separator => MenuItemKind::Separator,
            Self::SeparatorWithId(id) => MenuItemKind::SeparatorWithId(id),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SystemMenuBitmap {
    Command(u32),
    Popup(u32),
}

impl SystemMenuBitmap {
    pub(crate) fn id(self) -> u32 {
        match self { Self::Command(id) | Self::Popup(id) => id }
    }

    fn split(self, packet: &[u8]) -> Result<(u32, &[u8], Option<&[u8]>), Error> {
        let (header, bytes) = packet.split_first_chunk::<4>().ok_or(Error::InvalidParameter)?;
        let value = u32::from_le_bytes(*header);
        match self {
            Self::Command(_) => Ok((value, bytes, None)),
            Self::Popup(_) => {
                let (bitmap, tree) = bytes.split_at_checked(value as usize).ok_or(Error::InvalidParameter)?;
                Ok((0, bitmap, Some(tree)))
            }
        }
    }
}

#[derive(Clone, Copy)]
pub struct SystemMenuItem {
    pub flags: u32,
    pub removed: bool,
    pub command: Option<SystemMenuCommand>,
    pub tree_id: Option<u32>,
    pub bitmap: Option<SystemMenuBitmap>,
    label: Option<Name<LABEL_BYTES>>,
}

impl SystemMenuItem {
    pub const EMPTY: Self = Self { flags: 0, removed: false, command: None, tree_id: None, bitmap: None, label: None };
    pub const REMOVED: Self = Self { removed: true, ..Self::EMPTY };

    pub fn new(flags: u32, label: Option<&[u8]>) -> Result<Self, Error> {
        Ok(Self { flags, label: label.map(Name::new).transpose()?, ..Self::EMPTY })
    }

    pub fn label(&self, slot: usize) -> &[u8] {
        self.label.as_ref().map(Name::as_bytes).unwrap_or_else(|| {
            SYSTEM_COMMANDS.get(slot).map_or(&b" "[..], |&(_, name)| name)
        })
    }

    pub(crate) fn item_kind(self, slot: usize) -> MenuItemKind {
        self.command.map(SystemMenuCommand::item_kind).unwrap_or_else(|| {
            MenuItemKind::Command(SYSTEM_COMMANDS.get(slot).map_or(SC_CLOSE, |&(id, _)| id))
        })
    }
}

#[derive(Clone, Copy)]
pub struct SystemMenuEntry {
    pub id: u32,
    pub item: SystemMenuItem,
}

pub const SYSTEM_MENU_MAX_ITEMS: usize = crate::menus::MAX_ITEMS;
pub type SystemMenuOrder = [Option<SystemMenuEntry>; SYSTEM_MENU_MAX_ITEMS];

pub enum SystemMenuEdit<'a> {
    Insert(Option<u32>, SystemMenuCommand, u32, &'a [u8]),
    Remove(u32),
    Flags(u32, u32, u32),
    Replace(SystemMenuEntry, SystemMenuCommand, u32, &'a [u8]),
}

#[derive(Clone, Copy)]
pub enum SystemMenuTreeEdit {
    Insert(Option<u32>),
    Replace(SystemMenuEntry),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SystemMenuPayload {
    Tree,
    BitmapCommand,
    BitmapPopup,
}

#[derive(Clone, Copy)]
pub struct SystemMenuSession {
    /// Lend a workspace for one operation. Nested calls need independent storage.
    pub with_workspace: fn(&mut dyn FnMut(&mut [u8])) -> Result<(), Error>,
    pub read_order: fn(bool) -> Result<SystemMenuOrder, Error>,
    pub read_tree: fn(u32, &mut [u8]) -> Result<Option<usize>, Error>,
    pub write_payload: fn(bool, SystemMenuTreeEdit, SystemMenuPayload, u32, &[u8], &[u8]) -> Result<(u32, u32), Error>,
    pub edit_order: fn(bool, SystemMenuEdit<'_>) -> Result<bool, Error>,
    pub read_flags: fn() -> Result<[u32; SYSTEM_MENU_FLAG_COUNT], Error>,
    /// Return false if the state no longer matches the expected flags.
    pub replace_flags: fn(usize, u32, u32) -> Result<bool, Error>,
    pub read_items: fn() -> Result<[SystemMenuItem; SYSTEM_MENU_FLAG_COUNT], Error>,
    pub replace_item: fn(usize, u32, u32, &[u8]) -> Result<bool, Error>,
    pub remove_item: fn(usize) -> Result<(), Error>,
    pub replace_command: fn(usize, u32, u32, Option<SystemMenuCommand>, SystemMenuCommand, &[u8])
        -> Result<bool, Error>,
}

impl SystemMenuSession {
    pub(crate) fn workspace<T>(
        self, operation: impl FnOnce(&mut [u8]) -> Result<T, Error>,
    ) -> Result<T, Error> {
        let mut operation = Some(operation);
        let mut result = None;
        (self.with_workspace)(&mut |bytes| {
            if let Some(operation) = operation.take() {
                result = Some(operation(bytes));
            }
        })?;
        result.ok_or(Error::InvalidParameter)?
    }
}

impl User {
    pub const fn with_system_menu_session(mut self, session: SystemMenuSession) -> Self {
        self.system_menu_session = Some(session);
        self
    }

    pub(crate) fn shared_system_menu_order(
        &self, menu: MenuHandle,
    ) -> Result<Option<SystemMenuOrder>, Error> {
        let child = match menu {
            MenuHandle::DEFAULT_SYSTEM_ROOT | MenuHandle::DEFAULT_SYSTEM_POPUP
                if self.menus.default_system.is_some() => false,
            MenuHandle::CHILD_SYSTEM if self.menus.child_system.is_some() => true,
            _ => return Ok(None),
        };
        self.system_menu_session.map(|session| (session.read_order)(child)).transpose()
    }

    pub(crate) fn read_shared_system_menu_tree(&mut self, id: u32) -> Result<Option<MenuHandle>, Error> {
        let session = self.system_menu_session.ok_or(Error::InvalidParameter)?;
        session.workspace(|bytes| {
            let Some(len) = (session.read_tree)(id, bytes)? else { return Ok(None) };
            let input = bytes.get(..len).ok_or(Error::InvalidParameter)?;
            match self.decode_shared_menu_tree(input, id, 0) {
                Ok(menu) => Ok(Some(menu)),
                // A malformed tree must not prevent neighboring rows from being used.
                Err(Error::InvalidParameter) => Ok(None),
                Err(error) => Err(error),
            }
        })
    }

    pub(crate) fn read_shared_system_menu_bitmap(
        &mut self, asset: SystemMenuBitmap,
    ) -> Result<Option<MenuItemKind>, Error> {
        let session = self.system_menu_session.ok_or(Error::InvalidParameter)?;
        session.workspace(|bytes| {
            let Some(len) = (session.read_tree)(asset.id(), bytes)? else { return Ok(None) };
            let input = bytes.get(..len).ok_or(Error::InvalidParameter)?;
            let Ok((id, bitmap, tree)) = asset.split(input) else { return Ok(None) };
            let Ok((info, _)) = dcpu32_gdi::decode_bitmap_packet(bitmap) else { return Ok(None) };
            let size = crate::Point::new(
                i32::try_from(info.width).map_err(|_| Error::InvalidParameter)?,
                i32::try_from(info.height).map_err(|_| Error::InvalidParameter)?,
            );
            let bitmap = crate::SharedMenuBitmap { source: crate::menus::MenuBitmapSource::Session(asset), size };
            if let Some(tree) = tree {
                return match self.decode_shared_menu_tree(tree, asset.id(), len - tree.len()) {
                    Ok(menu) => Ok(Some(MenuItemKind::SharedBitmapPopup(menu, bitmap))),
                    Err(Error::InvalidParameter) => Ok(None),
                    Err(error) => Err(error),
                };
            }
            Ok(Some(MenuItemKind::SharedBitmapCommand(id, bitmap)))
        })
    }

    pub(crate) fn read_shared_bitmap_popup_prefix(
        &self, id: u32, packet: &mut [u8],
    ) -> Result<usize, Error> {
        let session = self.system_menu_session.ok_or(Error::InvalidParameter)?;
        let len = (session.read_tree)(id, packet)?.ok_or(Error::InvalidParameter)?;
        let input = packet.get(..len).ok_or(Error::InvalidParameter)?;
        let (_, bitmap, _) = SystemMenuBitmap::Popup(id).split(input)?;
        Ok(4 + bitmap.len())
    }

    pub(crate) fn draw_shared_system_menu_bitmap(
        &self, source: crate::menus::MenuBitmapSource, gdi: &mut dcpu32_gdi::Gdi<'_>,
        target: dcpu32_gdi::DcHandle, destination: crate::Rect,
    ) {
        let Some(session) = self.system_menu_session else { return };
        let _ = session.workspace(|bytes| {
            let packet = self.read_menu_bitmap_packet(source, bytes)?;
            gdi.copy_bitmap_packet(target, destination, packet)?;
            Ok(())
        });
    }

    pub(crate) fn read_menu_bitmap_packet<'a>(
        &self, source: crate::menus::MenuBitmapSource, bytes: &'a mut [u8],
    ) -> Result<&'a [u8], Error> {
        use crate::menus::MenuBitmapSource;
        let session = self.system_menu_session.ok_or(Error::InvalidParameter)?;
        let id = match source {
            MenuBitmapSource::Session(asset) => asset.id(),
            MenuBitmapSource::Tree { payload, .. } => payload,
            MenuBitmapSource::Local(_) => return Err(Error::InvalidParameter),
        };
        let len = (session.read_tree)(id, bytes)?.ok_or(Error::InvalidParameter)?;
        let input = bytes.get(..len).ok_or(Error::InvalidParameter)?;
        match source {
            MenuBitmapSource::Session(asset) => asset.split(input).map(|(_, bitmap, _)| bitmap),
            MenuBitmapSource::Tree { start, len, .. } => {
                input.get(start..start.checked_add(len).ok_or(Error::InvalidParameter)?).ok_or(Error::InvalidParameter)
            }
            MenuBitmapSource::Local(_) => Err(Error::InvalidParameter),
        }
    }

    fn shared_menu_is_child(&self, menu: MenuHandle) -> Option<bool> {
        match menu {
            MenuHandle::DEFAULT_SYSTEM_POPUP if self.menus.default_system.is_some() => Some(false),
            MenuHandle::CHILD_SYSTEM if self.menus.child_system.is_some() => Some(true),
            _ => None,
        }
    }

    pub(crate) fn write_shared_system_menu_tree(
        &mut self, menu: MenuHandle, edit: SystemMenuTreeEdit, popup: MenuHandle, flags: u32,
        label: &[u8], gdi: Option<&dcpu32_gdi::Gdi<'_>>,
    ) -> Result<Option<(u32, u32)>, Error> {
        let Some((session, _)) = self.system_menu_session.zip(self.shared_menu_is_child(menu))
        else { return Ok(None) };
        session.workspace(|bytes| {
            let encoded = match gdi {
                Some(gdi) => self.encode_menu_tree_with_graphics(popup, gdi, bytes),
                None => self.encode_menu_tree(popup, bytes),
            };
            let len = match encoded {
                Ok(len) => len,
                Err(Error::Unsupported) => return Ok(None),
                Err(error) => return Err(error),
            };
            let result = self.write_shared_system_menu_packet(menu, edit, SystemMenuPayload::Tree, flags, label, &bytes[..len])?;
            if let Some((_, payload)) = result {
                self.bind_shared_menu_tree_bitmaps(popup, payload, 0, &bytes[..len])?;
            }
            Ok(result)
        })
    }

    pub(crate) fn write_shared_system_menu_packet(
        &self, menu: MenuHandle, edit: SystemMenuTreeEdit, kind: SystemMenuPayload,
        flags: u32, label: &[u8], packet: &[u8],
    ) -> Result<Option<(u32, u32)>, Error> {
        let Some((session, child)) = self.system_menu_session.zip(self.shared_menu_is_child(menu))
        else { return Ok(None) };
        (session.write_payload)(child, edit, kind, flags, label, packet).map(Some)
    }

    pub(crate) fn write_shared_system_menu_bitmap(
        &mut self, menu: MenuHandle, edit: SystemMenuTreeEdit, item: MenuItemKind, flags: u32,
        gdi: &dcpu32_gdi::Gdi<'_>,
    ) -> Result<Option<(u32, SystemMenuBitmap)>, Error> {
        let Some((session, _)) = self.system_menu_session.zip(self.shared_menu_is_child(menu))
        else { return Ok(None) };
        let (bitmap, popup, command) = match item {
            MenuItemKind::BitmapCommand(id, bitmap) => (bitmap, None, id),
            MenuItemKind::BitmapPopup(menu, bitmap) => (bitmap, Some(menu), 0),
            _ => return Ok(None),
        };
        session.workspace(|bytes| {
            let bitmap_len = gdi.encode_bitmap_packet(bitmap.handle(), bytes.get_mut(4..).ok_or(Error::Capacity)?)?.len();
            let size = 4 + bitmap_len;
            let (kind, len) = if let Some(popup) = popup {
                bytes[..4].copy_from_slice(&(bitmap_len as u32).to_le_bytes());
                let tree_len = self.encode_menu_tree_with_graphics(popup, gdi, &mut bytes[size..])?;
                (SystemMenuPayload::BitmapPopup, size + tree_len)
            } else {
                bytes[..4].copy_from_slice(&command.to_le_bytes());
                (SystemMenuPayload::BitmapCommand, size)
            };
            let result = self.write_shared_system_menu_packet(menu, edit, kind, flags, b"", &bytes[..len])?;
            if let Some((popup, (_, payload))) = popup.zip(result) {
                self.bind_shared_menu_tree_bitmaps(popup, payload, size, &bytes[size..len])?;
            }
            Ok(result.map(|(slot, id)| {
                let bitmap = if popup.is_some() { SystemMenuBitmap::Popup(id) } else { SystemMenuBitmap::Command(id) };
                (slot, bitmap)
            }))
        })
    }

    pub(crate) fn edit_ordered_system_menu(
        &self, menu: MenuHandle, change: SystemMenuEdit<'_>,
    ) -> Result<bool, Error> {
        self.system_menu_session.zip(self.shared_menu_is_child(menu))
            .map_or(Ok(false), |(session, child)| (session.edit_order)(child, change))
    }

    pub(crate) fn update_shared_system_menu_flags(
        &self, slot: Option<usize>, flags: u32, mask: u32,
    ) -> Result<Option<u32>, Error> {
        let Some((session, index)) = self.system_menu_session.zip(slot)
        else { return Ok(None) };
        let mask = mask & STATE_BITS;
        loop {
            let previous = (session.read_flags)()?[index];
            let updated = (previous & !mask) | (flags & mask);
            if updated == previous || (session.replace_flags)(index, previous, updated)? {
                return Ok(Some(previous));
            }
        }
    }

    pub(crate) fn remove_shared_system_menu_item(&self, slot: usize) -> Result<(), Error> {
        self.system_menu_session.map_or(Ok(()), |session| (session.remove_item)(slot))
    }

    /// Supply the numbers of arranged tiles and ordinary windows in the graphical session.
    pub const fn with_session_layout_counts(
        mut self, query: fn(&mut User) -> Result<(u32, u32), Error>,
    ) -> Self {
        self.session_layout_counts = Some(query);
        self
    }

    /// Opt in to the non-client system menu for an application window.
    pub fn set_system_menu_enabled(
        &mut self,
        window: WindowHandle,
        enabled: bool,
    ) -> Result<(), Error> {
        self.check_client_layout_change(window)?;
        let node = self.window(window)?;
        if node.class.is_none() || node.destroying {
            return Err(Error::InvalidWindow);
        }
        if node.system_menu_enabled == enabled {
            return Ok(());
        }
        let node = self.window_mut(window)?;
        let pending = node.pending_menu_layout.take();
        node.system_menu_enabled = enabled;
        if let Err(error) = self.calculate_non_client(window) {
            if let Ok(node) = self.window_mut(window) {
                node.system_menu_enabled = !enabled;
                node.pending_menu_layout = pending;
            }
            return Err(error);
        }
        if self.menu_popup.is_some_and(|popup| popup.owner == window) {
            self.end_menu();
        }
        if !enabled {
            self.clear_system_menu(window)?;
        }
        self.invalidate_desktop();
        Ok(())
    }

    /// Obtain the window-owned copy, or discard it so the defaults will be
    /// used the next time the system menu is requested.
    pub fn get_system_menu(
        &mut self,
        window: WindowHandle,
        revert: bool,
    ) -> Result<Option<MenuHandle>, Error> {
        let node = self.window(window)?;
        if !node.system_menu_enabled || node.destroying {
            return Ok(None);
        }
        if revert {
            self.clear_system_menu(window)?;
            return Ok(None);
        }
        if let Some(menu) = node.system_menu {
            return self.get_sub_menu(menu, 0);
        }
        let menu = self.create_menu()?;
        self.populate_system_menu(menu, None)?;
        self.window_mut(window)?.system_menu = Some(menu);
        self.get_sub_menu(menu, 0)
    }

    pub(crate) fn child_system_menu(&mut self) -> Result<MenuHandle, Error> {
        if let Some(menu) = self.menus.child_system {
            return Ok(menu);
        }
        // OEM RT_MENU 2 contains a single command with a one-space label.
        let menu = self.create_menu_with_handle(MenuHandle::CHILD_SYSTEM)?;
        self.populate_system_commands(menu, &[(SC_CLOSE, b" ")])?;
        self.menus.child_system = Some(menu);
        Ok(menu)
    }

    pub(crate) fn default_system_menu(&mut self) -> Result<MenuHandle, Error> {
        if let Some(menu) = self.menus.default_system {
            return Ok(menu);
        }
        let menu = self.create_menu_with_handle(MenuHandle::DEFAULT_SYSTEM_ROOT)?;
        self.populate_system_menu(menu, Some(MenuHandle::DEFAULT_SYSTEM_POPUP))?;
        self.menus.default_system = Some(menu);
        Ok(menu)
    }

    pub(crate) fn tracking_system_menu(&self, window: WindowHandle) -> Option<MenuHandle> {
        let node = self.window(window).ok()?;
        if !node.system_menu_enabled || node.destroying {
            return None;
        }
        node.system_menu.or(self.menus.default_system)
    }

    pub(crate) fn update_system_menu_commands(
        &mut self,
        window: WindowHandle,
        menu: MenuHandle,
    ) -> Result<(), Error> {
        let node = self.window(window)?;
        let modal = self.get_sys_modal_window().is_some();
        let fullscreen = self.is_fullscreen(window);
        let popup = node.popup;
        let lacks_size_box = node.frame_style & WS_SIZEBOX == 0;
        let iconic = node.icon_rect.is_some();
        let (single_tile, single_ordinary) = if let Some(query) = self.session_layout_counts {
            let (tiles, ordinary) = query(self)?;
            (tiles == 1, ordinary == 1)
        } else {
            let single_ordinary = self.windows.iter().flatten().filter(|window| {
                window.parent == WindowHandle::DESKTOP && window.class.is_some()
                    && !window.popup && !window.destroying
            }).take(2).count() == 1;
            (self.has_single_tile(), single_ordinary)
        };
        let single_window = single_tile && !popup && single_ordinary;
        // OEM 02:1349 applies these flags before sending WM_INITMENU.
        let size = modal || fullscreen || single_tile || iconic || (popup && lacks_size_box);
        for (command, grayed) in [
            (SC_SIZE, size),
            (SC_MOVE, modal || fullscreen || single_window),
            (SC_ICON, modal || popup || single_window),
            (SC_ZOOM, modal || popup),
            (SC_CLOSE, false),
        ] {
            let availability = if grayed { MenuAvailability::Grayed } else { MenuAvailability::Enabled };
            self.enable_menu_item(menu, MenuSelector::Command(command), availability)?;
        }
        Ok(())
    }

    fn populate_system_menu(
        &mut self, root: MenuHandle, shared_popup: Option<MenuHandle>,
    ) -> Result<(), Error> {
        let result = (|| {
            let popup = match shared_popup {
                Some(handle) => self.create_menu_with_handle(handle)?,
                None => self.create_menu()?,
            };
            self.populate_system_commands(popup, &SYSTEM_COMMANDS)?;
            let item = MenuItem {
                kind: MenuItemKind::Popup(popup),
                label: b" ",
                availability: MenuAvailability::Enabled,
                checked: false,
            };
            if let Err(error) = self.change_menu(root, MenuChange::Append(item)) {
                self.destroy_menu(popup)?;
                return Err(error);
            }
            Ok(())
        })();
        if result.is_err() {
            self.destroy_menu(root)?;
        }
        result
    }

    fn populate_system_commands(&mut self, menu: MenuHandle, commands: &[(u32, &[u8])]) -> Result<(), Error> {
        for (position, &(command, label)) in commands.iter().enumerate() {
            let item = MenuItem {
                kind: MenuItemKind::Command(command),
                label,
                availability: MenuAvailability::Enabled,
                checked: false,
            };
            if let Err(error) = self.change_menu(menu, MenuChange::Append(item)) {
                self.destroy_menu(menu)?;
                return Err(error);
            }
            let slot = match menu {
                MenuHandle::DEFAULT_SYSTEM_POPUP => Some(position),
                MenuHandle::CHILD_SYSTEM => Some(SYSTEM_COMMANDS.len()),
                _ => None,
            };
            if let Some(slot) = slot {
                self.set_shared_system_menu_slot(menu, position, slot)?;
            }
        }
        Ok(())
    }

    pub(crate) fn clear_system_menu(&mut self, window: WindowHandle) -> Result<(), Error> {
        if let Some(menu) = self.window(window)?.system_menu {
            let submenu = self.get_sub_menu(menu, 0)?;
            if let Some(popup) = self.menu_popup.filter(|popup| {
                popup.owner == window && Some(popup.menu) == submenu
            }) {
                self.destroy_window(popup.window)?;
            }
            if self.window(window)?.system_menu == Some(menu) {
                self.window_mut(window)?.system_menu = None;
                self.destroy_menu(menu)?;
            }
        }
        Ok(())
    }
}

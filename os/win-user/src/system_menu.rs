use crate::{
    Error, MenuAvailability, MenuChange, MenuHandle, MenuItem, MenuItemKind, User, WindowHandle,
};

pub const SC_SIZE: u32 = 0xf000;
pub const SC_MOVE: u32 = 0xf010;
pub const SC_ICON: u32 = 0xf020;
pub const SC_ZOOM: u32 = 0xf030;
pub const SC_CLOSE: u32 = 0xf060;
pub const SC_MOUSEMENU: u32 = 0xf090;

const SYSTEM_COMMANDS: [(u32, &[u8]); 5] = [
    (SC_SIZE, b"Size"),
    (SC_MOVE, b"Move"),
    (SC_ICON, b"Icon"),
    (SC_ZOOM, b"Zoom"),
    (SC_CLOSE, b"Close"),
];

impl User {
    /// Opt in to the non-client system menu for a top-level application window.
    pub fn set_system_menu_enabled(
        &mut self,
        window: WindowHandle,
        enabled: bool,
    ) -> Result<(), Error> {
        let node = self.window(window)?;
        if node.class.is_none() || node.parent != WindowHandle::DESKTOP || node.destroying {
            return Err(Error::InvalidWindow);
        }
        if node.system_menu_enabled == enabled {
            return Ok(());
        }
        self.window_mut(window)?.system_menu_enabled = enabled;
        if let Err(error) = self.validate_child_geometry(window) {
            self.window_mut(window)?.system_menu_enabled = !enabled;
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
            return Ok(Some(menu));
        }
        let menu = self.create_menu()?;
        for (command, label) in SYSTEM_COMMANDS {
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
        }
        self.window_mut(window)?.system_menu = Some(menu);
        Ok(Some(menu))
    }

    pub(crate) fn clear_system_menu(&mut self, window: WindowHandle) -> Result<(), Error> {
        if let Some(menu) = self.window_mut(window)?.system_menu.take() {
            if self.menu_popup.is_some_and(|popup| popup.menu == menu) {
                self.end_menu();
            }
            self.destroy_menu(menu)?;
        }
        Ok(())
    }
}

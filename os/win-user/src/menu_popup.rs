use dcpu32_gdi::{BackgroundMode, ColorRef, DcHandle, Gdi};

use crate::{
    menu_bar::{BAR_HEIGHT, CELL_WIDTH, PADDING},
    Error, MenuAvailability, MenuHandle, MenuItem, MenuItemKind, MenuSelector, Message, Name,
    Point, Rect, User, WindowHandle, WM_CHAR, WM_COMMAND, WM_INITMENU, WM_INITMENUPOPUP,
    WM_KEYDOWN, WM_KEYUP, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_RBUTTONDOWN, WM_RBUTTONUP,
    WM_SYSCOMMAND,
};

#[derive(Clone, Copy)]
pub(crate) struct Popup {
    pub(crate) owner: WindowHandle,
    pub(crate) window: WindowHandle,
    pub(crate) bar_item: Option<(MenuHandle, u32)>,
    pub(crate) menu: MenuHandle,
    selected: Option<u32>,
}

impl User {
    pub(crate) fn open_menu_popup(
        &mut self,
        owner: WindowHandle,
        position: u32,
    ) -> Result<(), Error> {
        if !self.can_open_popup(owner) {
            return Ok(());
        }
        let Some(root) = self.get_menu(owner)? else {
            return Ok(());
        };
        self.send_message(owner, WM_INITMENU, root.raw(), 0)?;
        let Some(root) = self.get_menu(owner).ok().flatten() else {
            return Ok(());
        };
        let Some(menu) = self.enabled_popup(root, position) else {
            return Ok(());
        };
        self.send_message(owner, WM_INITMENUPOPUP, menu.raw(), position as i32)?;
        if !self.can_open_popup(owner)
            || self.get_menu(owner)? != Some(root)
            || self.enabled_popup(root, position) != Some(menu)
        {
            return Ok(());
        }
        let Some(cell) = self.menu_bar_cell(owner, root, position)? else {
            return Ok(());
        };
        self.show_menu_popup(owner, menu, Some((root, position)), cell)
    }

    pub(crate) fn open_system_menu(&mut self, owner: WindowHandle) -> Result<(), Error> {
        if !self.can_open_popup(owner) {
            return Ok(());
        }
        let Some(menu) = self.get_system_menu(owner, false)? else {
            return Ok(());
        };
        self.send_message(owner, WM_INITMENU, menu.raw(), 0)?;
        if !self.can_open_popup(owner) || self.window(owner)?.system_menu != Some(menu) {
            return Ok(());
        }
        self.send_message(owner, WM_INITMENUPOPUP, menu.raw(), 1 << 16)?;
        if !self.can_open_popup(owner) || self.window(owner)?.system_menu != Some(menu) {
            return Ok(());
        }
        let Some(cell) = self.system_menu_cell(owner)? else {
            return Ok(());
        };
        self.show_menu_popup(owner, menu, None, cell)
    }

    fn can_open_popup(&self, owner: WindowHandle) -> bool {
        self.capture.is_none() && self.is_window_visible(owner) && self.is_window_enabled(owner)
    }

    fn show_menu_popup(
        &mut self,
        owner: WindowHandle,
        menu: MenuHandle,
        bar_item: Option<(MenuHandle, u32)>,
        cell: Rect,
    ) -> Result<(), Error> {
        let (mut width, mut height) = (0, 0);
        for (_, item) in self.popup_items(menu) {
            width = width.max((item.label.len() as i32 + 2) * CELL_WIDTH + 2 * PADDING);
            height += BAR_HEIGHT;
        }
        if height == 0 {
            return Ok(());
        }
        let desktop = self.get_client_rect(WindowHandle::DESKTOP)?;
        width = width.min(desktop.right);
        height = height.min(desktop.bottom);
        let left = cell.left.clamp(0, desktop.right - width);
        let top = if cell.bottom <= desktop.bottom - height {
            cell.bottom
        } else {
            cell.top.saturating_sub(height)
        }
        .clamp(0, desktop.bottom - height);
        let bounds = Rect::new(left, top, left + width, top + height);
        let window = self.insert_window(None, WindowHandle::DESKTOP, bounds, Name::EMPTY)?;
        self.window_mut(window)?.visible = true;
        self.menu_popup = Some(Popup {
            owner,
            window,
            bar_item,
            menu,
            selected: None,
        });
        self.capture = Some(window);
        self.invalidate_desktop();
        Ok(())
    }

    /// End tracking and expose the windows covered by the menu.
    pub fn end_menu(&mut self) -> bool {
        let Some(popup) = self.menu_popup.take() else {
            return false;
        };
        let _ = self.destroy_window(popup.window);
        true
    }

    pub(crate) fn cancel_unavailable_menu(&mut self) {
        if self.menu_popup.is_some_and(|popup| {
            self.capture != Some(popup.window)
                || !self.is_window_visible(popup.owner)
                || self.is_iconic(popup.owner)
                || !self.is_window_enabled(popup.owner)
                || !self.is_window_visible(popup.window)
                || !self.is_window_enabled(popup.window)
        }) {
            self.end_menu();
        }
    }

    fn enabled_popup(&self, menu: MenuHandle, position: u32) -> Option<MenuHandle> {
        let item = self
            .menu_item(menu, MenuSelector::Position(position))
            .ok()?;
        match item.kind {
            MenuItemKind::Popup(popup) if item.availability == MenuAvailability::Enabled => {
                Some(popup)
            }
            _ => None,
        }
    }

    fn popup_items(&self, menu: MenuHandle) -> impl Iterator<Item = (u32, MenuItem<'_>)> + Clone {
        (0..).map_while(move |index| {
            self.menu_item(menu, MenuSelector::Position(index))
                .ok()
                .map(|item| (index, item))
        })
    }

    pub(crate) fn dispatch_menu_popup(&mut self, message: Message) -> Result<bool, Error> {
        let Some(popup) = self.menu_popup else {
            return Ok(false);
        };
        let bounds = self.get_window_rect(popup.window)?;
        let point = message.screen_point;
        let inside = bounds.contains(point) && self.window_from_point(point) == Some(popup.window);
        let position = inside.then(|| ((point.y - bounds.top) / BAR_HEIGHT) as u32);
        match message.id {
            WM_MOUSEMOVE => self.select_popup_item(popup, position)?,
            WM_LBUTTONDOWN if inside => self.select_popup_item(popup, position)?,
            WM_LBUTTONDOWN | WM_RBUTTONDOWN => {
                self.end_menu();
            }
            WM_LBUTTONUP if inside => self.invoke_popup_item(popup, position)?,
            WM_LBUTTONUP | WM_RBUTTONUP | WM_KEYUP | WM_CHAR => {}
            WM_KEYDOWN => match message.wparam {
                0x1b => {
                    self.end_menu();
                }
                0x0d => self.invoke_popup_item(popup, popup.selected)?,
                0x26 | 0x28 => {
                    let items = self.popup_items(popup.menu).filter_map(|(index, item)| {
                        (item.kind != MenuItemKind::Separator).then_some(index)
                    });
                    let position = if message.wparam == 0x26 {
                        items
                            .clone()
                            .filter(|&index| popup.selected.is_some_and(|current| index < current))
                            .last()
                            .or_else(|| items.last())
                    } else {
                        items
                            .clone()
                            .find(|&index| popup.selected.is_none_or(|current| index > current))
                            .or_else(|| items.into_iter().next())
                    };
                    self.select_popup_item(popup, position)?;
                }
                _ => {}
            },
            _ => return Ok(false),
        }
        Ok(true)
    }

    fn select_popup_item(&mut self, popup: Popup, position: Option<u32>) -> Result<(), Error> {
        let selected = position.filter(|&index| {
            self.menu_item(popup.menu, MenuSelector::Position(index))
                .is_ok_and(|item| item.kind != MenuItemKind::Separator)
        });
        if popup.selected != selected {
            self.menu_popup.as_mut().unwrap().selected = selected;
            self.invalidate_rect(popup.window, None, true)?;
        }
        Ok(())
    }

    fn invoke_popup_item(&mut self, popup: Popup, position: Option<u32>) -> Result<(), Error> {
        if let Some(position) = position {
            let item = self.menu_item(popup.menu, MenuSelector::Position(position))?;
            if item.availability == MenuAvailability::Enabled {
                if let MenuItemKind::Command(command) = item.kind {
                    self.end_menu();
                    let message = if popup.bar_item.is_some() {
                        WM_COMMAND
                    } else {
                        WM_SYSCOMMAND
                    };
                    self.send_message(popup.owner, message, command, 0)?;
                }
            }
        }
        Ok(())
    }

    pub(crate) fn render_menu_popup(
        &self,
        popup: Popup,
        bounds: Rect,
        gdi: &mut Gdi<'_>,
        dc: DcHandle,
    ) -> Result<(), dcpu32_gdi::Error> {
        let background = self.get_sys_color(crate::COLOR_MENU);
        let ink = self.get_sys_color(crate::COLOR_MENUTEXT);
        gdi.set_background_mode(dc, BackgroundMode::Transparent)?;
        gdi.fill_solid_rect(dc, bounds, background)?;
        for (index, item) in self.popup_items(popup.menu) {
            let top = index as i32 * BAR_HEIGHT;
            if top >= bounds.bottom {
                break;
            }
            if item.kind == MenuItemKind::Separator {
                let y = top + BAR_HEIGHT / 2;
                if bounds.right > 2 * PADDING {
                    gdi.fill_solid_rect(
                        dc,
                        Rect::new(PADDING, y, bounds.right - PADDING, y + 1),
                        ink,
                    )?;
                }
                continue;
            }
            let color = if popup.selected == Some(index) {
                gdi.fill_solid_rect(dc, Rect::new(0, top, bounds.right, top + BAR_HEIGHT), ink)?;
                background
            } else if item.availability == MenuAvailability::Grayed {
                ColorRef::rgb(85, 85, 85)
            } else {
                ink
            };
            gdi.set_text_color(dc, color)?;
            if item.checked {
                gdi.text_out(dc, Point::new(PADDING, top + 1), b"*")?;
            }
            gdi.text_out(dc, Point::new(PADDING + CELL_WIDTH, top + 1), item.label)?;
            if matches!(item.kind, MenuItemKind::Popup(_)) {
                gdi.text_out(
                    dc,
                    Point::new(bounds.right - CELL_WIDTH - PADDING, top + 1),
                    b">",
                )?;
            }
        }
        Ok(())
    }
}

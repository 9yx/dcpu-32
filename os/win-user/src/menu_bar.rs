use dcpu32_gdi::{BackgroundMode, ColorRef, DcHandle, Gdi};

use crate::{
    Error, MenuAvailability, MenuHandle, MenuItem, MenuItemKind, MenuSelector, Point, Rect,
    User, Window, WindowHandle, COLOR_MENU, COLOR_MENUTEXT, COLOR_WINDOWFRAME, WM_COMMAND,
};

pub(crate) const BAR_HEIGHT: i32 = 18;
pub(crate) const CELL_WIDTH: i32 = 8;
pub(crate) const PADDING: i32 = 5;
const SYSTEM_BOX_WIDTH: i32 = 20;

impl Window {
    pub(crate) fn menu_bar_height_at(&self, rect: Rect) -> i32 {
        if self.menu.is_some() || self.system_menu_enabled {
            (rect.bottom - rect.top).min(BAR_HEIGHT)
        } else {
            0
        }
    }

    fn system_box_width(&self, width: i32) -> i32 {
        if self.system_menu_enabled {
            width.min(SYSTEM_BOX_WIDTH)
        } else {
            0
        }
    }
}

impl User {
    pub fn menu_bar_bounds(&self, window: WindowHandle) -> Result<Rect, Error> {
        let mut bounds = self.get_window_rect(window)?;
        let node = self.window(window)?;
        let height = if node.icon_rect.is_some() {
            0
        } else {
            bounds = node.frame_content_bounds(bounds);
            node.menu_bar_height_at(bounds)
        };
        bounds.bottom = bounds.top + height;
        Ok(bounds)
    }

    fn bar_items(
        &self,
        menu: MenuHandle,
        mut left: i32,
        width: i32,
        height: i32,
    ) -> impl Iterator<Item = (u32, Rect, MenuItem<'_>)> {
        let mut position = 0;
        core::iter::from_fn(move || {
            if left >= width {
                return None;
            }
            let item = self
                .menu_item(menu, MenuSelector::Position(position))
                .ok()?;
            let right = (left + item.label.len() as i32 * CELL_WIDTH + 2 * PADDING).min(width);
            let rect = Rect::new(left, 0, right, height);
            let index = position;
            position += 1;
            left = right;
            Some((index, rect, item))
        })
    }

    pub(crate) fn system_menu_cell(
        &self,
        window: WindowHandle,
    ) -> Result<Option<Rect>, Error> {
        let mut bounds = self.menu_bar_bounds(window)?;
        let width = self
            .window(window)?
            .system_box_width(bounds.right - bounds.left);
        bounds.right = bounds.left + width;
        Ok((!bounds.is_empty()).then_some(bounds))
    }

    pub(crate) fn system_menu_at(&self, window: WindowHandle, screen: Point) -> bool {
        self.system_menu_cell(window)
            .ok()
            .flatten()
            .is_some_and(|cell| cell.contains(screen))
            && self.window_from_point(screen) == Some(window)
    }

    pub fn menu_bar_item_at(
        &self,
        window: WindowHandle,
        screen: Point,
    ) -> Result<Option<u32>, Error> {
        self.window(window)?;
        if self.window_from_point(screen) != Some(window) {
            return Ok(None);
        }
        self.menu_item_in_bar(window, screen)
    }

    fn menu_item_in_bar(
        &self,
        window: WindowHandle,
        screen: Point,
    ) -> Result<Option<u32>, Error> {
        let Some(menu) = self.get_menu(window)? else {
            return Ok(None);
        };
        let bounds = self.menu_bar_bounds(window)?;
        if !bounds.contains(screen) {
            return Ok(None);
        }
        let point = Point::new(screen.x - bounds.left, screen.y - bounds.top);
        let width = bounds.right - bounds.left;
        Ok(self
            .bar_items(
                menu,
                self.window(window)?.system_box_width(width),
                width,
                bounds.bottom - bounds.top,
            )
            .find_map(|(index, rect, item)| {
                (rect.contains(point) && item.kind != MenuItemKind::Separator).then_some(index)
            }))
    }

    pub(crate) fn activate_menu_bar_at(
        &mut self,
        window: WindowHandle,
        screen: Point,
    ) -> Result<bool, Error> {
        let Some(position) = self.menu_item_in_bar(window, screen)? else {
            return Ok(false);
        };
        let menu = self.get_menu(window)?.ok_or(Error::InvalidMenu)?;
        let item = self.menu_item(menu, MenuSelector::Position(position))?;
        match item.kind {
            MenuItemKind::Popup(_) => self.open_menu_popup(window, position)?,
            MenuItemKind::Command(command) => {
                if self.initialize_accelerator_menu(window, command)? {
                    self.send_message(window, WM_COMMAND, command, 0)?;
                }
            }
            MenuItemKind::Separator => return Ok(false),
        }
        Ok(true)
    }

    pub(crate) fn menu_bar_cell(
        &self,
        window: WindowHandle,
        menu: MenuHandle,
        position: u32,
    ) -> Result<Option<Rect>, Error> {
        let bounds = self.menu_bar_bounds(window)?;
        let width = bounds.right - bounds.left;
        Ok(self
            .bar_items(
                menu,
                self.window(window)?.system_box_width(width),
                width,
                bounds.bottom - bounds.top,
            )
            .find(|(index, _, _)| *index == position)
            .map(|(_, cell, _)| {
                Rect::new(
                    bounds.left + cell.left,
                    bounds.top,
                    bounds.left + cell.right,
                    bounds.bottom,
                )
            }))
    }

    pub(crate) fn render_menu_bar(
        &self,
        window: &Window,
        bounds: Rect,
        gdi: &mut Gdi<'_>,
        dc: DcHandle,
    ) -> Result<(), dcpu32_gdi::Error> {
        let background = self.get_sys_color(COLOR_MENU);
        let ink = self.get_sys_color(COLOR_MENUTEXT);
        gdi.set_background_mode(dc, BackgroundMode::Transparent)?;
        gdi.fill_solid_rect(dc, bounds, background)?;
        gdi.fill_solid_rect(
            dc,
            Rect::new(0, bounds.bottom - 1, bounds.right, bounds.bottom),
            self.get_sys_color(COLOR_WINDOWFRAME),
        )?;
        let system_width = window.system_box_width(bounds.right);
        if system_width > 0 {
            let selected = self
                .menu_popup
                .is_some_and(|popup| popup.owner == window.handle && popup.bar_item.is_none());
            if selected {
                gdi.fill_solid_rect(
                    dc,
                    Rect::new(0, 0, system_width, bounds.bottom - 1),
                    ink,
                )?;
            }
            if system_width >= 12 && bounds.bottom >= 10 {
                let color = if selected { background } else { ink };
                gdi.fill_solid_rect(dc, Rect::new(4, 6, system_width - 4, 9), color)?;
            }
        }
        let Some(menu) = window.menu else {
            return Ok(());
        };
        for (index, cell, item) in
            self.bar_items(menu, system_width, bounds.right, bounds.bottom - 1)
        {
            if item.label.is_empty() || cell.right - cell.left <= PADDING {
                continue;
            }
            let highlighted = self.menu_item_highlighted(menu, index)
                || self
                    .menu_popup
                    .is_some_and(|popup| popup.bar_item == Some((menu, index)));
            let color = if highlighted {
                gdi.fill_solid_rect(dc, cell, ink)?;
                background
            } else if item.availability == MenuAvailability::Grayed {
                ColorRef::rgb(85, 85, 85)
            } else {
                ink
            };
            gdi.set_text_color(dc, color)?;
            gdi.text_out(dc, Point::new(cell.left + PADDING, 1), item.label)?;
        }
        Ok(())
    }
}

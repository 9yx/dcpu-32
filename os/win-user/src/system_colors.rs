use dcpu32_gdi::ColorRef;

use crate::{Error, User, WindowHandle, WM_SYSCOLORCHANGE};

pub const COLOR_SCROLLBAR: i32 = 0;
pub const COLOR_BACKGROUND: i32 = 1;
pub const COLOR_ACTIVECAPTION: i32 = 2;
pub const COLOR_INACTIVECAPTION: i32 = 3;
pub const COLOR_MENU: i32 = 4;
pub const COLOR_WINDOW: i32 = 5;
pub const COLOR_WINDOWFRAME: i32 = 6;
pub const COLOR_MENUTEXT: i32 = 7;
pub const COLOR_WINDOWTEXT: i32 = 8;
pub const COLOR_CAPTIONTEXT: i32 = 9;
pub(crate) const COLOR_COUNT: usize = 10;

// CDMAGDA.DRV OEMBIN resource 1, after the nine dimension words.
pub(crate) const OEM_COLORS: [ColorRef; COLOR_COUNT] = [
    ColorRef::rgb(192, 192, 192),
    ColorRef::rgb(128, 128, 128),
    ColorRef::BLACK,
    ColorRef::rgb(128, 128, 128),
    ColorRef::WHITE,
    ColorRef::WHITE,
    ColorRef::BLACK,
    ColorRef::BLACK,
    ColorRef::BLACK,
    ColorRef::WHITE,
];

impl User {
    pub fn get_sys_color(&self, index: i32) -> ColorRef {
        self.system_colors
            .get(index as usize)
            .copied()
            .unwrap_or(ColorRef::BLACK)
    }

    /// Publish one palette update and notify top-level windows synchronously.
    pub fn set_sys_colors(&mut self, changes: &[(i32, ColorRef)]) -> Result<(), Error> {
        if changes.is_empty() {
            return Ok(());
        }
        let mut colors = self.system_colors;
        for &(index, color) in changes {
            *colors
                .get_mut(index as usize)
                .ok_or(Error::InvalidParameter)? = color;
        }
        self.system_colors = colors;
        self.invalidate_desktop();
        for window in self.order.into_iter().flatten().rev() {
            if self.window(window).is_ok_and(|node| {
                node.parent == WindowHandle::DESKTOP && node.class.is_some() && !node.destroying
            }) {
                let _ = self.send_message(window, WM_SYSCOLORCHANGE, 0, 0);
            }
        }
        Ok(())
    }
}

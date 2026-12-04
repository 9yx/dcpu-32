use crate::{
    cursors::CURSOR_SIDE, icon_size, menu_bar::BAR_HEIGHT, rects::FRAME_STROKE,
    scrollbar::STANDARD_THICKNESS, User, WindowHandle,
};
use dcpu32_gdi::{DeviceProfile, Rop3};

pub const SM_CXSCREEN: i32 = 0;
pub const SM_CYSCREEN: i32 = 1;
pub const SM_CXVSCROLL: i32 = 2;
pub const SM_CYHSCROLL: i32 = 3;
pub const SM_CYCAPTION: i32 = 4;
pub const SM_CXBORDER: i32 = 5;
pub const SM_CYBORDER: i32 = 6;
pub const SM_CXDLGFRAME: i32 = 7;
pub const SM_CYDLGFRAME: i32 = 8;
pub const SM_CYVTHUMB: i32 = 9;
pub const SM_CXHTHUMB: i32 = 10;
pub const SM_CXICON: i32 = 11;
pub const SM_CYICON: i32 = 12;
pub const SM_CXCURSOR: i32 = 13;
pub const SM_CYCURSOR: i32 = 14;
pub const SM_CYMENU: i32 = 15;
pub const SM_CXFULLSCREEN: i32 = 16;
pub const SM_CYFULLSCREEN: i32 = 17;
pub const SM_CYKANJIWINDOW: i32 = 18;
pub const SM_MOUSEPRESENT: i32 = 19;
pub const SM_CYVSCROLL: i32 = 20;
pub const SM_CXHSCROLL: i32 = 21;
pub const SM_DEBUG: i32 = 22;
pub const SM_SWAPBUTTON: i32 = 23;
/// SDK index 24. CompuData OEM reads the low word of PATCOPY at this index.
pub const SM_FULLSCREEN: i32 = 24;
pub const SM_CURSORLEVEL: i32 = 25;
/// Number of metric indices defined by the Windows 1.x SDK header.
pub const SM_CMETRICS: i32 = 26;

// The Hercules system glyph cell is 14 pixels tall. The caption geometry
// includes one border above and below it.
pub(crate) const CAPTION_HEIGHT: i32 = 14 + 2 * FRAME_STROKE;
pub(crate) const DIALOG_FRAME_STROKE: i32 = 5 * FRAME_STROKE;

impl User {
    /// Read a metric from the native CompuData OEM profile.
    /// Unknown indices and metrics for unavailable facilities return zero.
    pub fn get_system_metrics(&self, index: i32) -> u32 {
        match index {
            SM_CXSCREEN | SM_CXFULLSCREEN => {
                self.get_client_rect(WindowHandle::DESKTOP).unwrap().right as u32
            }
            SM_CYSCREEN | SM_CYFULLSCREEN => {
                let height = self.get_client_rect(WindowHandle::DESKTOP).unwrap().bottom as u32;
                let caption = if index == SM_CYFULLSCREEN { CAPTION_HEIGHT as u32 } else { 0 };
                height.saturating_sub(caption)
            }
            SM_CXVSCROLL | SM_CYHSCROLL | SM_CYVTHUMB | SM_CXHTHUMB | SM_CYVSCROLL
            | SM_CXHSCROLL => STANDARD_THICKNESS as u32,
            SM_CYCAPTION => CAPTION_HEIGHT as u32,
            SM_CXBORDER | SM_CYBORDER => FRAME_STROKE as u32,
            SM_CXDLGFRAME | SM_CYDLGFRAME => DIALOG_FRAME_STROKE as u32,
            SM_CXICON => icon_size(DeviceProfile::Hercules).x as u32,
            SM_CYICON => icon_size(DeviceProfile::Hercules).y as u32,
            SM_CXCURSOR | SM_CYCURSOR => CURSOR_SIDE,
            SM_CYMENU => BAR_HEIGHT as u32,
            SM_MOUSEPRESENT => {
                let present = self.pointer_session
                    .and_then(|session| (session.positions)().ok()?.mouse_present)
                    .unwrap_or(self.mouse_present);
                u32::from(present)
            }
            // CompuData OEM initialization sets the SM_DEBUG entry to one.
            SM_DEBUG => 1,
            SM_SWAPBUTTON => u32::from(self.mouse_buttons_swapped),
            SM_FULLSCREEN => Rop3::PATCOPY.code() & 0xffff,
            _ => 0,
        }
    }
}

use dcpu32_gdi::{DcHandle, Gdi};

use crate::{
    resources::{InvalidResource, ResourceId, Resources},
    normalize_system_key_message, Error, MenuHandle, Message, User, WindowHandle, WM_CHAR, WM_COMMAND,
    WM_KEYDOWN,
};

const RT_ACCELERATOR: ResourceId<'static> = ResourceId::Number(9);
const ENTRY_BYTES: usize = 5;
const VIRTUAL_KEY: u8 = 1;
const NO_INVERT: u8 = 2;
const SHIFT: u8 = 4;
const CONTROL: u8 = 8;
const LAST: u8 = 0x80;

#[derive(Clone, Copy, Debug)]
pub struct AcceleratorTable<'a>(&'a [u8]);

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct KeyModifiers {
    pub shift: bool,
    pub control: bool,
}

type PresentMenu<'a> = dyn FnMut(&User, &Gdi<'_>) -> Result<(), Error> + 'a;

struct AcceleratorDisplay<'a, 'surface> {
    gdi: &'a mut Gdi<'surface>,
    dc: DcHandle,
    present: &'a mut PresentMenu<'a>,
}

impl AcceleratorDisplay<'_, '_> {
    fn redraw(&mut self, user: &mut User, window: WindowHandle, menu: MenuHandle) -> Result<(), Error> {
        if user.get_menu(window).ok().flatten() == Some(menu) && user.is_window_content_displayed(window) {
            user.paint_menu_bar(window, self.gdi, self.dc)?;
            (self.present)(user, self.gdi)?;
        }
        Ok(())
    }
}

/// Borrow the validated accelerator entries from the NE module.
pub fn load_accelerators<'a>(
    resources: &Resources<'a>,
    id: ResourceId<'_>,
) -> Result<Option<AcceleratorTable<'a>>, InvalidResource> {
    let Some(resource) = resources.find(RT_ACCELERATOR, id)? else {
        return Ok(None);
    };
    let last = resource
        .chunks_exact(ENTRY_BYTES)
        .position(|entry| entry[0] & LAST != 0)
        .ok_or(InvalidResource)?;
    Ok(Some(AcceleratorTable(
        &resource[..(last + 1) * ENTRY_BYTES],
    )))
}

impl User {
    /// Dispatch matching commands directly to the target window. The input
    /// message remains available to the caller when no accelerator matched.
    pub fn translate_accelerator(
        &mut self,
        window: WindowHandle,
        table: AcceleratorTable<'_>,
        message: &Message,
        modifiers: KeyModifiers,
    ) -> Result<bool, Error> {
        self.translate_accelerator_impl(window, table, message, modifiers, None)
    }

    /// Present accelerator feedback around the synchronous command on the desktop display.
    pub fn translate_accelerator_on_display(
        &mut self,
        window: WindowHandle,
        table: AcceleratorTable<'_>,
        message: &Message,
        modifiers: KeyModifiers,
        display: (&mut Gdi<'_>, DcHandle),
        mut present: impl FnMut(&User, &Gdi<'_>) -> Result<(), Error>,
    ) -> Result<bool, Error> {
        self.translate_accelerator_impl(window, table, message, modifiers, Some(AcceleratorDisplay {
            gdi: display.0,
            dc: display.1,
            present: &mut present,
        }))
    }

    fn translate_accelerator_impl(
        &mut self,
        window: WindowHandle,
        table: AcceleratorTable<'_>,
        message: &Message,
        modifiers: KeyModifiers,
        mut display: Option<AcceleratorDisplay<'_, '_>>,
    ) -> Result<bool, Error> {
        let kind = normalize_system_key_message(message.id, message.lparam);
        let virtual_key = match kind {
            WM_KEYDOWN => VIRTUAL_KEY,
            WM_CHAR => 0,
            _ => return Ok(false),
        };
        self.window(window)?;
        let mut translated = false;
        for entry in table.0.chunks_exact(ENTRY_BYTES) {
            let flags = entry[0];
            let key = u32::from(u16::from_le_bytes([entry[1], entry[2]]));
            if flags & VIRTUAL_KEY != virtual_key || message.wparam != key {
                continue;
            }
            // OEM checks exactly Shift or exactly Control in this field.
            if match flags & (SHIFT | CONTROL) {
                SHIFT => !modifiers.shift,
                CONTROL => !modifiers.control,
                _ => false,
            } {
                continue;
            }
            let command = u32::from(u16::from_le_bytes([entry[3], entry[4]]));
            translated = true;
            if !self.initialize_accelerator_menu(window, command)? {
                break;
            }
            let menu = if flags & NO_INVERT == 0 { self.get_menu(window)? } else { None };
            let highlighted = match menu {
                Some(menu) => self.begin_accelerator_menu_highlight(menu, command)?.map(|item| (menu, item)),
                None => None,
            };
            let shown = match (&mut display, highlighted) {
                (Some(output), Some((menu, _))) => output.redraw(self, window, menu),
                _ => Ok(()),
            };
            let delivered = self.send_local_message(
                Message::window(window, WM_COMMAND, command, 1 << 16),
                display.as_mut().map(|output| (&mut *output.gdi, output.dc)),
            );
            let restored = if let Some((menu, item)) = highlighted {
                self.end_accelerator_menu_highlight(menu, item)?;
                if let Some(output) = &mut display {
                    output.redraw(self, window, menu)
                } else {
                    Ok(())
                }
            } else {
                Ok(())
            };
            shown.and(delivered).and(restored)?;
            if !self.is_window(window) {
                break;
            }
        }
        Ok(translated)
    }
}

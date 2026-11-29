use crate::{
    resources::{InvalidResource, ResourceId, Resources},
    Error, Message, User, WindowHandle, WM_CHAR, WM_COMMAND, WM_KEYDOWN, WM_SYSCHAR, WM_SYSKEYDOWN,
};

const RT_ACCELERATOR: ResourceId<'static> = ResourceId::Number(9);
const ENTRY_BYTES: usize = 5;
const VIRTUAL_KEY: u8 = 1;
const SHIFT: u8 = 4;
const CONTROL: u8 = 8;
const LAST: u8 = 0x80;
const ALT_CONTEXT: i32 = 1 << 29;

#[derive(Clone, Copy, Debug)]
pub struct AcceleratorTable<'a>(&'a [u8]);

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct KeyModifiers {
    pub shift: bool,
    pub control: bool,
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
        let kind = match message.id {
            WM_SYSKEYDOWN | WM_SYSCHAR if message.lparam & ALT_CONTEXT == 0 => message.id - 4,
            kind => kind,
        };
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
            self.send_message(window, WM_COMMAND, command, 1 << 16)?;
            if !self.is_window(window) {
                break;
            }
        }
        Ok(translated)
    }
}

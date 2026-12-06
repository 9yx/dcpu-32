use super::{Message, WM_CHAR, WM_COMMAND, WM_HELP, WM_SYSCOMMAND};

const RT_ACCELTABLE: u16 = 8;
const CHAR: u16 = 1;
const VIRTUAL_KEY: u16 = 2;
const SCAN_CODE: u16 = 4;
const MODIFIERS: u16 = 0x0038;
const CONTROL_OR_ALT: u16 = 0x0030;
const KEY_UP: u16 = 0x0040;
const LONE_KEY: u16 = 0x0100;
const AF_LONE_KEY: u16 = 0x0040;
const AF_SYSTEM_COMMAND: u16 = 0x0100;
const AF_HELP: u16 = 0x0200;
const CMDSRC_ACCELERATOR: u32 = 3;

/// A checked OS/2 ACCELTABLE record with little-endian fields.
pub struct AccelTable<'a>(&'a [u8]);

impl<'a> AccelTable<'a> {
    pub fn byte_len(count: u16) -> Option<usize> {
        u16::try_from(4 + usize::from(count) * 6).ok().map(usize::from)
    }

    pub fn parse(bytes: &'a [u8]) -> Option<Self> {
        let count = u16::from_le_bytes(*bytes.first_chunk::<2>()?);
        Some(Self(bytes.get(..Self::byte_len(count)?)?))
    }

    pub fn from_module(file: &'a [u8], id: u16) -> Option<Self> {
        Self::parse(dcpu32_ne_resources::os2::resource(file, RT_ACCELTABLE, id).ok()??)
    }

    pub fn bytes(&self) -> &'a [u8] {
        self.0
    }

    pub fn translate(&self, destination: u32, message: &mut Message) -> bool {
        if message.id != WM_CHAR { return false; }
        let input = message.param1 as u16;
        let key_up = input & KEY_UP != 0;
        for &[flags_lo, flags_hi, key_lo, key_hi, command_lo, command_hi] in self.0[4..].as_chunks::<6>().0 {
            let flags = u16::from_le_bytes([flags_lo, flags_hi]);
            let lone = flags & AF_LONE_KEY != 0;
            if flags & MODIFIERS != input & MODIFIERS || lone != key_up || (lone && input & LONE_KEY == 0) {
                continue;
            }
            let value = match flags & (CHAR | VIRTUAL_KEY | SCAN_CODE) {
                CHAR if input & CHAR != 0 || (input & CONTROL_OR_ALT != 0 && message.param2 as u16 != 0) => {
                    message.param2 as u16
                }
                VIRTUAL_KEY if input & VIRTUAL_KEY != 0 => (message.param2 >> 16) as u16,
                SCAN_CODE if input & SCAN_CODE != 0 => (message.param1 >> 24) as u16,
                _ => continue,
            };
            if value != u16::from_le_bytes([key_lo, key_hi]) { continue; }
            message.window = destination;
            message.id = if flags & AF_HELP != 0 { WM_HELP }
                else if flags & AF_SYSTEM_COMMAND != 0 { WM_SYSCOMMAND }
                else { WM_COMMAND };
            message.param1 = u32::from(u16::from_le_bytes([command_lo, command_hi]));
            message.param2 = CMDSRC_ACCELERATOR;
            return true;
        }
        false
    }
}

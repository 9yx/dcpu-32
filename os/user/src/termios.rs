//! Terminal attributes shared by Rust applications and the C ABI.
pub const ICRNL: u32 = 1;
pub const ICANON: u32 = 1;
pub const ECHO: u32 = 2;
pub const ECHOE: u32 = 4;
pub const ISIG: u32 = 8;
pub const NOFLSH: u32 = 16;
pub const TOSTOP: u32 = 64;

pub const TCSANOW: u32 = 0;
pub const TCSADRAIN: u32 = 1;
pub const TCSAFLUSH: u32 = 2;

pub const VEOF: usize = 0;
pub const VERASE: usize = 1;
pub const VKILL: usize = 2;
pub const VEOL: usize = 3;
pub const VMIN: usize = 4;
pub const VTIME: usize = 5;
pub const VINTR: usize = 6;
pub const VSUSP: usize = 7;
pub const NCCS: usize = 8;
// Old requests omit presence bits for attributes that they do not support.
const HAS_VSUSP: u32 = 1 << 21;
const HAS_TOSTOP: u32 = 1 << 23;
const LOCAL_FLAGS: u32 = ICANON | ECHO | ECHOE | ISIG | NOFLSH | TOSTOP;

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Termios {
    pub c_iflag: u32,
    pub c_oflag: u32,
    pub c_cflag: u32,
    pub c_lflag: u32,
    pub c_cc: [u8; NCCS],
}

impl Termios {
    pub const INITIAL: Self = Self {
        c_iflag: ICRNL,
        c_oflag: 0,
        c_cflag: 0,
        c_lflag: ICANON | ECHO | ECHOE | ISIG,
        c_cc: [4, 0x7f, 0x15, 0, 1, 0, 3, 0x1a],
    };

    pub(crate) fn encode(self) -> (u32, u32) {
        let [eof, erase, kill, eol, _, _, intr, susp] = self.c_cc;
        let input = self.c_iflag & ICRNL;
        let local = self.c_lflag & LOCAL_FLAGS;
        let flags = input | (u32::from(intr) << 8) | (local << 16) | HAS_VSUSP | HAS_TOSTOP | (u32::from(susp) << 24);
        (flags, u32::from_le_bytes([eof, erase, kill, eol]))
    }

    pub(crate) fn decode(flags: u32, chars: u32, previous: Self) -> Self {
        let susp = if flags & HAS_VSUSP != 0 { (flags >> 24) as u8 } else { previous.c_cc[VSUSP] };
        let mut local = (flags >> 16) & LOCAL_FLAGS;
        if flags & HAS_TOSTOP == 0 {
            local = (local & !TOSTOP) | (previous.c_lflag & TOSTOP);
        }
        let [eof, erase, kill, eol] = chars.to_le_bytes();
        Self {
            c_iflag: flags & ICRNL,
            c_lflag: local,
            c_cc: [eof, erase, kill, eol, 1, 0, (flags >> 8) as u8, susp],
            ..Self::INITIAL
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packed_termios_preserves_settings_missing_from_old_requests() {
        let mut previous = Termios::INITIAL;
        previous.c_cc[VSUSP] = b'!';
        previous.c_lflag |= TOSTOP;
        let mut attrs = Termios::INITIAL;
        attrs.c_cc[VSUSP] = 0;
        let (flags, chars) = attrs.encode();
        assert_eq!(Termios::decode(flags, chars, previous), attrs);
        assert_eq!(Termios::decode(flags & !(HAS_VSUSP | HAS_TOSTOP), chars, previous), previous);
    }
}

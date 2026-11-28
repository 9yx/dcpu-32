//! Terminal attributes shared by Rust applications and the C ABI.
pub const ICRNL: u32 = 1;
pub const ICANON: u32 = 1;
pub const ECHO: u32 = 2;
pub const ECHOE: u32 = 4;

pub const TCSANOW: u32 = 0;
pub const TCSADRAIN: u32 = 1;
pub const TCSAFLUSH: u32 = 2;

pub const VEOF: usize = 0;
pub const VERASE: usize = 1;
pub const VKILL: usize = 2;
pub const VEOL: usize = 3;
pub const VMIN: usize = 4;
pub const VTIME: usize = 5;
pub const NCCS: usize = 6;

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
        c_lflag: ICANON | ECHO | ECHOE,
        c_cc: [4, 0x7f, 0x15, 0, 1, 0],
    };

    pub(crate) fn encode(self) -> (u32, u32) {
        let [eof, erase, kill, eol, _, _] = self.c_cc;
        let input = self.c_iflag & ICRNL;
        let local = self.c_lflag & (ICANON | ECHO | ECHOE);
        (input | (local << 16), u32::from_le_bytes([eof, erase, kill, eol]))
    }

    pub(crate) fn decode(flags: u32, chars: u32) -> Self {
        let [eof, erase, kill, eol] = chars.to_le_bytes();
        Self {
            c_iflag: flags & ICRNL,
            c_lflag: (flags >> 16) & (ICANON | ECHO | ECHOE),
            c_cc: [eof, erase, kill, eol, 1, 0],
            ..Self::INITIAL
        }
    }
}

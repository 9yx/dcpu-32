//! Terminal attributes shared by Rust applications and the C ABI.
/// Bytes accepted by the terminal line discipline and its current flow state.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TerminalQueueStatus {
    pub input_bytes: u32,
    pub output_bytes: u32,
    pub output_stopped: bool,
    pub input_throttled: bool,
    pub overrun: bool,
    pub framing_error: bool,
    pub parity_error: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TerminalOutputLine {
    Break,
    Dtr,
    Rts,
}

pub const UART_OVERRUN: u32 = 1 << 2;
pub const UART_FRAMING_ERROR: u32 = 1 << 3;
pub const UART_PARITY_ERROR: u32 = 1 << 4;
pub const UART_BREAK_RECEIVED: u32 = 1 << 8;

/// Apply explicit receive thresholds to IXOFF instead of the tty defaults.
pub const SERIAL_SOFTWARE_FLOW_LIMITS: u8 = 4;
pub const SERIAL_DISCARD_NUL: u8 = 8;

pub const ICRNL: u32 = 1;
pub const IGNCR: u32 = 2;
pub const INLCR: u32 = 4;
pub const ISTRIP: u32 = 8;
pub const IXON: u32 = 16;
pub const IXANY: u32 = 32;
pub const IXOFF: u32 = 64;
pub const INPCK: u32 = 128;

pub const OPOST: u32 = 1;
pub const ONLCR: u32 = 2;
pub const OCRNL: u32 = 4;
pub const ONOCR: u32 = 8;
pub const ONLRET: u32 = 16;

pub const ICANON: u32 = 1;
pub const ECHO: u32 = 2;
pub const ECHOE: u32 = 4;
pub const ISIG: u32 = 8;
pub const NOFLSH: u32 = 16;
pub const TOSTOP: u32 = 64;
pub const ECHOK: u32 = 128;
pub const ECHONL: u32 = 256;
pub const IEXTEN: u32 = 512;
pub const ECHOCTL: u32 = 1024;

pub const TCSANOW: u32 = 0;
pub const TCSADRAIN: u32 = 1;
pub const TCSAFLUSH: u32 = 2;

pub const TCIFLUSH: u32 = 0;
pub const TCOFLUSH: u32 = 1;
pub const TCIOFLUSH: u32 = 2;

pub const TCOOFF: u32 = 0;
pub const TCOON: u32 = 1;
pub const TCIOFF: u32 = 2;
pub const TCION: u32 = 3;

pub const VEOF: usize = 0;
pub const VERASE: usize = 1;
pub const VKILL: usize = 2;
pub const VEOL: usize = 3;
pub const VMIN: usize = 4;
pub const VTIME: usize = 5;
pub const VINTR: usize = 6;
pub const VSUSP: usize = 7;
pub const VQUIT: usize = 8;
pub const VSTART: usize = 9;
pub const VSTOP: usize = 10;
pub const VWERASE: usize = 11;
pub const VLNEXT: usize = 12;
pub const NCCS: usize = 13;
// Old requests omit presence bits for attributes that they do not support.
const HAS_VSUSP: u32 = 1 << 21;
const HAS_TOSTOP: u32 = 1 << 23;
const INPUT_FLAGS: u32 = ICRNL | IGNCR | INLCR | ISTRIP | INPCK | FLOW_FLAGS;
pub(crate) const FLOW_FLAGS: u32 = IXON | IXANY | IXOFF;
const OUTPUT_FLAGS: u32 = OPOST | ONLCR | OCRNL | ONOCR | ONLRET;
const LEGACY_LOCAL_FLAGS: u32 = ICANON | ECHO | ECHOE | ISIG | NOFLSH | TOSTOP;
const LOCAL_FLAGS: u32 = LEGACY_LOCAL_FLAGS | ECHOK | ECHONL | IEXTEN | ECHOCTL;
pub(crate) const READ_CONTROLS_PRESENT: u32 = 1 << 31;

mod speeds;
pub use speeds::*;
use speeds::{speed_fields, INITIAL_SPEEDS};

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WinSize {
    pub ws_row: u16,
    pub ws_col: u16,
}

impl WinSize {
    pub const INITIAL: Self = Self { ws_row: 24, ws_col: 80 };

    pub(crate) fn encode(self) -> u32 {
        u32::from(self.ws_row) | (u32::from(self.ws_col) << 16)
    }

    pub(crate) fn decode(word: u32) -> Self {
        Self { ws_row: word as u16, ws_col: (word >> 16) as u16 }
    }
}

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
    pub(crate) const LEGACY_WIRE_LEN: usize = 16 + VQUIT;
    pub(crate) const QUIT_WIRE_LEN: usize = 16 + VSTART;
    pub(crate) const FLOW_WIRE_LEN: usize = 16 + VWERASE;
    pub(crate) const WERASE_WIRE_LEN: usize = 16 + VLNEXT;
    pub(crate) const WIRE_LEN: usize = 16 + NCCS;

    pub const INITIAL: Self = Self {
        c_iflag: ICRNL,
        c_oflag: 0,
        c_cflag: INITIAL_SPEEDS,
        c_lflag: ICANON | ECHO | ECHOE | ISIG | IEXTEN | ECHOCTL,
        c_cc: [4, 0x7f, 0x15, 0, 1, 0, 3, 0x1a, 0x1c, 0x11, 0x13, 0x17, 0x16],
    };

    pub(crate) fn encode(self) -> (u32, u32) {
        let [eof, erase, kill, eol, _, _, intr, susp, ..] = self.c_cc;
        let input = self.c_iflag & ICRNL;
        let local = self.c_lflag & LEGACY_LOCAL_FLAGS;
        let flags = input | (u32::from(intr) << 8) | (local << 16) | HAS_VSUSP | HAS_TOSTOP | (u32::from(susp) << 24);
        (flags, u32::from_le_bytes([eof, erase, kill, eol]))
    }

    pub(crate) fn decode(flags: u32, chars: u32, previous: Self) -> Self {
        let susp = if flags & HAS_VSUSP != 0 { (flags >> 24) as u8 } else { previous.c_cc[VSUSP] };
        let mut local = (flags >> 16) & LEGACY_LOCAL_FLAGS;
        if flags & HAS_TOSTOP == 0 {
            local = (local & !TOSTOP) | (previous.c_lflag & TOSTOP);
        }
        let [eof, erase, kill, eol] = chars.to_le_bytes();
        let mut c_cc = previous.c_cc;
        c_cc[..4].copy_from_slice(&[eof, erase, kill, eol]);
        c_cc[VINTR] = (flags >> 8) as u8;
        c_cc[VSUSP] = susp;
        Self {
            c_iflag: (previous.c_iflag & !ICRNL) | (flags & ICRNL),
            c_lflag: (previous.c_lflag & !LEGACY_LOCAL_FLAGS) | local,
            c_cc,
            ..previous
        }
    }

    pub(crate) fn wire_local_flags(len: usize, echoctl_supported: bool) -> Option<u32> {
        Some(match (len, echoctl_supported) {
            (Self::WIRE_LEN, true) => LOCAL_FLAGS,
            (Self::WIRE_LEN | Self::WERASE_WIRE_LEN, false) => LOCAL_FLAGS & !ECHOCTL,
            (Self::FLOW_WIRE_LEN | Self::QUIT_WIRE_LEN, false) => LOCAL_FLAGS & !(ECHOCTL | IEXTEN),
            (Self::LEGACY_WIRE_LEN, false) => LEGACY_LOCAL_FLAGS,
            _ => return None,
        })
    }

    pub(crate) fn to_wire(self) -> [u8; Self::WIRE_LEN] {
        let mut bytes = [0; Self::WIRE_LEN];
        let fields = [self.c_iflag, self.c_oflag, self.c_cflag, self.c_lflag];
        for (chunk, value) in bytes[..16].chunks_exact_mut(4).zip(fields) {
            chunk.copy_from_slice(&value.to_le_bytes());
        }
        bytes[16..].copy_from_slice(&self.c_cc);
        bytes
    }

    pub(crate) fn from_wire(bytes: [u8; Self::WIRE_LEN]) -> Self {
        let field = |start| u32::from_le_bytes(bytes[start..start + 4].try_into().unwrap());
        Self {
            c_iflag: field(0),
            c_oflag: field(4),
            c_cflag: field(8),
            c_lflag: field(12),
            c_cc: bytes[16..].try_into().unwrap(),
        }
    }

    pub(crate) fn supported(self) -> Self {
        Self {
            c_iflag: self.c_iflag & INPUT_FLAGS,
            c_oflag: self.c_oflag & OUTPUT_FLAGS,
            c_cflag: self.c_cflag & speed_fields(self.c_cflag),
            c_lflag: self.c_lflag & LOCAL_FLAGS,
            ..self
        }
    }

    pub(crate) fn read_controls(self) -> u16 {
        u16::from_le_bytes([self.c_cc[VMIN], self.c_cc[VTIME]])
    }

    pub(crate) fn with_read_controls(mut self, value: u16) -> Self {
        [self.c_cc[VMIN], self.c_cc[VTIME]] = value.to_le_bytes();
        self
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

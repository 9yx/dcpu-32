//! Compact POSIX requests used by the two EL0 bootstrap tasks.
use crate::{
    protocol::{Message, READ, TCSETATTR, WRITE},
    termios::{Termios, ECHO, TCSANOW},
};
pub const READ_KEY: Message = [READ | 8 << 16, 0, 0, 0];
pub const READ_MORE: Message = [READ | 7 << 16, 0, 0, 0];

pub fn no_echo() -> Message {
    let mut term = Termios::INITIAL;
    term.c_lflag &= !ECHO;
    let (flags, chars) = term.encode();
    [TCSETATTR | TCSANOW << 16, 0, flags, chars]
}

pub fn write(chunk: &[u8]) -> Message {
    let mut bytes = [0; 8];
    bytes[..chunk.len()].copy_from_slice(chunk);
    [
        WRITE | (chunk.len() as u32) << 16,
        1,
        u32::from_le_bytes(bytes[..4].try_into().unwrap()),
        u32::from_le_bytes(bytes[4..].try_into().unwrap()),
    ]
}

/// Truncated HMAC for a single USB console challenge.
pub fn proof(key: &[u8; 32], challenge: &[u8; 16]) -> [u8; 16] {
    use hmac::{Hmac, Mac};
    let mut mac = Hmac::<sha2::Sha256>::new_from_slice(key).unwrap();
    mac.update(b"DC32-USB-v2");
    mac.update(challenge);
    mac.finalize().into_bytes()[..16].try_into().unwrap()
}

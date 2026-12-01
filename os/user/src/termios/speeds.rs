//! Baud-rate codes carried in the existing c_cflag word.
use super::Termios;
use crate::EINVAL;

pub type Speed = u32;
pub const B0: Speed = 0;
pub const B50: Speed = 1;
pub const B75: Speed = 2;
pub const B110: Speed = 3;
pub const B134: Speed = 4;
pub const B150: Speed = 5;
pub const B200: Speed = 6;
pub const B300: Speed = 7;
pub const B600: Speed = 8;
pub const B1200: Speed = 9;
pub const B1800: Speed = 10;
pub const B2400: Speed = 11;
pub const B4800: Speed = 12;
pub const B9600: Speed = 13;
pub const B19200: Speed = 14;
pub const B38400: Speed = 15;
pub const B57600: Speed = 16;
pub const B115200: Speed = 17;
pub const B230400: Speed = 18;

const RATES: [u32; B230400 as usize + 1] = [
    0, 50, 75, 110, 134, 150, 200, 300, 600, 1200, 1800, 2400, 4800, 9600,
    19200, 38400, 57600, 115200, 230400,
];
const MASK: u32 = 0x1f;
const INPUT_SHIFT: u32 = 5;
pub(super) const SPEED_FIELDS: u32 = MASK | (MASK << INPUT_SHIFT);
pub(super) const INITIAL_SPEEDS: u32 = B38400 | (B38400 << INPUT_SHIFT);

/// Convert an ABI speed code to the decimal baud rate used by stty.
pub fn baud_rate(speed: Speed) -> Option<u32> {
    RATES.get(speed as usize).copied()
}

pub fn speed_for_baud(baud: u32) -> Option<Speed> {
    RATES.iter().position(|&rate| rate == baud).map(|code| code as Speed)
}

pub const fn cfgetispeed(attrs: &Termios) -> Speed {
    (attrs.c_cflag >> INPUT_SHIFT) & MASK
}

pub const fn cfgetospeed(attrs: &Termios) -> Speed {
    attrs.c_cflag & MASK
}

pub fn cfsetispeed(attrs: &mut Termios, speed: Speed) -> Result<(), u32> {
    if baud_rate(speed).is_none() {
        return Err(EINVAL);
    }
    attrs.c_cflag = (attrs.c_cflag & !(MASK << INPUT_SHIFT)) | (speed << INPUT_SHIFT);
    Ok(())
}

pub fn cfsetospeed(attrs: &mut Termios, speed: Speed) -> Result<(), u32> {
    if baud_rate(speed).is_none() {
        return Err(EINVAL);
    }
    attrs.c_cflag = (attrs.c_cflag & !MASK) | speed;
    Ok(())
}

pub fn cfsetspeed(attrs: &mut Termios, speed: Speed) -> Result<(), u32> {
    cfsetospeed(attrs, speed)?;
    cfsetispeed(attrs, speed)
}

impl Termios {
    pub(crate) fn apply_speeds(mut self) -> Result<Self, u32> {
        let output = cfgetospeed(&self);
        let input = cfgetispeed(&self);
        if baud_rate(output).is_none() {
            return Err(EINVAL);
        }
        cfsetispeed(&mut self, if input == B0 { output } else { input })?;
        Ok(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zero_input_resolves_only_when_attributes_are_applied() {
        let mut attrs = Termios::INITIAL;
        cfsetispeed(&mut attrs, B0).unwrap();
        cfsetospeed(&mut attrs, B19200).unwrap();
        assert_eq!(cfgetispeed(&attrs), B0);
        let applied = attrs.apply_speeds().unwrap();
        assert_eq!((cfgetispeed(&applied), cfgetospeed(&applied)), (B19200, B19200));
        assert_eq!(cfsetispeed(&mut attrs, u32::MAX), Err(EINVAL));
        assert_eq!(cfgetispeed(&attrs), B0);
    }
}

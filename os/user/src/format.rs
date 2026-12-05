//! Field rendering shared by the C library and the guest printf utility.

use core::ffi::CStr;

pub(crate) struct NumericLocale {
    pub radix: &'static CStr,
    pub thousands: &'static CStr,
    pub grouping: &'static CStr,
}

impl NumericLocale {
    pub fn radix_byte(&self) -> u8 {
        self.radix.to_bytes()[0]
    }
}

pub(crate) static POSIX_NUMERIC: NumericLocale = NumericLocale {
    radix: c".", thousands: c"", grouping: c"",
};

// Russian number symbols and the inherited decimal pattern from Unicode CLDR 48.
pub(crate) static RUSSIAN_NUMERIC: NumericLocale = NumericLocale {
    radix: c",", thousands: c" ", grouping: c"\x03",
};

pub(crate) fn group_count(digits: usize, every: usize) -> usize {
    (digits.saturating_sub(1)) / every
}

pub(crate) fn write_digit_groups<E>(
    mut digits: &[u8], every: usize, mut write: impl FnMut(&[u8], bool) -> Result<(), E>,
) -> Result<(), E> {
    let mut length = digits.len().saturating_sub(1) % every + 1;
    while digits.len() > length {
        write(&digits[..length], true)?;
        digits = &digits[length..];
        length = every;
    }
    write(digits, false)
}

pub trait Output {
    type Error;

    fn bytes(&mut self, bytes: &[u8]) -> Result<(), Self::Error>;

    fn repeat(&mut self, byte: u8, mut count: usize) -> Result<(), Self::Error> {
        let block = [byte; 128];
        while count != 0 {
            let n = count.min(block.len());
            self.bytes(&block[..n])?;
            count -= n;
        }
        Ok(())
    }
}

impl<F, E> Output for F
where
    F: FnMut(&[u8]) -> Result<(), E> + ?Sized,
{
    type Error = E;

    fn bytes(&mut self, bytes: &[u8]) -> Result<(), E> {
        if !bytes.is_empty() {
            self(bytes)?;
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Default)]
pub struct Field {
    pub width: usize,
    pub precision: Option<usize>,
    pub left: bool,
    pub plus: bool,
    pub space: bool,
    pub alternate: bool,
    pub zero: bool,
}

impl Field {
    pub fn render<O: Output + ?Sized>(
        self, prefix: &[u8], length: usize, zero: bool, output: &mut O,
        body: impl FnOnce(&mut O) -> Result<(), O::Error>,
    ) -> Result<(), O::Error> {
        let width = self.width.saturating_sub(prefix.len().saturating_add(length));
        if !self.left && !zero {
            output.repeat(b' ', width)?;
        }
        output.bytes(prefix)?;
        if !self.left && zero {
            output.repeat(b'0', width)?;
        }
        body(output)?;
        if self.left {
            output.repeat(b' ', width)?;
        }
        Ok(())
    }

    pub fn text<O: Output + ?Sized>(self, bytes: &[u8], output: &mut O) -> Result<(), O::Error> {
        self.render(b"", bytes.len(), false, output, |out| out.bytes(bytes))
    }

    pub const fn sign(self, negative: bool) -> &'static [u8] {
        if negative { b"-" } else if self.plus { b"+" } else if self.space { b" " } else { b"" }
    }

    pub fn integer<O: Output + ?Sized>(
        self, kind: u8, value: u64, negative: bool, output: &mut O,
    ) -> Result<(), O::Error> {
        self.integer_with(kind, value, negative, output, |field, prefix, digits, zeros, out| {
            field.render(prefix, zeros + digits.len(), field.zero && field.precision.is_none(), out, |out| {
                out.repeat(b'0', zeros)?;
                out.bytes(digits)
            })
        })
    }

    pub(crate) fn integer_with<O: Output + ?Sized>(
        self, kind: u8, value: u64, negative: bool, out: &mut O,
        render: impl FnOnce(Self, &[u8], &[u8], usize, &mut O) -> Result<(), O::Error>,
    ) -> Result<(), O::Error> {
        let radix = match kind { b'o' => 8, b'p' | b'x' | b'X' => 16, _ => 10 };
        let letters = if kind == b'X' { b"0123456789ABCDEF" } else { b"0123456789abcdef" };
        let mut buffer = [0; 22];
        let digits = if value != 0 || self.precision != Some(0) || kind == b'p' {
            unsigned(&mut buffer, value, radix, letters)
        } else {
            &[]
        };
        let prefix = match kind {
            b'd' | b'i' => self.sign(negative),
            b'p' => b"0x",
            b'x' if self.alternate && value != 0 => b"0x",
            b'X' if self.alternate && value != 0 => b"0X",
            _ => b"",
        };
        let mut zeros = self.precision.unwrap_or(0).saturating_sub(digits.len());
        if self.alternate && kind == b'o' && digits.first() != Some(&b'0') {
            zeros = zeros.max(1);
        }
        render(self, prefix, digits, zeros, out)
    }
}

pub(crate) fn unsigned<'a>(
    buffer: &'a mut [u8], mut value: u64, radix: u64, digits: &[u8; 16],
) -> &'a [u8] {
    let mut start = buffer.len();
    loop {
        start -= 1;
        buffer[start] = digits[(value % radix) as usize];
        value /= radix;
        if value == 0 {
            return &buffer[start..];
        }
    }
}

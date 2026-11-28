use crate::Error;

pub(crate) const RGB_MASK: u32 = 0x00ff_ffff;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[repr(transparent)]
pub struct ColorRef(u32);

impl ColorRef {
    pub const BLACK: Self = Self(0);
    pub const WHITE: Self = Self(RGB_MASK);

    pub const fn rgb(red: u8, green: u8, blue: u8) -> Self {
        Self(u32::from_le_bytes([red, green, blue, 0]))
    }

    pub const fn from_raw(value: u32) -> Self {
        Self(value & RGB_MASK)
    }

    pub const fn raw(self) -> u32 {
        self.0
    }
}

/// Win16 ROP2 codes are one-based indices of two-input Boolean functions.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(transparent)]
pub struct Rop2(u32);

impl Rop2 {
    pub const COPY_PEN: Self = Self(13);
    pub const XOR_PEN: Self = Self(7);
    pub const NOP: Self = Self(11);

    pub const fn new(code: u32) -> Result<Self, Error> {
        if code < 1 || code > 16 {
            Err(Error::InvalidParameter)
        } else {
            Ok(Self(code))
        }
    }

    pub const fn code(self) -> u32 {
        self.0
    }

    pub const fn apply(self, pen: ColorRef, destination: ColorRef) -> ColorRef {
        ColorRef::from_raw(binary(self.0 - 1, pen.0, destination.0))
    }
}

const fn select(mask: u32, yes: u32, no: u32) -> u32 {
    (mask & yes) | (!mask & no)
}

const fn ones(index: u32, bit: u32) -> u32 {
    0u32.wrapping_sub((index >> bit) & 1)
}

const fn binary(index: u32, new: u32, old: u32) -> u32 {
    select(
        new,
        select(old, ones(index, 3), ones(index, 2)),
        select(old, ones(index, 1), ones(index, 0)),
    )
}

/// A raster operation accepts the Win16 DWORD, whose bits 16–23 give the truth table.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(transparent)]
pub struct Rop3(u32);

impl Rop3 {
    pub const BLACKNESS: Self = Self(0x00000042);
    pub const DSTINVERT: Self = Self(0x00550009);
    pub const SRCCOPY: Self = Self(0x00cc0020);
    pub const SRCINVERT: Self = Self(0x00660046);
    pub const SRCAND: Self = Self(0x008800c6);
    pub const SRCPAINT: Self = Self(0x00ee0086);
    pub const PATCOPY: Self = Self(0x00f00021);
    pub const PATINVERT: Self = Self(0x005a0049);
    pub const WHITENESS: Self = Self(0x00ff0062);

    pub const fn new(code: u32) -> Result<Self, Error> {
        if code > 0x00ff_ffff {
            Err(Error::InvalidParameter)
        } else {
            Ok(Self(code))
        }
    }

    pub const fn from_index(index: u8) -> Self {
        Self((index as u32) << 16)
    }

    pub const fn code(self) -> u32 {
        self.0
    }

    pub const fn index(self) -> u8 {
        (self.0 >> 16) as u8
    }

    pub const fn uses_source(self) -> bool {
        let index = self.index();
        (index & 0x33) != ((index >> 2) & 0x33)
    }

    pub const fn uses_pattern(self) -> bool {
        let index = self.index();
        (index & 15) != (index >> 4)
    }

    pub const fn apply(
        self,
        pattern: ColorRef,
        source: ColorRef,
        destination: ColorRef,
    ) -> ColorRef {
        let index = self.index() as u32;
        ColorRef::from_raw(select(
            pattern.0,
            binary(index >> 4, source.0, destination.0),
            binary(index, source.0, destination.0),
        ))
    }
}

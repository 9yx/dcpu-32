//! Device colour operations for the native OS/2 graphics engine.
#![no_std]

/// A 24-bit RGB colour, stored as `0x00RRGGBB`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rgb {
    pub red: u8,
    pub green: u8,
    pub blue: u8,
}

impl Rgb {
    pub const BLACK: Self = Self::new(0, 0, 0);
    pub const WHITE: Self = Self::new(255, 255, 255);

    pub const fn new(red: u8, green: u8, blue: u8) -> Self {
        Self { red, green, blue }
    }

    pub const fn to_u32(self) -> u32 {
        ((self.red as u32) << 16) | ((self.green as u32) << 8) | self.blue as u32
    }

    pub const fn from_u32(value: u32) -> Self {
        Self::new(
            ((value >> 16) & 0xff) as u8,
            ((value >> 8) & 0xff) as u8,
            (value & 0xff) as u8,
        )
    }

    /// Squared Euclidean distance used for nearest-colour matching.
    pub fn distance(self, other: Self) -> u32 {
        let d = |a: u8, b: u8| {
            let d = a as i32 - b as i32;
            (d * d) as u32
        };
        d(self.red, other.red) + d(self.green, other.green) + d(self.blue, other.blue)
    }
}

/// How a source colour combines with the pel already on the surface.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum MixMode {
    #[default]
    Overwrite = 2,
    Xor = 4,
    And = 6,
    Or = 1,
    NotOr = 10,
    NotAnd = 16,
    NotXor = 11,
    NotCopy = 14,
    Invert = 12,
    Leave = 5,
    Subtract = 7,
    MaskSrcNot = 8,
    Zero = 9,
    MergeSrcNot = 13,
    MergeNotSrc = 15,
    One = 17,
}

impl MixMode {
    #[inline]
    pub const fn from_index(index: u16) -> Option<Self> {
        Some(match index {
            0 | 2 => Self::Overwrite,
            1 => Self::Or,
            4 => Self::Xor,
            5 => Self::Leave,
            6 => Self::And,
            7 => Self::Subtract,
            8 => Self::MaskSrcNot,
            9 => Self::Zero,
            10 => Self::NotOr,
            11 => Self::NotXor,
            12 => Self::Invert,
            13 => Self::MergeSrcNot,
            14 => Self::NotCopy,
            15 => Self::MergeNotSrc,
            16 => Self::NotAnd,
            17 => Self::One,
            _ => return None,
        })
    }

    pub fn apply(self, source: Rgb, destination: Rgb) -> Rgb {
        let channel = |s: u8, d: u8| match self {
            Self::Overwrite => s,
            Self::Xor => s ^ d,
            Self::And => s & d,
            Self::Or => s | d,
            Self::NotOr => !(s | d),
            Self::NotAnd => !(s & d),
            Self::NotXor => !(s ^ d),
            Self::NotCopy => !s,
            Self::Invert => !d,
            Self::Leave => d,
            Self::Subtract => (!s) & d,
            Self::MaskSrcNot => s & (!d),
            Self::Zero => 0,
            Self::MergeSrcNot => s | (!d),
            Self::MergeNotSrc => (!s) | d,
            Self::One => 255,
        };
        Rgb::new(
            channel(source.red, destination.red),
            channel(source.green, destination.green),
            channel(source.blue, destination.blue),
        )
    }
}

/// Returns the first closest entry in a device palette of up to 256 colours.
pub fn nearest_index(colors: &[Rgb], color: Rgb) -> u8 {
    let mut best = 0usize;
    let mut best_distance = u32::MAX;
    for (index, candidate) in colors.iter().enumerate() {
        let distance = color.distance(*candidate);
        if distance < best_distance {
            best = index;
            best_distance = distance;
        }
    }
    best as u8
}

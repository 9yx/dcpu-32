#![no_std]

#[repr(C)]
pub struct One(pub u32);

#[repr(C)]
pub struct Pair {
    pub lo: u32,
    pub hi: u32,
}

#[repr(transparent)]
pub struct Tag(pub u32);

#[unsafe(no_mangle)]
pub extern "C" fn rust_take(one: One, wide: u64, small: i8) -> Pair {
    Pair {
        lo: one.0 + wide as u32,
        hi: ((wide >> 32) as u32) + small as u32,
    }
}

#[repr(C)]
pub union Word {
    pub bits: u32,
    pub bytes: [u8; 4],
}

#[repr(C)]
pub enum Offset {
    Zero,
    One,
}

#[unsafe(no_mangle)]
pub extern "C" fn rust_echo(word: Word, offset: Offset) -> One {
    One(unsafe { word.bits } + offset as u32)
}

unsafe extern "C" {
    fn asm_take(one: One, tag: Tag, wide: u64, signed: i8, unsigned: u16) -> Pair;
}

/// The caller supplies a pointer to an initialized, writable, aligned One.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rust_call(source: *mut One) -> u32 {
    let original = unsafe { (*source).0 };
    let result = unsafe { asm_take(One(original), Tag(0x1357), 0x11223344_55667788, -17, 0xfedc) };
    if result.lo == 0x76543210 && result.hi == 0xfedcba98 && unsafe { (*source).0 } == original {
        80
    } else {
        70
    }
}

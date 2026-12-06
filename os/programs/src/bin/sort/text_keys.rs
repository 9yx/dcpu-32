//! LC_CTYPE key preparation for the sort command.

use alloc::vec::Vec;
use core::{cell::RefCell, cmp::Ordering};
use dcpu32_programs::sort::{Collate, TextKeyOrder, TextModifiers};
use dcpu32_user::{
    ffi::{__dcpu_mb_cur_max, btowc, iswalnum, iswblank, iswlower, iswprint, towupper, wcrtomb, MbState, WEOF},
    ENOMEM,
};

use super::display::wide_character;

#[derive(Clone, Copy, Default)]
struct Character {
    dictionary: bool,
    printable: bool,
    uppercase: [u8; 4],
    uppercase_len: u8,
}

impl Character {
    fn classify(value: u32, modifiers: &TextModifiers) -> Self {
        if value == WEOF {
            return Self::default();
        }
        let mut character = Self {
            dictionary: modifiers.dictionary && (iswalnum(value) != 0 || iswblank(value) != 0),
            printable: modifiers.printable && iswprint(value) != 0,
            ..Self::default()
        };
        if modifiers.fold && iswlower(value) != 0 {
            let upper = towupper(value);
            if upper != value {
                let mut state = MbState::default();
                let length = unsafe { wcrtomb(character.uppercase.as_mut_ptr().cast(), upper as i32, &mut state) };
                if length <= character.uppercase.len() {
                    character.uppercase_len = length as u8;
                }
            }
        }
        character
    }
}

pub struct TextKeys<'a> {
    collate: &'a Collate<'a>,
    single_byte: [Character; 256],
    max_width: usize,
    scratch: RefCell<[Vec<u8>; 2]>,
}

impl<'a> TextKeys<'a> {
    pub fn new(collate: &'a Collate<'a>) -> Self {
        let all = TextModifiers { dictionary: true, printable: true, fold: true };
        Self {
            collate,
            single_byte: core::array::from_fn(|byte| Character::classify(btowc(byte as i32), &all)),
            max_width: __dcpu_mb_cur_max(),
            scratch: RefCell::default(),
        }
    }

    fn prepare(&self, mut input: &[u8], output: &mut Vec<u8>, modifiers: &TextModifiers) {
        output.clear();
        while let Some(&byte) = input.first() {
            let (character, width) = if self.max_width == 1 || byte.is_ascii() {
                (self.single_byte[usize::from(byte)], 1)
            } else {
                let (value, width) = wide_character(input).unwrap_or((WEOF, 1));
                (Character::classify(value, modifiers), width)
            };
            let (original, rest) = input.split_at(width);
            input = rest;
            if modifiers.dictionary && !character.dictionary || modifiers.printable && !character.printable {
                continue;
            }
            let encoded = if modifiers.fold && character.uppercase_len != 0 {
                &character.uppercase[..usize::from(character.uppercase_len)]
            } else {
                original
            };
            output.extend_from_slice(encoded);
        }
    }
}

impl TextKeyOrder for TextKeys<'_> {
    fn reserve(&self, bytes: usize) -> Result<(), u32> {
        // A folded character can occupy up to max_width bytes. A restricted
        // key contains at most one character per input byte.
        let required = bytes.checked_mul(self.max_width).ok_or(ENOMEM)?;
        for key in &mut *self.scratch.borrow_mut() {
            if key.capacity() < required {
                key.clear();
                key.try_reserve(required).map_err(|_| ENOMEM)?;
            }
        }
        Ok(())
    }

    fn compare(&self, left: &[u8], right: &[u8], modifiers: TextModifiers) -> Ordering {
        let [left_key, right_key] = &mut *self.scratch.borrow_mut();
        self.prepare(left, left_key, &modifiers);
        self.prepare(right, right_key, &modifiers);
        (self.collate)(left_key, right_key)
    }
}
